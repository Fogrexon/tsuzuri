//! Deterministic Romaji-to-Hiragana converter (model-free).
//!
//! Converts ASCII keystrokes incrementally into Hiragana using standard
//! Hepburn and Kunrei-shiki mappings, common Japanese IME extensions
//! (`xtu`/`ltu`, `shi`/`si`, `chi`/`ti`, `tsu`/`tu`, `fu`/`hu`, etc.),
//! sokuon doubling (`kk` -> `っ` + `k`), and syllabic `ん` rules.

/// Incremental deterministic romaji-to-hiragana converter.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RomajiConverter {
    pending: String,
}

/// Static romaji table. Ordered from longest to shortest where prefixes overlap
/// is not required because lookup checks exact match vs prefix match, but keeping
/// entries sorted and clean makes maintenance easy.
const ROMAJI_TABLE: &[(&str, &str)] = &[
    // Basic vowels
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
    ("ca", "か"),
    ("cu", "く"),
    ("co", "こ"),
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
    ("qa", "くぁ"),
    ("qi", "くぃ"),
    ("qu", "く"),
    ("qe", "くぇ"),
    ("qo", "くぉ"),
    ("qwa", "くぁ"),
    ("qwi", "くぃ"),
    ("qwu", "くぅ"),
    ("qwe", "くぇ"),
    ("qwo", "くぉ"),
    ("qya", "くゃ"),
    ("qyu", "くゅ"),
    ("qyo", "くょ"),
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
    // S-row
    ("sa", "さ"),
    ("si", "し"),
    ("shi", "し"),
    ("ci", "し"),
    ("su", "す"),
    ("se", "せ"),
    ("ce", "せ"),
    ("so", "そ"),
    ("sya", "しゃ"),
    ("syi", "しぃ"),
    ("syu", "しゅ"),
    ("sye", "しぇ"),
    ("syo", "しょ"),
    ("sha", "しゃ"),
    ("shu", "しゅ"),
    ("she", "しぇ"),
    ("sho", "しょ"),
    ("swa", "すぁ"),
    ("swi", "すぃ"),
    ("swu", "すぅ"),
    ("swe", "すぇ"),
    ("swo", "すぉ"),
    // Z/J-row
    ("za", "ざ"),
    ("zi", "じ"),
    ("ji", "じ"),
    ("zu", "ず"),
    ("ze", "ぜ"),
    ("zo", "ぞ"),
    ("zya", "じゃ"),
    ("zyi", "じぃ"),
    ("zyu", "じゅ"),
    ("zye", "じぇ"),
    ("zyo", "じょ"),
    ("ja", "じゃ"),
    ("ju", "じゅ"),
    ("je", "じぇ"),
    ("jo", "じょ"),
    ("jya", "じゃ"),
    ("jyi", "じぃ"),
    ("jyu", "じゅ"),
    ("jye", "じぇ"),
    ("jyo", "じょ"),
    // T-row
    ("ta", "た"),
    ("ti", "ち"),
    ("chi", "ち"),
    ("tu", "つ"),
    ("tsu", "つ"),
    ("te", "て"),
    ("to", "と"),
    ("tya", "ちゃ"),
    ("tyi", "ちぃ"),
    ("tyu", "ちゅ"),
    ("tye", "ちぇ"),
    ("tyo", "ちょ"),
    ("cha", "ちゃ"),
    ("chu", "ちゅ"),
    ("che", "ちぇ"),
    ("cho", "ちょ"),
    ("cya", "ちゃ"),
    ("cyi", "ちぃ"),
    ("cyu", "ちゅ"),
    ("cye", "ちぇ"),
    ("cyo", "ちょ"),
    // Common Hepburn sokuon + ch (e.g., matcha -> まっちゃ)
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
    ("twa", "とぁ"),
    ("twi", "とぃ"),
    ("twu", "とぅ"),
    ("twe", "とぇ"),
    ("two", "とぉ"),
    // D-row
    ("da", "だ"),
    ("di", "ぢ"),
    ("du", "づ"),
    ("de", "で"),
    ("do", "ど"),
    ("dya", "ぢゃ"),
    ("dyi", "ぢぃ"),
    ("dyu", "ぢゅ"),
    ("dye", "ぢぇ"),
    ("dyo", "ぢょ"),
    ("dha", "でゃ"),
    ("dhi", "でぃ"),
    ("dhu", "でゅ"),
    ("dhe", "でぇ"),
    ("dho", "でょ"),
    ("dwa", "どぁ"),
    ("dwi", "どぃ"),
    ("dwu", "どぅ"),
    ("dwe", "どぇ"),
    ("dwo", "どぉ"),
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
    // H/F-row
    ("ha", "は"),
    ("hi", "ひ"),
    ("hu", "ふ"),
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
    ("fya", "ふゃ"),
    ("fyu", "ふゅ"),
    ("fyo", "ふょ"),
    ("fwa", "ふぁ"),
    ("fwi", "ふぃ"),
    ("fwu", "ふぅ"),
    ("fwe", "ふぇ"),
    ("fwo", "ふぉ"),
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
    ("yi", "い"),
    ("yu", "ゆ"),
    ("ye", "いぇ"),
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
    ("wu", "う"),
    ("we", "うぇ"),
    ("wo", "を"),
    ("wyi", "ゐ"),
    ("wye", "ゑ"),
    ("wha", "うぁ"),
    ("whi", "うぃ"),
    ("whu", "う"),
    ("whe", "うぇ"),
    ("who", "うぉ"),
    // V-row
    ("va", "ゔぁ"),
    ("vi", "ゔぃ"),
    ("vu", "ゔ"),
    ("ve", "ゔぇ"),
    ("vo", "ゔぉ"),
    ("vya", "ゔゃ"),
    ("vyi", "ゔぃ"),
    ("vyu", "ゔゅ"),
    ("vye", "ゔぇ"),
    ("vyo", "ゔょ"),
    // Small kana (l- and x- prefixes)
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
    ("lyi", "ぃ"),
    ("lyu", "ゅ"),
    ("lye", "ぇ"),
    ("lyo", "ょ"),
    ("xya", "ゃ"),
    ("xyi", "ぃ"),
    ("xyu", "ゅ"),
    ("xye", "ぇ"),
    ("xyo", "ょ"),
    ("ltu", "っ"),
    ("ltsu", "っ"),
    ("xtu", "っ"),
    ("xtsu", "っ"),
    ("lwa", "ゎ"),
    ("xwa", "ゎ"),
    ("lka", "ヵ"),
    ("xka", "ヵ"),
    ("lke", "ヶ"),
    ("xke", "ヶ"),
    // Punctuation & symbols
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

fn lookup_exact(s: &str) -> Option<&'static str> {
    ROMAJI_TABLE
        .iter()
        .find_map(|(k, v)| if *k == s { Some(*v) } else { None })
}

