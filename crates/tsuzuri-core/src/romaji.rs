//! Weighted Lattice DP Romaji-to-Hiragana converter (SPEC.md §3).
//!
//! Replaces naive table lookup with a minimum-cost weighted lattice DP:
//! - Exact canonical match: `0.0`
//! - Known spelling variant (Hepburn/Kunrei, nasal `n`/`m`, long vowel `ou/oo/o-`, sokuon): `0.1`
//! - Single-character edit (omission, duplication, substitution, adjacent transposition): `1.0`
//! - Unknown sequence fallback: `5.0`
//!
//! Properties:
//! - Always produces a Hiragana solution for ANY input (never stalls on invalid sequences).
//! - Always returns 3 ranked candidates (`[RomajiCandidate; 3]`) plus a `suspicious` flag
//!   (`best_cost > 0.0`).
//! - Normalizes uppercase/lowercase and full-width/half-width ASCII before decoding.
//! - Uses exact integer tenths (`u32`) and zero heap allocation during DP relaxation so
//!   a 40-character input decodes well under 1ms.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::romaji_variants::{
    is_canonical_sokuon_consonant, is_nasal_m_follower, CANONICAL_ROMAJI, COST_EDIT_TENTHS,
    COST_EXACT_TENTHS, COST_UNKNOWN_TENTHS, COST_VARIANT_TENTHS, KNOWN_VARIANTS,
};

/// A single Hiragana candidate produced by the weighted lattice DP.
#[derive(Debug, Clone, PartialEq)]
pub struct RomajiCandidate {
    pub hiragana: String,
    pub cost: f32,
}

/// Output of [`RomajiLattice::decode`]: always 3 ranked candidates + suspicious flag.
#[derive(Debug, Clone, PartialEq)]
pub struct RomajiLatticeResult {
    pub candidates: [RomajiCandidate; 3],
    /// `true` iff `candidates[0].cost > 0.0`.
    pub suspicious: bool,
}

impl RomajiLatticeResult {
    pub fn best(&self) -> &RomajiCandidate {
        &self.candidates[0]
    }

    pub fn best_cost(&self) -> f32 {
        self.candidates[0].cost
    }

    pub fn is_suspicious(&self) -> bool {
        self.suspicious
    }
}

/// Normalizes input string: full-width ASCII -> half-width ASCII, uppercase -> lowercase,
/// and common Unicode hyphens -> ASCII `'-'`. Existing Japanese Hiragana/Katakana are preserved.
pub fn normalize_romaji_input(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let code = ch as u32;
        let normalized = if (0xFF01..=0xFF5E).contains(&code) {
            // Full-width ASCII variants '！'..='～' -> '!'..='~'
            char::from_u32(code - 0xFEE0).unwrap_or(ch)
        } else if ch == '\u{3000}' {
            ' '
        } else if matches!(ch, '−' | '―' | '‐' | '–' | '—') {
            '-'
        } else {
            ch
        };
        out.push(normalized.to_ascii_lowercase());
    }
    out
}

/// Converts Hiragana characters (`ぁ`..=`ゖ`) to Katakana (`ァ`..=`ヶ`).
pub fn hiragana_to_katakana(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            let code = c as u32;
            if (0x3041..=0x3096).contains(&code) {
                char::from_u32(code + 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Precompiled static DP index (built once via OnceLock)
// ---------------------------------------------------------------------------

const KANA_EMPTY_ID: u16 = 0;

#[derive(Clone, Copy)]
struct CompiledRule {
    bytes: [u8; 4],
    kana_id: u16,
}

struct LatticeIndex {
    kana_pool: Vec<&'static str>,
    canonical_by_len: [Vec<CompiledRule>; 5], // indices 1..=4
    variant_by_len: [Vec<CompiledRule>; 5],   // indices 1..=4
    exact_map: HashMap<&'static [u8], u16>,
    sokuon_id: u16,
    n_id: u16,
    unknown_dot_id: u16,
    digit_ids: [u16; 10],
}

fn intern_kana(
    pool: &mut Vec<&'static str>,
    lookup: &mut HashMap<&'static str, u16>,
    s: &'static str,
) -> u16 {
    if let Some(&id) = lookup.get(s) {
        return id;
    }
    let id = pool.len() as u16;
    pool.push(s);
    lookup.insert(s, id);
    id
}

fn to_fixed4(s: &[u8]) -> [u8; 4] {
    let mut arr = [0u8; 4];
    for (dst, &src) in arr.iter_mut().zip(s.iter()) {
        *dst = src;
    }
    arr
}

fn lattice_index() -> &'static LatticeIndex {
    static INDEX: OnceLock<LatticeIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut kana_pool: Vec<&'static str> = vec![""];
        let mut kana_lookup: HashMap<&'static str, u16> = HashMap::new();
        kana_lookup.insert("", KANA_EMPTY_ID);

        let sokuon_id = intern_kana(&mut kana_pool, &mut kana_lookup, "っ");
        let n_id = intern_kana(&mut kana_pool, &mut kana_lookup, "ん");
        let unknown_dot_id = intern_kana(&mut kana_pool, &mut kana_lookup, "・");

        const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let mut digit_ids = [0u16; 10];
        for (i, &d) in DIGITS.iter().enumerate() {
            digit_ids[i] = intern_kana(&mut kana_pool, &mut kana_lookup, d);
        }

        let mut canonical_by_len: [Vec<CompiledRule>; 5] = Default::default();
        let mut variant_by_len: [Vec<CompiledRule>; 5] = Default::default();
        let mut exact_map: HashMap<&'static [u8], u16> = HashMap::new();

        for &(rom, kana) in CANONICAL_ROMAJI {
            let b = rom.as_bytes();
            let len = b.len();
            if len == 0 || len > 4 {
                continue;
            }
            let kana_id = intern_kana(&mut kana_pool, &mut kana_lookup, kana);
            canonical_by_len[len].push(CompiledRule {
                bytes: to_fixed4(b),
                kana_id,
            });
            exact_map.entry(b).or_insert(kana_id);
        }

        for entry in KNOWN_VARIANTS {
            let b = entry.romaji.as_bytes();
            let len = b.len();
            if len == 0 || len > 4 {
                continue;
            }
            let kana_id = intern_kana(&mut kana_pool, &mut kana_lookup, entry.kana);
            variant_by_len[len].push(CompiledRule {
                bytes: to_fixed4(b),
                kana_id,
            });
        }

        LatticeIndex {
            kana_pool,
            canonical_by_len,
            variant_by_len,
            exact_map,
            sokuon_id,
            n_id,
            unknown_dot_id,
            digit_ids,
        }
    })
}

