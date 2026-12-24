//! Explicit canonical romaji table and known spelling variant table (SPEC.md §3.2).
//!
//! Kept as standalone data tables so that variant coverage, Hepburn/Kunrei
//! correspondences, nasal `n`/`m`, long vowels, sokuon, and the intentional
//! separation of `kya` vs `kiya` can be audited and unit-tested directly.

/// Cost constants defined by SPEC.md §3.1, represented both in exact tenths (`u32`)
/// for drift-free DP arithmetic and as `f32` for public APIs.
pub const COST_EXACT_TENTHS: u32 = 0; // 0.0
pub const COST_VARIANT_TENTHS: u32 = 1; // 0.1
pub const COST_EDIT_TENTHS: u32 = 10; // 1.0
pub const COST_UNKNOWN_TENTHS: u32 = 50; // 5.0

pub const COST_EXACT: f32 = 0.0;
pub const COST_VARIANT: f32 = 0.1;
pub const COST_EDIT: f32 = 1.0;
pub const COST_UNKNOWN: f32 = 5.0;

/// Category of a known spelling variant (cost 0.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariantKind {
    /// Hepburn / Kunrei-shiki alternation (`si/shi`, `ti/chi`, `tu/tsu`, `hu/fu`,
    /// `zi/ji`, `di/ji`, `du/zu`, `wo/o`, and Kunrei youon `sy*`/`ty*`/`zy*`).
    HepburnKunrei,
    /// Syllabic nasal `m` before labial consonants (`b`, `p`, `m`), e.g. `shimbun`.
    NasalNM,
    /// Long vowel alternations (`ou` / `oo` / `o-`, etc.).
    LongVowel,
    /// Sokuon (`っ`) spelling variants beyond canonical double consonants.
    Sokuon,
}

/// An explicit known-variant mapping (cost = 0.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariantEntry {
    pub romaji: &'static str,
    pub kana: &'static str,
    pub kind: VariantKind,
}