fn has_prefix(s: &str) -> bool {
    ROMAJI_TABLE.iter().any(|(k, _)| k.starts_with(s))
}

fn is_sokuon_consonant(c: char) -> bool {
    matches!(
        c,
        'b' | 'c'
            | 'd'
            | 'f'
            | 'g'
            | 'h'
            | 'j'
            | 'k'
            | 'm'
            | 'p'
            | 'q'
            | 'r'
            | 's'
            | 't'
            | 'v'
            | 'w'
            | 'y'
            | 'z'
    )
}

impl RomajiConverter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the uncommitted romaji buffer (e.g. `"sh"` while typing `"shi"`).
    pub fn pending(&self) -> &str {
        &self.pending
    }

    /// Clears the pending romaji buffer.
    pub fn clear(&mut self) {
        self.pending.clear();
    }

    /// Removes the last pending romaji character. Returns `true` if a character was removed.
    pub fn backspace(&mut self) -> bool {
        self.pending.pop().is_some()
    }

    /// Feeds a single character and returns any newly finalized Hiragana / symbol text.
    pub fn push_char(&mut self, raw_ch: char) -> String {
        let ch = raw_ch.to_ascii_lowercase();
        let mut out = String::new();
        self.pending.push(ch);

        loop {
            if self.pending.is_empty() {
                break;
            }

            // 1. Exact table match (e.g., "ka" -> "か", "nn" -> "ん", "tcha" -> "っちゃ")
            if let Some(kana) = lookup_exact(&self.pending) {
                out.push_str(kana);
                self.pending.clear();
                break;
            }

            // 2. Valid prefix of a longer romaji sequence (e.g., "k", "sh", "ts", "tch", "n")
            if has_prefix(&self.pending) {
                break;
            }

            // 3. No table entry starts with `self.pending`. Resolve the head deterministically.
            let chars: Vec<char> = self.pending.chars().collect();

            // 3a. Syllabic 'n' followed by non-vowel / non-'y' / non-'n' / non-'\'' (e.g. "nt" -> "ん" + "t")
            if chars.len() >= 2 && chars[0] == 'n' {
                out.push('ん');
                self.pending.remove(0);
                continue;
            }

            // 3b. Sokuon double consonant (e.g. "kk" -> "っ" + "k")
            if chars.len() >= 2 && chars[0] == chars[1] && is_sokuon_consonant(chars[0]) {
                out.push('っ');
                self.pending.remove(0);
                continue;
            }

            // 3c. Otherwise emit the leading unmatched character verbatim and retry the remainder.
            let first = self.pending.remove(0);
            out.push(first);
        }

        out
    }

    /// Feeds a string slice character-by-character and returns finalized Hiragana.
    pub fn push_str(&mut self, input: &str) -> String {
        let mut out = String::new();
        for ch in input.chars() {
            out.push_str(&self.push_char(ch));
        }
        out
    }

    /// Flushes any trailing pending romaji (e.g., trailing `'n'` becomes `'ん'`).
    pub fn flush(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let flushed = if self.pending == "n" {
            "ん".to_string()
        } else {
            self.pending.clone()
        };
        self.pending.clear();
        flushed
    }
}