/// QWERTY keyboard adjacency helper used strictly as a tie-breaker among equal-cost (1.0) edits.
fn qwerty_neighbors(b: u8) -> &'static [u8] {
    match b {
        b'q' => b"wa",
        b'w' => b"qeas",
        b'e' => b"wrsd",
        b'r' => b"etdf",
        b't' => b"ryfg",
        b'y' => b"tugh",
        b'u' => b"yihj",
        b'i' => b"uojk",
        b'o' => b"ipkl",
        b'p' => b"ol",
        b'a' => b"qwsz",
        b's' => b"awedxz",
        b'd' => b"serfcx",
        b'f' => b"drtgvc",
        b'g' => b"ftyhbv",
        b'h' => b"gyujnb",
        b'j' => b"huikmn",
        b'k' => b"jiolm",
        b'l' => b"kop",
        b'z' => b"asx",
        b'x' => b"zsdc",
        b'c' => b"xdfv",
        b'v' => b"cfgb",
        b'b' => b"vghn",
        b'n' => b"bhjm",
        b'm' => b"njk",
        _ => b"",
    }
}

fn is_vowel(b: u8) -> bool {
    matches!(b, b'a' | b'i' | b'u' | b'e' | b'o')
}

fn is_hiragana_or_jp_punct(ch: char) -> bool {
    let c = ch as u32;
    (0x3041..=0x3096).contains(&c) || matches!(ch, 'ー' | '、' | '。' | '「' | '」' | '・' | '？' | '！' | '〜')
}

/// Substitution tie-breaker (does NOT change reported SPEC cost 1.0):
/// prefers QWERTY neighbors and vowel-for-vowel swaps.
fn sub_tie_break(typed: u8, target: u8) -> u8 {
    let neighbor = qwerty_neighbors(typed).contains(&target);
    let both_vowels = is_vowel(typed) && is_vowel(target);
    match (neighbor, both_vowels) {
        (true, false) => 2, // e.g. 'p'->'o' ('nihongp'->'にほんご', 'arigatpu'->'ありがとう')
        (true, true) => 3,  // neighbor vowel swap (e.g. 'o'->'i')
        (false, true) => 4, // non-neighbor vowel swap
        (false, false) => 6,
    }
}

/// Returns `true` if `sub` (len `k-1`) is obtained by removing 1 byte from `target` (len `k`).
fn is_one_char_omission(sub: &[u8], target: &[u8]) -> Option<u8> {
    if sub.len() + 1 != target.len() {
        return None;
    }
    let mut i = 0;
    let mut j = 0;
    let mut missing = None;
    while i < sub.len() && j < target.len() {
        if sub[i] == target[j] {
            i += 1;
            j += 1;
        } else if missing.is_none() {
            missing = Some(target[j]);
            j += 1;
        } else {
            return None;
        }
    }
    if i == sub.len() {
        Some(missing.unwrap_or(target[target.len() - 1]))
    } else {
        None
    }
}

/// Returns the pair `(typed, target)` if `sub` and `target` have equal length and Hamming distance 1.
fn single_char_diff(sub: &[u8], target: &[u8]) -> Option<(u8, u8)> {
    if sub.len() != target.len() {
        return None;
    }
    let mut diff = None;
    for (&a, &b) in sub.iter().zip(target.iter()) {
        if a != b {
            if diff.is_some() {
                return None;
            }
            diff = Some((a, b));
        }
    }
    diff
}

/// Returns `true` if swapping one adjacent pair in `sub` yields `target`.
fn is_adjacent_transposition(sub: &[u8], target: &[u8]) -> bool {
    if sub.len() != target.len() || sub.len() < 2 {
        return false;
    }
    let mut swap_pos = None;
    let mut i = 0;
    while i < sub.len() {
        if sub[i] == target[i] {
            i += 1;
        } else if swap_pos.is_none()
            && i + 1 < sub.len()
            && sub[i] == target[i + 1]
            && sub[i + 1] == target[i]
        {
            swap_pos = Some(i);
            i += 2;
        } else {
            return false;
        }
    }
    swap_pos.is_some()
}

// ---------------------------------------------------------------------------
// Beam DP structures (all Copy, zero heap allocations per relaxation)
// ---------------------------------------------------------------------------

const BEAM_K: usize = 10;
const INF_COST: u32 = u32::MAX / 4;

#[derive(Clone, Copy)]
enum EmitKind {
    StaticPair(u16, u16), // 1 or 2 interned &'static str ids (0 = empty)
    RawChar(char),        // passthrough hiragana / non-ASCII char
}

#[derive(Clone, Copy)]
struct Edge {
    next_pos: u16,
    cost_delta: u32,
    tie_break: u16,
    emit: EmitKind,
}

#[derive(Clone, Copy)]
struct BeamEntry {
    cost_tenths: u32,
    tie_score: u32,
    prev_pos: u16,
    prev_rank: u8,
    emitted_non_empty: bool,
    emit: EmitKind,
}

impl BeamEntry {
    const EMPTY: Self = Self {
        cost_tenths: INF_COST,
        tie_score: u32::MAX,
        prev_pos: 0,
        prev_rank: 0,
        emitted_non_empty: false,
        emit: EmitKind::StaticPair(KANA_EMPTY_ID, KANA_EMPTY_ID),
    };
}

fn emit_is_non_empty(e: EmitKind) -> bool {
    match e {
        EmitKind::StaticPair(a, b) => a != KANA_EMPTY_ID || b != KANA_EMPTY_ID,
        EmitKind::RawChar(_) => true,
    }
}