/// Canonical romaji-to-hiragana entries (exact match cost = 0.0).
///
/// Hepburn forms (`shi`, `chi`, `tsu`, `fu`, `ji`, `sha`, `cha`, `ja`, ...) are
/// canonical (0.0). Kunrei equivalents (`si`, `ti`, `tu`, `hu`, `zi`, ...) live
/// in [`KNOWN_VARIANTS`] with cost 0.1 per SPEC.md §3.2.
///
/// Note on youon / small kana (SPEC.md §3.2):
/// `kya` -> `きゃ` is canonical (0.0), while `kiya` -> `き` + `や` (`きや`) is
/// canonical (0.0). `kiya` -> `きゃ` is deliberately NOT in [`KNOWN_VARIANTS`]
/// so converting `kiya` to `きゃ` incurs the 1-char edit cost (1.0).
pub const CANONICAL_ROMAJI: &[(&str, &str)] = &[
    // Vowels
    ("a", "あ"),
    ("i", "い"),
    ("u", "う"),
    ("e", "え"),
    ("o", "お"),
    // K-row
    ("ka", "か"),
    ("ki", "き"),
    ("ku", "く"),
    ("ke", "け"),
    ("ko", "こ"),
    ("kya", "きゃ"),
    ("kyi", "きぃ"),
    ("kyu", "きゅ"),
    ("kye", "きぇ"),
    ("kyo", "きょ"),
    ("kwa", "くぁ"),
    ("kwi", "くぃ"),
    ("kwu", "くぅ"),
    ("kwe", "くぇ"),
    ("kwo", "くぉ"),
    // G-row
    ("ga", "が"),
    ("gi", "ぎ"),
    ("gu", "ぐ"),
    ("ge", "げ"),
    ("go", "ご"),
    ("gya", "ぎゃ"),
    ("gyi", "ぎぃ"),
    ("gyu", "ぎゅ"),
    ("gye", "ぎぇ"),
    ("gyo", "ぎょ"),
    ("gwa", "ぐぁ"),
    ("gwi", "ぐぃ"),
    ("gwu", "ぐぅ"),
    ("gwe", "ぐぇ"),
    ("gwo", "ぐぉ"),
    // S-row (Hepburn canonical)
    ("sa", "さ"),
    ("shi", "し"),
    ("su", "す"),
    ("se", "せ"),
    ("so", "そ"),
    ("sha", "しゃ"),
    ("shu", "しゅ"),
    ("she", "しぇ"),
    ("sho", "しょ"),
    // Z/J-row (Hepburn canonical)
    ("za", "ざ"),
    ("ji", "じ"),
    ("zu", "ず"),
    ("ze", "ぜ"),
    ("zo", "ぞ"),
    ("ja", "じゃ"),
    ("ju", "じゅ"),
    ("je", "じぇ"),
    ("jo", "じょ"),
    // T-row (Hepburn canonical)
    ("ta", "た"),
    ("chi", "ち"),
    ("tsu", "つ"),
    ("te", "て"),
    ("to", "と"),
    ("cha", "ちゃ"),
    ("chu", "ちゅ"),
    ("che", "ちぇ"),
    ("cho", "ちょ"),
    ("tcha", "っちゃ"),
    ("tchi", "っち"),
    ("tchu", "っちゅ"),
    ("tche", "っちぇ"),
    ("tcho", "っちょ"),
    ("tsa", "つぁ"),
    ("tsi", "つぃ"),
    ("tse", "つぇ"),
    ("tso", "つぉ"),
    ("tha", "てゃ"),
    ("thi", "てぃ"),
    ("thu", "てゅ"),
    ("the", "てぇ"),
    ("tho", "てょ"),
    ("twu", "とぅ"),
    // D-row
    ("da", "だ"),
    ("di", "ぢ"),
    ("du", "づ"),
    ("de", "で"),
    ("do", "ど"),
    ("dya", "ぢゃ"),
    ("dyu", "ぢゅ"),
    ("dyo", "ぢょ"),
    ("dha", "でゃ"),
    ("dhi", "でぃ"),
    ("dhu", "でゅ"),
    ("dhe", "でぇ"),
    ("dho", "でょ"),
    ("dwu", "どぅ"),
    // N-row
    ("na", "な"),
    ("ni", "に"),
    ("nu", "ぬ"),
    ("ne", "ね"),
    ("no", "の"),
    ("nya", "にゃ"),
    ("nyi", "にぃ"),
    ("nyu", "にゅ"),
    ("nye", "にぇ"),
    ("nyo", "にょ"),
    ("nn", "ん"),
    ("n'", "ん"),
    ("xn", "ん"),
    // H/F-row (Hepburn canonical)
    ("ha", "は"),
    ("hi", "ひ"),
    ("fu", "ふ"),
    ("he", "へ"),
    ("ho", "ほ"),
    ("hya", "ひゃ"),
    ("hyi", "ひぃ"),
    ("hyu", "ひゅ"),
    ("hye", "ひぇ"),
    ("hyo", "ひょ"),
    ("fa", "ふぁ"),
    ("fi", "ふぃ"),
    ("fe", "ふぇ"),
    ("fo", "ふぉ"),
    ("fyu", "ふゅ"),
    // B-row
    ("ba", "ば"),
    ("bi", "び"),
    ("bu", "ぶ"),
    ("be", "べ"),
    ("bo", "ぼ"),
    ("bya", "びゃ"),
    ("byi", "びぃ"),
    ("byu", "びゅ"),
    ("bye", "びぇ"),
    ("byo", "びょ"),
    // P-row
    ("pa", "ぱ"),
    ("pi", "ぴ"),
    ("pu", "ぷ"),
    ("pe", "ぺ"),
    ("po", "ぽ"),
    ("pya", "ぴゃ"),
    ("pyi", "ぴぃ"),
    ("pyu", "ぴゅ"),
    ("pye", "ぴぇ"),
    ("pyo", "ぴょ"),
    // M-row
    ("ma", "ま"),
    ("mi", "み"),
    ("mu", "む"),
    ("me", "め"),
    ("mo", "も"),
    ("mya", "みゃ"),
    ("myi", "みぃ"),
    ("myu", "みゅ"),
    ("mye", "みぇ"),
    ("myo", "みょ"),
    // Y-row
    ("ya", "や"),
    ("yu", "ゆ"),
    ("yo", "よ"),
    // R-row
    ("ra", "ら"),
    ("ri", "り"),
    ("ru", "る"),
    ("re", "れ"),
    ("ro", "ろ"),
    ("rya", "りゃ"),
    ("ryi", "りぃ"),
    ("ryu", "りゅ"),
    ("rye", "りぇ"),
    ("ryo", "りょ"),
    // W-row
    ("wa", "わ"),
    ("wi", "うぃ"),
    ("we", "うぇ"),
    ("wo", "を"),
    // V-row
    ("va", "ゔぁ"),
    ("vi", "ゔぃ"),
    ("vu", "ゔ"),
    ("ve", "ゔぇ"),
    ("vo", "ゔぉ"),
    // Small kana
    ("la", "ぁ"),
    ("li", "ぃ"),
    ("lu", "ぅ"),
    ("le", "ぇ"),
    ("lo", "ぉ"),
    ("xa", "ぁ"),
    ("xi", "ぃ"),
    ("xu", "ぅ"),
    ("xe", "ぇ"),
    ("xo", "ぉ"),
    ("lya", "ゃ"),
    ("lyu", "ゅ"),
    ("lyo", "ょ"),
    ("xya", "ゃ"),
    ("xyu", "ゅ"),
    ("xyo", "ょ"),
    ("ltu", "っ"),
    ("ltsu", "っ"),
    ("xtu", "っ"),
    ("xtsu", "っ"),
    ("lwa", "ゎ"),
    ("xwa", "ゎ"),
    // Punctuation
    ("-", "ー"),
    (",", "、"),
    (".", "。"),
    ("[", "「"),
    ("]", "」"),
    ("/", "・"),
    ("?", "？"),
    ("!", "！"),
    ("~", "〜"),
];