/// Converts a complete romaji string into Hiragana deterministically.
pub fn convert_romaji_to_hiragana(input: &str) -> String {
    let mut conv = RomajiConverter::new();
    let mut out = conv.push_str(input);
    out.push_str(&conv.flush());
    out
}

/// Converts Hiragana characters (`ぁ`..=`ゖ`) to their Katakana equivalents (`ァ`..=`ヶ`).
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_gojuon_and_vowels() {
        assert_eq!(convert_romaji_to_hiragana("aiueo"), "あいうえお");
        assert_eq!(convert_romaji_to_hiragana("kakikukeko"), "かきくけこ");
        assert_eq!(convert_romaji_to_hiragana("sasisuseso"), "さしすせそ");
        assert_eq!(convert_romaji_to_hiragana("tatituteto"), "たちつてと");
        assert_eq!(convert_romaji_to_hiragana("naninuneno"), "なにぬねの");
        assert_eq!(convert_romaji_to_hiragana("hahihuheho"), "はひふへほ");
        assert_eq!(convert_romaji_to_hiragana("mamimumemo"), "まみむめも");
        assert_eq!(convert_romaji_to_hiragana("yayuyo"), "やゆよ");
        assert_eq!(convert_romaji_to_hiragana("rarirurero"), "らりるれろ");
        assert_eq!(convert_romaji_to_hiragana("wawo"), "わを");
    }

    #[test]
    fn hepburn_and_kunrei_variants() {
        assert_eq!(convert_romaji_to_hiragana("shichitsufuji"), "しちつふじ");
        assert_eq!(convert_romaji_to_hiragana("sitituhuzi"), "しちつふじ");
        assert_eq!(convert_romaji_to_hiragana("shashusho"), "しゃしゅしょ");
        assert_eq!(convert_romaji_to_hiragana("syasyusyo"), "しゃしゅしょ");
        assert_eq!(convert_romaji_to_hiragana("chachucho"), "ちゃちゅちょ");
        assert_eq!(convert_romaji_to_hiragana("tyatyutyo"), "ちゃちゅちょ");
        assert_eq!(convert_romaji_to_hiragana("jajujo"), "じゃじゅじょ");
        assert_eq!(convert_romaji_to_hiragana("zyazyuzyo"), "じゃじゅじょ");
    }

    #[test]
    fn syllabic_n_rules() {
        assert_eq!(convert_romaji_to_hiragana("nihongo"), "にほんご");
        assert_eq!(convert_romaji_to_hiragana("kantan"), "かんたん");
        assert_eq!(convert_romaji_to_hiragana("konnnichiha"), "こんにちは");
        assert_eq!(convert_romaji_to_hiragana("kon'nichiha"), "こんにちは");
        assert_eq!(convert_romaji_to_hiragana("honnya"), "ほんや");
        assert_eq!(convert_romaji_to_hiragana("hon'ya"), "ほんや");
        assert_eq!(convert_romaji_to_hiragana("nyanko"), "にゃんこ");
        assert_eq!(convert_romaji_to_hiragana("shinpai"), "しんぱい");
        assert_eq!(convert_romaji_to_hiragana("xn"), "ん");
        assert_eq!(convert_romaji_to_hiragana("n."), "ん。");
    }

    #[test]
    fn sokuon_double_consonants_and_tch() {
        assert_eq!(convert_romaji_to_hiragana("gakkou"), "がっこう");
        assert_eq!(convert_romaji_to_hiragana("kippu"), "きっぷ");
        assert_eq!(convert_romaji_to_hiragana("zasshi"), "ざっし");
        assert_eq!(convert_romaji_to_hiragana("yatta"), "やった");
        assert_eq!(convert_romaji_to_hiragana("nippon"), "にっぽん");
        assert_eq!(convert_romaji_to_hiragana("matcha"), "まっちゃ");
        assert_eq!(convert_romaji_to_hiragana("beddo"), "べっど");
        assert_eq!(convert_romaji_to_hiragana("xtu"), "っ");
        assert_eq!(convert_romaji_to_hiragana("ltsu"), "っ");
    }

    #[test]
    fn small_kana_and_extended_loanwords() {
        assert_eq!(convert_romaji_to_hiragana("fa-suto"), "ふぁーすと");
        assert_eq!(convert_romaji_to_hiragana("pa-thi-"), "ぱーてぃー");
        assert_eq!(convert_romaji_to_hiragana("vaiorin"), "ゔぁいおりん");
        assert_eq!(convert_romaji_to_hiragana("la,li,lu,le,lo"), "ぁ、ぃ、ぅ、ぇ、ぉ");
        assert_eq!(convert_romaji_to_hiragana("xya,xyu,xyo"), "ゃ、ゅ、ょ");
        assert_eq!(convert_romaji_to_hiragana("tsuduri"), "つづり");
        assert_eq!(convert_romaji_to_hiragana("tsuzuri"), "つずり");
    }

    #[test]
    fn punctuation_and_digits() {
        assert_eq!(
            convert_romaji_to_hiragana("konnnichiha,sekai."),
            "こんにちは、せかい。"
        );
        assert_eq!(convert_romaji_to_hiragana("[tsuduri]!"), "「つづり」！");
        assert_eq!(convert_romaji_to_hiragana("ra-men?"), "らーめん？");
        assert_eq!(convert_romaji_to_hiragana("2026nen"), "2026ねん");
    }

    #[test]
    fn incremental_push_and_backspace() {
        let mut conv = RomajiConverter::new();
        assert_eq!(conv.push_char('s'), "");
        assert_eq!(conv.pending(), "s");
        assert_eq!(conv.push_char('h'), "");
        assert_eq!(conv.pending(), "sh");
        assert!(conv.backspace());
        assert_eq!(conv.pending(), "s");
        assert_eq!(conv.push_char('a'), "さ");
        assert_eq!(conv.pending(), "");
        assert!(!conv.backspace());
    }

    #[test]
    fn uppercase_normalized_and_katakana_helper() {
        assert_eq!(convert_romaji_to_hiragana("NIHONGO"), "にほんご");
        assert_eq!(hiragana_to_katakana("つづり123"), "ツヅリ123");
    }

    #[test]
    fn edge_cases_n_and_sokuon_and_flush() {
        assert_eq!(convert_romaji_to_hiragana("annnai"), "あんない");
        assert_eq!(convert_romaji_to_hiragana("an'nai"), "あんない");
        assert_eq!(convert_romaji_to_hiragana("annai"), "あんあい");
        assert_eq!(convert_romaji_to_hiragana("kkya"), "っきゃ");
        assert_eq!(convert_romaji_to_hiragana("ttsu"), "っつ");

        let mut conv = RomajiConverter::new();
        assert_eq!(conv.push_str("ka"), "か");
        assert_eq!(conv.push_char('n'), "");
        assert_eq!(conv.flush(), "ん");
        assert_eq!(conv.push_char('k'), "");
        assert_eq!(conv.flush(), "k");
    }
}