fn push_beam(slot: &mut [BeamEntry; BEAM_K], cand: BeamEntry) {
    // Reject immediately if worse than the worst entry in the beam.
    let last = &slot[BEAM_K - 1];
    if (cand.cost_tenths, cand.tie_score) >= (last.cost_tenths, last.tie_score) {
        return;
    }

    // Avoid crowding the beam with identical (cost, prev_pos, emit) duplicates.
    for existing in slot.iter() {
        if existing.cost_tenths == INF_COST {
            break;
        }
        if existing.cost_tenths == cand.cost_tenths
            && existing.prev_pos == cand.prev_pos
            && existing.emitted_non_empty == cand.emitted_non_empty
            && same_emit(existing.emit, cand.emit)
        {
            return;
        }
    }

    // Insertion-sort into fixed-size array (BEAM_K = 10 -> ~3 comparisons on average).
    let mut idx = BEAM_K - 1;
    slot[idx] = cand;
    while idx > 0 {
        let prev = slot[idx - 1];
        if (slot[idx].cost_tenths, slot[idx].tie_score) < (prev.cost_tenths, prev.tie_score) {
            slot.swap(idx, idx - 1);
            idx -= 1;
        } else {
            break;
        }
    }
}

fn same_emit(a: EmitKind, b: EmitKind) -> bool {
    match (a, b) {
        (EmitKind::StaticPair(a1, a2), EmitKind::StaticPair(b1, b2)) => a1 == b1 && a2 == b2,
        (EmitKind::RawChar(c1), EmitKind::RawChar(c2)) => c1 == c2,
        _ => false,
    }
}

/// Weighted lattice DP romaji decoder (SPEC.md §3).
pub struct RomajiLattice;

impl RomajiLattice {
    /// Decodes any input string into 3 ranked Hiragana candidates + suspicious flag.
    pub fn decode(raw_input: &str) -> RomajiLatticeResult {
        let normalized = normalize_romaji_input(raw_input);
        if normalized.is_empty() {
            return RomajiLatticeResult {
                candidates: [
                    RomajiCandidate { hiragana: String::new(), cost: 0.0 },
                    RomajiCandidate { hiragana: String::new(), cost: 0.0 },
                    RomajiCandidate { hiragana: String::new(), cost: 0.0 },
                ],
                suspicious: false,
            };
        }

        let idx = lattice_index();
        let chars: Vec<char> = normalized.chars().collect();
        let n = chars.len();
        let ascii: Vec<u8> = chars
            .iter()
            .map(|&c| if c.is_ascii() { c as u8 } else { 0 })
            .collect();

        let mut dp: Vec<[BeamEntry; BEAM_K]> = vec![[BeamEntry::EMPTY; BEAM_K]; n + 1];
        dp[0][0] = BeamEntry {
            cost_tenths: 0,
            tie_score: 0,
            prev_pos: 0,
            prev_rank: 0,
            emitted_non_empty: false,
            emit: EmitKind::StaticPair(KANA_EMPTY_ID, KANA_EMPTY_ID),
        };

        let mut edges: Vec<Edge> = Vec::with_capacity(48);

        for i in 0..n {
            if dp[i][0].cost_tenths == INF_COST {
                continue;
            }
            edges.clear();
            collect_edges(idx, &chars, &ascii, i, &mut edges);

            // Copy active beam entries at `i` onto the stack (120 bytes) to avoid borrow conflicts.
            let active = dp[i];
            for (rank, entry) in active.iter().enumerate() {
                if entry.cost_tenths == INF_COST {
                    break;
                }
                for &edge in &edges {
                    let next_pos = edge.next_pos as usize;
                    let new_cost = entry.cost_tenths.saturating_add(edge.cost_delta);
                    let new_tie = entry.tie_score.saturating_add(edge.tie_break as u32);
                    let new_non_empty = entry.emitted_non_empty || emit_is_non_empty(edge.emit);

                    // Prevent full-string deletion from winning as an empty output on non-empty input.
                    if next_pos == n && !new_non_empty {
                        continue;
                    }

                    push_beam(
                        &mut dp[next_pos],
                        BeamEntry {
                            cost_tenths: new_cost,
                            tie_score: new_tie,
                            prev_pos: i as u16,
                            prev_rank: rank as u8,
                            emitted_non_empty: new_non_empty,
                            emit: edge.emit,
                        },
                    );
                }
            }
        }

        // Reconstruct distinct candidates from dp[n].
        let mut results: Vec<RomajiCandidate> = Vec::with_capacity(3);
        let mut pieces: Vec<EmitKind> = Vec::with_capacity(n);

        for rank in 0..BEAM_K {
            let entry = dp[n][rank];
            if entry.cost_tenths == INF_COST {
                break;
            }
            pieces.clear();
            let mut cur_pos = n;
            let mut cur_rank = rank;
            while cur_pos > 0 {
                let node = dp[cur_pos][cur_rank];
                pieces.push(node.emit);
                cur_pos = node.prev_pos as usize;
                cur_rank = node.prev_rank as usize;
            }
            let mut hiragana = String::with_capacity(n * 3);
            for &emit in pieces.iter().rev() {
                match emit {
                    EmitKind::StaticPair(a, b) => {
                        if a != KANA_EMPTY_ID {
                            hiragana.push_str(idx.kana_pool[a as usize]);
                        }
                        if b != KANA_EMPTY_ID {
                            hiragana.push_str(idx.kana_pool[b as usize]);
                        }
                    }
                    EmitKind::RawChar(c) => hiragana.push(c),
                }
            }

            if !results.iter().any(|c| c.hiragana == hiragana) {
                results.push(RomajiCandidate {
                    hiragana,
                    cost: entry.cost_tenths as f32 / 10.0,
                });
                if results.len() == 3 {
                    break;
                }
            }
        }

        // Guarantee at least 1 valid candidate even in pathological inputs.
        if results.is_empty() {
            results.push(RomajiCandidate {
                hiragana: "・".repeat(n.min(8).max(1)),
                cost: (n as u32 * COST_UNKNOWN_TENTHS) as f32 / 10.0,
            });
        }

        // Guarantee exactly 3 candidates (SPEC.md §3.3).
        let base_hiragana = results[0].hiragana.clone();
        let base_cost = results[0].cost;
        let fallback_suffixes = ["あ", "ん", "ー"];
        let mut fb_idx = 0;
        while results.len() < 3 {
            let alt = format!("{base_hiragana}{}", fallback_suffixes[fb_idx % fallback_suffixes.len()]);
            fb_idx += 1;
            if !results.iter().any(|c| c.hiragana == alt) {
                results.push(RomajiCandidate {
                    hiragana: alt,
                    cost: ((base_cost * 10.0).round() as u32 + COST_UNKNOWN_TENTHS) as f32 / 10.0,
                });
            }
        }

        let suspicious = results[0].cost > 0.0;
        let mut iter = results.into_iter();
        let c0 = iter.next().unwrap();
        let c1 = iter.next().unwrap();
        let c2 = iter.next().unwrap();

        RomajiLatticeResult {
            candidates: [c0, c1, c2],
            suspicious,
        }
    }