/// Canonical consonants that form sokuon (`っ`) when doubled (e.g. `kk`, `tt`, `ss`, `pp`).
pub const SOKUON_CANONICAL_CONSONANTS: &[u8] =
    b"kstpcdgbzjfv";

/// Labial consonants before which `m` is a known variant of syllabic `ん` (cost 0.1),
/// e.g. `shimbun` -> `しんぶん`, `tempura` -> `てんぷら`.
pub const NASAL_M_FOLLOWERS: &[u8] = b"bpm";

/// Explicit known-variant table (cost = 0.1 per SPEC.md §3.2).
pub const KNOWN_VARIANTS: &[VariantEntry] = &[
    // 1. Hepburn / Kunrei-shiki alternation
    VariantEntry { romaji: "si", kana: "し", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "ti", kana: "ち", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "tu", kana: "つ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "hu", kana: "ふ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "zi", kana: "じ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "di", kana: "じ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "ji", kana: "ぢ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "du", kana: "ず", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "zu", kana: "づ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "wo", kana: "お", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "o", kana: "を", kind: VariantKind::HepburnKunrei },
    // Kunrei palatalized syllables & common IME aliases
    VariantEntry { romaji: "sya", kana: "しゃ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "syu", kana: "しゅ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "sye", kana: "しぇ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "syo", kana: "しょ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "tya", kana: "ちゃ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "tyu", kana: "ちゅ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "tye", kana: "ちぇ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "tyo", kana: "ちょ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "cya", kana: "ちゃ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "cyu", kana: "ちゅ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "cyo", kana: "ちょ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "zya", kana: "じゃ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "zyu", kana: "じゅ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "zye", kana: "じぇ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "zyo", kana: "じょ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "jya", kana: "じゃ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "jyu", kana: "じゅ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "jyo", kana: "じょ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "ca", kana: "か", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "ci", kana: "し", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "cu", kana: "く", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "ce", kana: "せ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "co", kana: "こ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "qa", kana: "くぁ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "qi", kana: "くぃ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "qu", kana: "く", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "qe", kana: "くぇ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "qo", kana: "くぉ", kind: VariantKind::HepburnKunrei },
    VariantEntry { romaji: "ye", kana: "いぇ", kind: VariantKind::HepburnKunrei },
    // 2. Long vowel alternations (`ou` / `oo` / `o-`)
    VariantEntry { romaji: "oo", kana: "おう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "o-", kana: "おう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ou", kana: "おお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "o-", kana: "おお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ou", kana: "おー", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "oo", kana: "おー", kind: VariantKind::LongVowel },
    // Common consonant+long-vowel patterns so `toukyou` / `tookyoo` / `to-kyo-` all share 0.1 cost
    VariantEntry { romaji: "kou", kana: "こお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "koo", kana: "こう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ko-", kana: "こう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "sou", kana: "そお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "soo", kana: "そう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "so-", kana: "そう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "tou", kana: "とお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "too", kana: "とう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "to-", kana: "とう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "nou", kana: "のお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "noo", kana: "のう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "no-", kana: "のう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "hou", kana: "ほお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "hoo", kana: "ほう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ho-", kana: "ほう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "mou", kana: "もお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "moo", kana: "もう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "mo-", kana: "もう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "you", kana: "よお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "yoo", kana: "よう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "yo-", kana: "よう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "rou", kana: "ろお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "roo", kana: "ろう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ro-", kana: "ろう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "gou", kana: "ごお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "goo", kana: "ごう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "go-", kana: "ごう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "zou", kana: "ぞお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "zoo", kana: "ぞう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "zo-", kana: "ぞう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "dou", kana: "どお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "doo", kana: "どう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "do-", kana: "どう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "bou", kana: "ぼお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "boo", kana: "ぼう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "bo-", kana: "ぼう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "pou", kana: "ぽお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "poo", kana: "ぽう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "po-", kana: "ぽう", kind: VariantKind::LongVowel },
    // Palatalized o-row long vowels
    VariantEntry { romaji: "kyou", kana: "きょお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "kyoo", kana: "きょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "kyo-", kana: "きょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "shou", kana: "しょお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "shoo", kana: "しょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "sho-", kana: "しょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "chou", kana: "ちょお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "choo", kana: "ちょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "cho-", kana: "ちょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "jou", kana: "じょお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "joo", kana: "じょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "jo-", kana: "じょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ryou", kana: "りょお", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ryoo", kana: "りょう", kind: VariantKind::LongVowel },
    VariantEntry { romaji: "ryo-", kana: "りょう", kind: VariantKind::LongVowel },
    // 3. Sokuon non-canonical variant & nasal m'
    VariantEntry { romaji: "m'", kana: "ん", kind: VariantKind::NasalNM },
    VariantEntry { romaji: "ck", kana: "っk", kind: VariantKind::Sokuon },
];

/// Helper to query whether `(romaji, kana)` is explicitly registered as a known 0.1 variant.
pub fn find_known_variant(romaji: &str, kana: &str) -> Option<&'static VariantEntry> {
    KNOWN_VARIANTS
        .iter()
        .find(|e| e.romaji == romaji && e.kana == kana)
}

/// Checks if a consonant can form a canonical sokuon (`っ`) when doubled.
pub fn is_canonical_sokuon_consonant(b: u8) -> bool {
    SOKUON_CANONICAL_CONSONANTS.contains(&b)
}

/// Checks if `m` followed by `next` is a known `ん` variant (e.g. `mb`, `mp`, `mm`).
pub fn is_nasal_m_follower(next: u8) -> bool {
    NASAL_M_FOLLOWERS.contains(&next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_table_contains_all_spec_3_2_categories() {
        // Hepburn/Kunrei
        assert!(find_known_variant("si", "し").is_some());
        assert!(find_known_variant("ti", "ち").is_some());
        assert!(find_known_variant("tu", "つ").is_some());
        assert!(find_known_variant("hu", "ふ").is_some());
        assert!(find_known_variant("zi", "じ").is_some());
        assert!(find_known_variant("di", "じ").is_some());
        assert!(find_known_variant("du", "ず").is_some());
        assert!(find_known_variant("wo", "お").is_some());
        assert!(find_known_variant("o", "を").is_some());

        // Long vowel ou / oo / o-
        assert!(find_known_variant("oo", "おう").is_some());
        assert!(find_known_variant("o-", "おう").is_some());
        assert!(find_known_variant("ou", "おお").is_some());

        // Nasal n/m
        assert!(is_nasal_m_follower(b'b'));
        assert!(is_nasal_m_follower(b'p'));

        // Sokuon kk/tt/ss/pp
        for &c in b"ktsp" {
            assert!(is_canonical_sokuon_consonant(c));
        }

        // Small kana: kiya -> きゃ MUST NOT be a known 0.1 variant
        assert!(find_known_variant("kiya", "きゃ").is_none());
    }
}