    /// Returns the character index in `raw_input` where the final decoded kana
    /// segment starts along the optimal DP path (used by Converting-phase Backspace
    /// so pressing Backspace once deletes one kana syllable, e.g. `nihongo` -> `nihon`).
    pub fn last_segment_start_char_idx(raw_input: &str) -> usize {
        let normalized = normalize_romaji_input(raw_input);
        if normalized.is_empty() {
            return 0;
        }
        let idx = lattice_index();
        let chars: Vec<char> = normalized.chars().collect();
        let n = chars.len();
        let ascii: Vec<u8> = chars
            .iter()
            .map(|&c| if c.is_ascii() { c as u8 } else { 0 })
            .collect();

        let mut dp: Vec<[BeamEntry; BEAM_K]> = vec![[BeamEntry::EMPTY; BEAM_K]; n + 1];
        dp[0][0] = BeamEntry {
            cost_tenths: 0,
            tie_score: 0,
            prev_pos: 0,
            prev_rank: 0,
            emitted_non_empty: false,
            emit: EmitKind::StaticPair(KANA_EMPTY_ID, KANA_EMPTY_ID),
        };
        let mut edges: Vec<Edge> = Vec::with_capacity(48);

        for i in 0..n {
            if dp[i][0].cost_tenths == INF_COST {
                continue;
            }
            edges.clear();
            collect_edges(idx, &chars, &ascii, i, &mut edges);
            let active = dp[i];
            for (rank, entry) in active.iter().enumerate() {
                if entry.cost_tenths == INF_COST {
                    break;
                }
                for &edge in &edges {
                    let next_pos = edge.next_pos as usize;
                    let new_cost = entry.cost_tenths.saturating_add(edge.cost_delta);
                    let new_tie = entry.tie_score.saturating_add(edge.tie_break as u32);
                    let new_non_empty = entry.emitted_non_empty || emit_is_non_empty(edge.emit);
                    if next_pos == n && !new_non_empty {
                        continue;
                    }
                    push_beam(
                        &mut dp[next_pos],
                        BeamEntry {
                            cost_tenths: new_cost,
                            tie_score: new_tie,
                            prev_pos: i as u16,
                            prev_rank: rank as u8,
                            emitted_non_empty: new_non_empty,
                            emit: edge.emit,
                        },
                    );
                }
            }
        }

        // Walk back from dp[n][0] skipping any trailing empty (deleted-typo) edges
        // until we step across the last non-empty emitted kana segment.
        let mut cur_pos = n;
        let mut cur_rank = 0usize;
        if dp[n][0].cost_tenths == INF_COST {
            return n.saturating_sub(1);
        }
        while cur_pos > 0 {
            let node = dp[cur_pos][cur_rank];
            let prev = node.prev_pos as usize;
            let prev_rank = node.prev_rank as usize;
            if emit_is_non_empty(node.emit) {
                return prev;
            }
            cur_pos = prev;
            cur_rank = prev_rank;
        }
        0
    }
}

fn collect_edges(
    idx: &LatticeIndex,
    chars: &[char],
    ascii: &[u8],
    i: usize,
    out: &mut Vec<Edge>,
) {
    let n = chars.len();
    let ch = chars[i];
    let b0 = ascii[i];

    // Non-ASCII character handling.
    if b0 == 0 {
        let cost = if is_hiragana_or_jp_punct(ch) {
            COST_EXACT_TENTHS
        } else {
            COST_UNKNOWN_TENTHS
        };
        out.push(Edge {
            next_pos: (i + 1) as u16,
            cost_delta: cost,
            tie_break: 0,
            emit: EmitKind::RawChar(ch),
        });
        return;
    }

    // Digits 0-9 pass through at cost 0.0.
    if b0.is_ascii_digit() {
        out.push(Edge {
            next_pos: (i + 1) as u16,
            cost_delta: COST_EXACT_TENTHS,
            tie_break: 0,
            emit: EmitKind::StaticPair(idx.digit_ids[(b0 - b'0') as usize], KANA_EMPTY_ID),
        });
        return;
    }

    // 1. Exact canonical matches (cost 0.0) & known variants (cost 0.1) for lengths 1..=4.
    let max_len = (n - i).min(4);
    let mut has_exact_match = false;
    for len in 1..=max_len {
        let slice = &ascii[i..i + len];
        if slice.contains(&0) {
            break;
        }
        if let Some(&kana_id) = idx.exact_map.get(slice) {
            has_exact_match = true;
            out.push(Edge {
                next_pos: (i + len) as u16,
                cost_delta: COST_EXACT_TENTHS,
                tie_break: 0,
                emit: EmitKind::StaticPair(kana_id, KANA_EMPTY_ID),
            });
        }
        for rule in &idx.variant_by_len[len] {
            if &rule.bytes[..len] == slice {
                out.push(Edge {
                    next_pos: (i + len) as u16,
                    cost_delta: COST_VARIANT_TENTHS,
                    tie_break: 1,
                    emit: EmitKind::StaticPair(rule.kana_id, KANA_EMPTY_ID),
                });
            }
        }
    }

    // 1a. Canonical syllabic 'n' -> "ん":
    // In Japanese phonology, a word does not start with moraic 'ん' from a single 'n'
    // (explicit `nn` / `n'` / `xn` still match canonically at i == 0 with cost 0.0).
    // For i > 0, single 'n' before non-vowel/non-y/non-n/end is canonical 0.0.
    if b0 == b'n' {
        let next_is_vowel_or_y_or_n = i + 1 < n
            && matches!(
                ascii[i + 1],
                b'a' | b'i' | b'u' | b'e' | b'o' | b'y' | b'n' | b'\''
            );
        let single_n_at_start = i == 0 && i + 1 < n && ascii[i + 1].is_ascii_alphabetic();
        if !next_is_vowel_or_y_or_n && !single_n_at_start {
            has_exact_match = true;
            out.push(Edge {
                next_pos: (i + 1) as u16,
                cost_delta: COST_EXACT_TENTHS,
                tie_break: 0,
                emit: EmitKind::StaticPair(idx.n_id, KANA_EMPTY_ID),
            });
        } else {
            // Missing second 'n' (e.g. `konnichiha` -> `こんにちは`) = 1-char omission (1.0).
            out.push(Edge {
                next_pos: (i + 1) as u16,
                cost_delta: COST_EDIT_TENTHS,
                tie_break: 3,
                emit: EmitKind::StaticPair(idx.n_id, KANA_EMPTY_ID),
            });
        }
    }

    // 1b. Known variant nasal 'm' before labial b/p/m (cost 0.1, e.g. `shimbun` -> `しんぶん`).
    if b0 == b'm' && i + 1 < n && is_nasal_m_follower(ascii[i + 1]) {
        out.push(Edge {
            next_pos: (i + 1) as u16,
            cost_delta: COST_VARIANT_TENTHS,
            tie_break: 1,
            emit: EmitKind::StaticPair(idx.n_id, KANA_EMPTY_ID),
        });
    }

    // 1c. Canonical sokuon double consonant (kk/tt/ss/pp/etc., cost 0.0).
    if i + 1 < n && ascii[i + 1] == b0 && is_canonical_sokuon_consonant(b0) {
        has_exact_match = true;
        out.push(Edge {
            next_pos: (i + 1) as u16,
            cost_delta: COST_EXACT_TENTHS,
            tie_break: 0,
            emit: EmitKind::StaticPair(idx.sokuon_id, KANA_EMPTY_ID),
        });
    }

    // 2. Single-character edits (cost 1.0) — ONLY for ASCII romaji letters / apostrophe / hyphen.
    let is_romaji_char = b0.is_ascii_alphabetic() || matches!(b0, b'\'' | b'-');
    if is_romaji_char {
        // 2a. 1-char duplication / spurious extra char deletion (skip 1 char, cost 1.0).
        // Strongly prefer skipping an immediately repeated char (`niihongo`, `nihhongo`).
        let dup_tie = if (i + 1 < n && ascii[i + 1] == b0) || (i > 0 && ascii[i - 1] == b0) {
            0
        } else {
            4
        };
        out.push(Edge {
            next_pos: (i + 1) as u16,
            cost_delta: COST_EDIT_TENTHS,
            tie_break: dup_tie,
            emit: EmitKind::StaticPair(KANA_EMPTY_ID, KANA_EMPTY_ID),
        });

        // 2b. Intra-syllable substitution (len 1..=3), adjacent transposition (len 2..=4),
        //     and 1-char omission (input len 1..=2 matching canonical len 2..=3).
        let mut edit_edges: Vec<Edge> = Vec::with_capacity(24);
        let edit_max_len = (n - i).min(3);
        for len in 1..=edit_max_len {
            let slice = &ascii[i..i + len];
            if slice.contains(&0) || !slice.iter().all(|b| b.is_ascii_alphabetic()) {
                break;
            }

            // Substitution: same length canonical rules (Hamming distance == 1).
            for rule in &idx.canonical_by_len[len] {
                let target = &rule.bytes[..len];
                if let Some((typed_b, target_b)) = single_char_diff(slice, target) {
                    edit_edges.push(Edge {
                        next_pos: (i + len) as u16,
                        cost_delta: COST_EDIT_TENTHS,
                        tie_break: sub_tie_break(typed_b, target_b) as u16,
                        emit: EmitKind::StaticPair(rule.kana_id, KANA_EMPTY_ID),
                    });
                }
            }

            // Adjacent transposition within a single syllable (len >= 2).
            if len >= 2 {
                for rule in &idx.canonical_by_len[len] {
                    let target = &rule.bytes[..len];
                    if is_adjacent_transposition(slice, target) {
                        edit_edges.push(Edge {
                            next_pos: (i + len) as u16,
                            cost_delta: COST_EDIT_TENTHS,
                            tie_break: 1,
                            emit: EmitKind::StaticPair(rule.kana_id, KANA_EMPTY_ID),
                        });
                    }
                }
            }

            // Omission: input `slice` (len) is missing 1 char from canonical rule of len+1
            // (e.g. "sh" -> "shi", "ts" -> "tsu", "h" -> "ho"/"ha").
            if len <= 2 {
                for rule in &idx.canonical_by_len[len + 1] {
                    let target = &rule.bytes[..len + 1];
                    if let Some(missing_b) = is_one_char_omission(slice, target) {
                        // A 2-char consonant cluster missing its vowel (`sh`->`shi`, `ch`->`chi`,
                        // `ts`->`tsu`) is a very strong omission signal; single-char omissions
                        // rank below QWERTY-neighbor substitutions.
                        let tie = if len == 2 && is_vowel(missing_b) && target[..2] == slice[..2] {
                            1
                        } else if is_vowel(missing_b) {
                            4
                        } else {
                            6
                        };
                        edit_edges.push(Edge {
                            next_pos: (i + len) as u16,
                            cost_delta: COST_EDIT_TENTHS,
                            tie_break: tie,
                            emit: EmitKind::StaticPair(rule.kana_id, KANA_EMPTY_ID),
                        });
                    }
                }
            }
        }

        // Cross-syllable adjacent transposition (e.g. `nhiongo` -> `ni`+`ho`, `nihogno` -> `n`+`go`,
        // `arigtaou` -> `ga`+`to`). Swaps index `L1 - 1` and `L1` in a 6-byte stack window.
        let win_len = (n - i).min(6);
        if win_len >= 3 {
            let mut buf = [0u8; 6];
            buf[..win_len].copy_from_slice(&ascii[i..i + win_len]);
            if !buf[..win_len].contains(&0) {
                for l1 in 1..=3usize {
                    if l1 >= win_len || buf[l1 - 1] == buf[l1] {
                        continue;
                    }
                    buf.swap(l1 - 1, l1);
                    let k1 = if l1 == 1 && buf[0] == b'n' {
                        Some(idx.n_id)
                    } else {
                        idx.exact_map.get(&buf[..l1]).copied()
                    };
                    if let Some(kana1) = k1 {
                        let max_l2 = (win_len - l1).min(3);
                        for l2 in 1..=max_l2 {
                            if let Some(&kana2) = idx.exact_map.get(&buf[l1..l1 + l2]) {
                                edit_edges.push(Edge {
                                    next_pos: (i + l1 + l2) as u16,
                                    cost_delta: COST_EDIT_TENTHS,
                                    tie_break: 1,
                                    emit: EmitKind::StaticPair(kana1, kana2),
                                });
                            }
                        }
                    }
                    buf.swap(l1 - 1, l1);
                }
            }
        }

        // Keep top edit edges ordered by tie-break so DP stays well under 1ms for 40+ chars.
        edit_edges.sort_unstable_by_key(|e| (e.tie_break, e.next_pos));
        edit_edges.truncate(16);
        out.extend_from_slice(&edit_edges);
    }

    // 2c. Non-Japanese ASCII printable punctuation (`_`, `@`, `:`, `;`, `^`, `\`, `=`, `+`,
    // `*`, `(`, `)`, `{`, `}`, `'`, etc.) that is not mapped by CANONICAL_ROMAJI passes
    // through verbatim at cost 0.0 so JIS/US symbol input is never corrupted into `・`.
    if !has_exact_match && b0.is_ascii_punctuation() {
        has_exact_match = true;
        out.push(Edge {
            next_pos: (i + 1) as u16,
            cost_delta: COST_EXACT_TENTHS,
            tie_break: 0,
            emit: EmitKind::RawChar(ch),
        });
    }

    // 3. Unknown sequence fallback (cost 5.0) — guarantees a solution for every possible char.
    if !has_exact_match {
        out.push(Edge {
            next_pos: (i + 1) as u16,
            cost_delta: COST_UNKNOWN_TENTHS,
            tie_break: 10,
            emit: EmitKind::StaticPair(idx.unknown_dot_id, KANA_EMPTY_ID),
        });
    }
}

/// Converts a complete romaji string into Hiragana using the weighted lattice DP.
pub fn convert_romaji_to_hiragana(input: &str) -> String {
    RomajiLattice::decode(input).candidates[0].hiragana.clone()
}

/// Convenience helper returning the full 3-candidate weighted lattice DP result.
pub fn decode_romaji_lattice(input: &str) -> RomajiLatticeResult {
    RomajiLattice::decode(input)
}

/// Incremental wrapper around the weighted lattice DP for callers that feed characters one by one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RomajiConverter {
    raw_buffer: String,
}

impl RomajiConverter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn raw(&self) -> &str {
        &self.raw_buffer
    }

    pub fn is_empty(&self) -> bool {
        self.raw_buffer.is_empty()
    }

    pub fn clear(&mut self) {
        self.raw_buffer.clear();
    }

    pub fn push_char(&mut self, ch: char) -> RomajiLatticeResult {
        self.raw_buffer.push(ch);
        RomajiLattice::decode(&self.raw_buffer)
    }

    pub fn push_str(&mut self, s: &str) -> RomajiLatticeResult {
        self.raw_buffer.push_str(s);
        RomajiLattice::decode(&self.raw_buffer)
    }

    pub fn backspace(&mut self) -> bool {
        self.raw_buffer.pop().is_some()
    }

    /// Removes the trailing decoded kana segment (e.g. `"nihongo"` -> `"nihon"` -> `"にほん"`,
    /// `"ka"` -> `""`). Falls back to popping a single character if needed.
    pub fn backspace_kana(&mut self) -> bool {
        if self.raw_buffer.is_empty() {
            return false;
        }
        let target_char_len = RomajiLattice::last_segment_start_char_idx(&self.raw_buffer);
        let current_char_len = self.raw_buffer.chars().count();
        let keep_chars = if target_char_len < current_char_len {
            target_char_len
        } else {
            current_char_len.saturating_sub(1)
        };
        let byte_idx = self
            .raw_buffer
            .char_indices()
            .nth(keep_chars)
            .map(|(idx, _)| idx)
            .unwrap_or(self.raw_buffer.len());
        self.raw_buffer.truncate(byte_idx);
        true
    }

    pub fn decode(&self) -> RomajiLatticeResult {
        RomajiLattice::decode(&self.raw_buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn clean_exact_input_has_zero_cost_and_not_suspicious() {
        let res = decode_romaji_lattice("nihongo");
        assert_eq!(res.best().hiragana, "にほんご");
        assert_eq!(res.best_cost(), 0.0);
        assert!(!res.is_suspicious());
        assert_eq!(res.candidates.len(), 3);

        let res2 = decode_romaji_lattice("konnnichiha");
        assert_eq!(res2.best().hiragana, "こんにちは");
        assert_eq!(res2.best_cost(), 0.0);
        assert!(!res2.is_suspicious());
    }

    #[test]
    fn normalizes_uppercase_and_fullwidth_ascii() {
        let upper = decode_romaji_lattice("NIHONGO");
        assert_eq!(upper.best().hiragana, "にほんご");
        assert_eq!(upper.best_cost(), 0.0);

        let fullwidth = decode_romaji_lattice("ＮＩＨＯＮＧＯ");
        assert_eq!(fullwidth.best().hiragana, "にほんご");
        assert_eq!(fullwidth.best_cost(), 0.0);
    }

    #[test]
    fn hepburn_kunrei_mix_has_variant_cost_0_1() {
        // si -> し (0.1)
        let res_si = decode_romaji_lattice("si");
        assert_eq!(res_si.best().hiragana, "し");
        assert!((res_si.best_cost() - 0.1).abs() < 1e-5);
        assert!(res_si.is_suspicious());

        // ti -> ち, tu -> つ, hu -> ふ, zi -> じ (each 0.1)
        assert_eq!(decode_romaji_lattice("ti").best().hiragana, "ち");
        assert!((decode_romaji_lattice("ti").best_cost() - 0.1).abs() < 1e-5);

        assert_eq!(decode_romaji_lattice("tu").best().hiragana, "つ");
        assert!((decode_romaji_lattice("tu").best_cost() - 0.1).abs() < 1e-5);

        assert_eq!(decode_romaji_lattice("hu").best().hiragana, "ふ");
        assert!((decode_romaji_lattice("hu").best_cost() - 0.1).abs() < 1e-5);

        assert_eq!(decode_romaji_lattice("zi").best().hiragana, "じ");
        assert!((decode_romaji_lattice("zi").best_cost() - 0.1).abs() < 1e-5);

        // du/zu and di/ji and wo/o offer 0.1 variant as candidate
        let tsuzuri = decode_romaji_lattice("tsuzuri");
        assert!(tsuzuri.candidates.iter().any(|c| c.hiragana == "つづり" && (c.cost - 0.1).abs() < 1e-5));

        let wo = decode_romaji_lattice("wo");
        assert_eq!(wo.best().hiragana, "を");
        assert!(wo.candidates.iter().any(|c| c.hiragana == "お" && (c.cost - 0.1).abs() < 1e-5));
    }

    #[test]
    fn nasal_n_and_m_variant_shimbun() {
        let shinbun = decode_romaji_lattice("shinbun");
        assert_eq!(shinbun.best().hiragana, "しんぶん");
        assert_eq!(shinbun.best_cost(), 0.0);

        let shimbun = decode_romaji_lattice("shimbun");
        assert_eq!(shimbun.best().hiragana, "しんぶん");
        assert!((shimbun.best_cost() - 0.1).abs() < 1e-5);
        assert!(shimbun.is_suspicious());
    }

    #[test]
    fn long_vowel_ou_oo_o_dash_variants() {
        let tou = decode_romaji_lattice("tou");
        assert_eq!(tou.best().hiragana, "とう");
        assert_eq!(tou.best_cost(), 0.0);
        assert!(tou.candidates.iter().any(|c| c.hiragana == "とお" && (c.cost - 0.1).abs() < 1e-5));

        let too = decode_romaji_lattice("too");
        assert!(too.candidates.iter().any(|c| c.hiragana == "とう" && (c.cost - 0.1).abs() < 1e-5));

        let to_dash = decode_romaji_lattice("to-");
        assert!(to_dash.candidates.iter().any(|c| c.hiragana == "とう" && (c.cost - 0.1).abs() < 1e-5));
    }

    #[test]
    fn sokuon_kk_tt_ss_pp() {
        assert_eq!(convert_romaji_to_hiragana("gakkou"), "がっこう");
        assert_eq!(convert_romaji_to_hiragana("yatta"), "やった");
        assert_eq!(convert_romaji_to_hiragana("zasshi"), "ざっし");
        assert_eq!(convert_romaji_to_hiragana("kippu"), "きっぷ");
        assert_eq!(decode_romaji_lattice("gakkou").best_cost(), 0.0);
    }

    #[test]
    fn youon_kya_and_kiya_are_distinct() {
        let kya = decode_romaji_lattice("kya");
        assert_eq!(kya.best().hiragana, "きゃ");
        assert_eq!(kya.best_cost(), 0.0);

        let kiya = decode_romaji_lattice("kiya");
        assert_eq!(kiya.best().hiragana, "きや");
        assert_eq!(kiya.best_cost(), 0.0);
        // `kiya` -> `きゃ` MUST NOT be a 0.1 variant; if present, it must cost >= 1.0.
        for c in &kiya.candidates {
            if c.hiragana == "きゃ" {
                assert!(c.cost >= 1.0, "kiya -> きゃ must incur error cost, got {}", c.cost);
            }
        }
    }

    #[test]
    fn typo_omission_missing_one_char() {
        // "watashno" (missing 'i' in "shi") -> "わたしの" at cost 1.0
        let res = decode_romaji_lattice("watashno");
        assert!(
            res.candidates.iter().any(|c| c.hiragana == "わたしの" && (c.cost - 1.0).abs() < 1e-5),
            "expected わたしの at cost 1.0, got {:?}",
            res.candidates
        );
        assert!(res.is_suspicious());
    }

    #[test]
    fn typo_duplication_extra_one_char() {
        // "nihhongo" (extra 'h') -> "にほんご" at cost 1.0
        let res = decode_romaji_lattice("nihhongo");
        assert_eq!(res.best().hiragana, "にほんご");
        assert!((res.best_cost() - 1.0).abs() < 1e-5);
        assert!(res.is_suspicious());

        // "niihongo" (extra 'i') offers "にほんご" at cost 1.0
        let res2 = decode_romaji_lattice("niihongo");
        assert!(
            res2.candidates.iter().any(|c| c.hiragana == "にほんご" && (c.cost - 1.0).abs() < 1e-5),
            "expected にほんご at cost 1.0, got {:?}",
            res2.candidates
        );
    }

    #[test]
    fn typo_substitution_and_vowel_confusion() {
        // "nihongp" ('p' next to 'o' on QWERTY) -> "にほんご" at cost 1.0
        let res = decode_romaji_lattice("nihongp");
        assert_eq!(res.best().hiragana, "にほんご");
        assert!((res.best_cost() - 1.0).abs() < 1e-5);
        assert!(res.is_suspicious());

        // Vowel confusion: "nihonga" has exact "にほんが" (0.0) and vowel-swap candidate "にほんご" (1.0)
        let res_v = decode_romaji_lattice("nihonga");
        assert_eq!(res_v.best().hiragana, "にほんが");
        assert_eq!(res_v.best_cost(), 0.0);
        // Also test invalid vowel-like swap "arigatpu" -> "ありがとう" (1.0)
        let res_a = decode_romaji_lattice("arigatpu");
        assert_eq!(res_a.best().hiragana, "ありがとう");
        assert!((res_a.best_cost() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn typo_adjacent_transposition_intra_and_cross_syllable() {
        // Intra-syllable transposition: "watasih" (ih -> hi -> shi) -> "わたし" at cost 1.0
        let res1 = decode_romaji_lattice("watasih");
        assert_eq!(res1.best().hiragana, "わたし");
        assert!((res1.best_cost() - 1.0).abs() < 1e-5);

        // Cross-syllable transposition: "nhiongo" (hi <-> ih across ni|ho) -> "にほんご" at cost 1.0
        let res2 = decode_romaji_lattice("nhiongo");
        assert_eq!(res2.best().hiragana, "にほんご");
        assert!((res2.best_cost() - 1.0).abs() < 1e-5);

        // Cross-syllable transposition with 'n': "nihogno" -> "にほんご" at cost 1.0
        let res3 = decode_romaji_lattice("nihogno");
        assert_eq!(res3.best().hiragana, "にほんご");
        assert!((res3.best_cost() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn always_produces_three_candidates_for_pathological_and_long_inputs() {
        let cases = [
            "",
            "bcdfg",
            "qzxwv",
            "@@@",
            "nihongo@#$%test",
            "2026nen",
            "kyouhaiitenkinanodekouennisanponiikimasushiyoune1234567890", // >50 chars
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",       // >50 consonants
        ];

        for input in cases {
            let res = decode_romaji_lattice(input);
            assert_eq!(res.candidates.len(), 3, "input={input:?}");
            if !input.is_empty() {
                assert!(
                    !res.best().hiragana.is_empty(),
                    "non-empty input {input:?} must produce non-empty best solution"
                );
            }
            assert_eq!(res.is_suspicious(), res.best_cost() > 0.0);
        }

        // Deterministic pseudo-random ASCII fuzzing (50 inputs of lengths 1..60).
        let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789-,.?!@#$%&*'";
        let mut seed: u64 = 0x5EED_CAFE_1234_5678;
        for case_idx in 0..50usize {
            let len = (case_idx % 58) + 1;
            let mut s = String::with_capacity(len);
            for _ in 0..len {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let ch = alphabet[((seed >> 33) as usize) % alphabet.len()] as char;
                s.push(ch);
            }
            let res = decode_romaji_lattice(&s);
            assert_eq!(res.candidates.len(), 3, "random case {case_idx} ({s:?})");
            assert!(!res.best().hiragana.is_empty(), "random case {case_idx} ({s:?})");
            assert_eq!(res.is_suspicious(), res.best_cost() > 0.0);
        }

        // Unknown non-Japanese symbol incurs 5.0 cost
        let sym = decode_romaji_lattice("§");
        assert!((sym.best_cost() - 5.0).abs() < 1e-5);
        assert!(sym.is_suspicious());
    }

    #[test]
    fn jis_and_ascii_symbols_are_preserved_without_corruption() {
        // Canonical Japanese punctuation maps to Japanese symbols at cost 0.0
        assert_eq!(convert_romaji_to_hiragana("["), "「");
        assert_eq!(convert_romaji_to_hiragana("]"), "」");
        assert_eq!(convert_romaji_to_hiragana("-"), "ー");
        assert_eq!(convert_romaji_to_hiragana("~"), "〜");
        assert_eq!(convert_romaji_to_hiragana("n'"), "ん");

        // Other JIS/US ASCII symbols pass through verbatim at cost 0.0 (never turned into `・`)
        for sym in ["_", "@", ":", ";", "^", "\\", "=", "+", "*", "(", ")", "{", "}", "|", "'"] {
            let res = decode_romaji_lattice(sym);
            assert_eq!(res.best().hiragana, sym, "symbol={sym:?}");
            assert_eq!(res.best_cost(), 0.0, "symbol={sym:?}");
            assert!(!res.is_suspicious(), "symbol={sym:?}");
        }

        // Mixed romaji + JIS symbols stay intact
        let mixed = decode_romaji_lattice("nihongo_tesuto@2026:oku;");
        assert_eq!(mixed.best().hiragana, "にほんご_てすと@2026:おく;");
        assert_eq!(mixed.best_cost(), 0.0);
    }

    #[test]
    fn backspace_kana_removes_one_decoded_kana_syllable() {
        let mut conv = RomajiConverter::new();
        conv.push_str("nihongo");
        assert_eq!(conv.decode().best().hiragana, "にほんご");
        assert!(conv.backspace_kana());
        assert_eq!(conv.raw(), "nihon");
        assert_eq!(conv.decode().best().hiragana, "にほん");

        assert!(conv.backspace_kana());
        assert_eq!(conv.raw(), "niho");
        assert_eq!(conv.decode().best().hiragana, "にほ");

        let mut single = RomajiConverter::new();
        single.push_str("ka");
        assert!(single.backspace_kana());
        assert!(single.is_empty());

        let mut youon = RomajiConverter::new();
        youon.push_str("kyou");
        assert!(youon.backspace_kana());
        assert_eq!(youon.raw(), "kyo");
        assert_eq!(youon.decode().best().hiragana, "きょ");
        assert!(youon.backspace_kana());
        assert!(youon.is_empty());
    }

    #[test]
    fn punctuation_digits_and_katakana_helper() {
        assert_eq!(
            convert_romaji_to_hiragana("konnnichiha,sekai."),
            "こんにちは、せかい。"
        );
        assert_eq!(convert_romaji_to_hiragana("[tsuduri]!"), "「つづり」！");
        assert_eq!(convert_romaji_to_hiragana("2026nen"), "2026ねん");
        assert_eq!(hiragana_to_katakana("つづり123"), "ツヅリ123");
    }

    #[test]
    fn dp_speed_benchmark_40_chars() {
        // Warm up OnceLock index before timing.
        let _ = decode_romaji_lattice("nihongo");

        let clean_40 = "kyouhaiitenkinanodekouenheikimasuyoneaaa"; // 40 chars
        let typo_40 = "kyouhaiitenknanodekpuenheikmiasuyoneaaaa"; // 40 chars with 3 typos
        assert_eq!(clean_40.len(), 40);
        assert_eq!(typo_40.len(), 40);

        let iterations = 100;
        let t0 = Instant::now();
        for _ in 0..iterations {
            let r = decode_romaji_lattice(clean_40);
            assert_eq!(r.best_cost(), 0.0);
        }
        let clean_avg_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / iterations as f64;

        let t1 = Instant::now();
        for _ in 0..iterations {
            let r = decode_romaji_lattice(typo_40);
            assert!(r.is_suspicious());
        }
        let typo_avg_us = t1.elapsed().as_secs_f64() * 1_000_000.0 / iterations as f64;

        eprintln!(
            "[DP BENCH 40 chars] clean avg = {clean_avg_us:.1} us, typo avg = {typo_avg_us:.1} us"
        );
        // Keep generous bound in debug builds; release builds run far below 1ms (1000 us).
        #[cfg(not(debug_assertions))]
        {
            assert!(
                clean_avg_us < 1000.0,
                "40-char clean DP exceeded 1ms: {clean_avg_us:.1} us"
            );
            assert!(
                typo_avg_us < 1000.0,
                "40-char typo DP exceeded 1ms: {typo_avg_us:.1} us"
            );
        }
    }
}
