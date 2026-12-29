//! Embedded English & tech/brand word dictionary for direct ASCII/English candidates.
//!
//! Word list data (`crates/tsuzuri-core/data/english_words.txt`, ~63,849 common
//! lowercase English words) is derived from Debian `wamerican` (SCOWL levels 10-50).
//! See `crates/tsuzuri-core/data/SCOWL-COPYRIGHT.txt` for the verbatim permissive
//! copyright and license notices.
//!
//! Lookup is pure in-memory binary search (`OnceLock<Vec<&'static str>>`), taking
//! sub-microsecond time with zero runtime filesystem I/O so it works identically in
//! both `tsuzuri-win.exe` and sandboxed `tsuzuri_tsf.dll` host processes.

use std::sync::OnceLock;

const SCOWL_WORDS_RAW: &str = include_str!("../data/english_words.txt");

static SCOWL_WORDS: OnceLock<Vec<&'static str>> = OnceLock::new();

fn scowl_words() -> &'static [&'static str] {
    SCOWL_WORDS
        .get_or_init(|| {
            SCOWL_WORDS_RAW
                .lines()
                .filter(|line| !line.is_empty())
                .collect()
        })
        .as_slice()
}

/// Curated tech, brand, and acronym table: `(lowercase_key, canonical_display, force_priority)`.
///
/// MUST stay sorted lexicographically by `lowercase_key` (enforced by unit test).
/// `force_priority = true` is reserved ONLY for unambiguous English/tech terms that
/// should rank ahead of Japanese candidates even if their letters happen to decode
/// with zero romaji DP cost (e.g. `wifi`, `openai`, `gemini`, `api`, `ime`, `amazon`).
/// Words that collide with common Japanese romaji (e.g. `go`, `uri`, `deno`, `bun`,
/// `cuda`, `make`, `take`, `sake`, `sushi`, `safari`, `line`) are NOT marked
/// `force_priority = true`.
const TECH_BRAND_WORDS: &[(&str, &str, bool)] = &[
    ("amazon", "Amazon", true),
    ("amd", "AMD", true),
    ("android", "Android", true),
    ("anthropic", "Anthropic", true),
    ("api", "API", true),
    ("apple", "Apple", true),
    ("ascii", "ASCII", true),
    ("aws", "AWS", true),
    ("azure", "Azure", true),
    ("bios", "BIOS", true),
    ("bitbucket", "Bitbucket", true),
    ("bluetooth", "Bluetooth", true),
    ("caddy", "Caddy", true),
    ("cargo", "Cargo", true),
    ("chatgpt", "ChatGPT", true),
    ("chrome", "Chrome", true),
    ("claude", "Claude", true),
    ("cli", "CLI", true),
    ("cloudflare", "Cloudflare", true),
    ("copilot", "Copilot", true),
    ("cpu", "CPU", true),
    ("cron", "cron", true),
    ("css", "CSS", true),
    ("csv", "CSV", true),
    ("deepseek", "DeepSeek", true),
    ("discord", "Discord", true),
    ("dll", "DLL", true),
    ("dns", "DNS", true),
    ("docker", "Docker", true),
    ("edge", "Edge", false),
    ("excel", "Excel", true),
    ("exe", "EXE", true),
    ("facebook", "Facebook", true),
    ("figma", "Figma", true),
    ("firebase", "Firebase", true),
    ("firefox", "Firefox", true),
    ("gcp", "GCP", true),
    ("gemini", "Gemini", true),
    ("gguf", "GGUF", true),
    ("gif", "GIF", true),
    ("git", "git", true),
    ("github", "GitHub", true),
    ("gitlab", "GitLab", true),
    ("gmail", "Gmail", true),
    ("google", "Google", true),
    ("gpu", "GPU", true),
    ("graphql", "GraphQL", true),
    ("gui", "GUI", true),
    ("hdd", "HDD", true),
    ("hdmi", "HDMI", true),
    ("html", "HTML", true),
    ("http", "HTTP", true),
    ("https", "HTTPS", true),
    ("ide", "IDE", true),
    ("ime", "IME", true),
    ("instagram", "Instagram", true),
    ("intel", "Intel", true),
    ("ipad", "iPad", true),
    ("iphone", "iPhone", true),
    ("iso", "ISO", true),
    ("java", "Java", false),
    ("javascript", "JavaScript", true),
    ("jira", "Jira", true),
    ("jpeg", "JPEG", true),
    ("jpg", "JPG", true),
    ("json", "JSON", true),
    ("jwt", "JWT", true),
    ("kotlin", "Kotlin", true),
    ("kubernetes", "Kubernetes", true),
    ("line", "LINE", false),
    ("linux", "Linux", true),
    ("llama", "Llama", true),
    ("llm", "LLM", true),
    ("macos", "macOS", true),
    ("markdown", "Markdown", true),
    ("mcp", "MCP", true),
    ("microsoft", "Microsoft", true),
    ("mp3", "MP3", true),
    ("mp4", "MP4", true),
    ("mysql", "MySQL", true),
    ("netflix", "Netflix", true),
    ("nextjs", "Next.js", true),
    ("nginx", "Nginx", true),
    ("nintendo", "Nintendo", true),
    ("nodejs", "Node.js", true),
    ("notion", "Notion", true),
    ("npm", "npm", true),
    ("nvidia", "NVIDIA", true),
    ("nvme", "NVMe", true),
    ("oauth", "OAuth", true),
    ("ollama", "Ollama", true),
    ("openai", "OpenAI", true),
    ("outlook", "Outlook", true),
    ("paypal", "PayPal", true),
    ("pdf", "PDF", true),
    ("php", "PHP", true),
    ("pip", "pip", true),
    ("playstation", "PlayStation", true),
    ("png", "PNG", true),
    ("pnpm", "pnpm", true),
    ("postgres", "Postgres", true),
    ("postgresql", "PostgreSQL", true),
    ("powerpoint", "PowerPoint", true),
    ("python", "Python", true),
    ("rag", "RAG", true),
    ("ram", "RAM", true),
    ("react", "React", true),
    ("reddit", "Reddit", true),
    ("redis", "Redis", true),
    ("regex", "regex", true),
    ("rocm", "ROCm", true),
    ("ruby", "Ruby", true),
    ("rust", "Rust", true),
    ("safari", "Safari", false),
    ("sdk", "SDK", true),
    ("shopify", "Shopify", true),
    ("slack", "Slack", true),
    ("spotify", "Spotify", true),
    ("sql", "SQL", true),
    ("sqlite", "SQLite", true),
    ("ssd", "SSD", true),
    ("ssh", "SSH", true),
    ("ssl", "SSL", true),
    ("stackoverflow", "StackOverflow", true),
    ("steam", "Steam", true),
    ("stripe", "Stripe", true),
    ("supabase", "Supabase", true),
    ("svelte", "Svelte", true),
    ("svg", "SVG", true),
    ("swift", "Swift", true),
    ("tailscale", "Tailscale", true),
    ("tar", "tar", true),
    ("tcp", "TCP", true),
    ("teams", "Teams", true),
    ("tiktok", "TikTok", true),
    ("tls", "TLS", true),
    ("toml", "TOML", true),
    ("trello", "Trello", true),
    ("tsf", "TSF", true),
    ("tui", "TUI", true),
    ("twitter", "Twitter", true),
    ("typescript", "TypeScript", true),
    ("udp", "UDP", true),
    ("uefi", "UEFI", true),
    ("url", "URL", true),
    ("usb", "USB", true),
    ("utf8", "UTF-8", true),
    ("vercel", "Vercel", true),
    ("vpn", "VPN", true),
    ("vram", "VRAM", true),
    ("vscode", "VSCode", true),
    ("vue", "Vue", false),
    ("vulkan", "Vulkan", true),
    ("wasm", "Wasm", true),
    ("webp", "WebP", true),
    ("websocket", "WebSocket", true),
    ("wifi", "Wi-Fi", true),
    ("wikipedia", "Wikipedia", true),
    ("windows", "Windows", true),
    ("word", "Word", false),
    ("wordpress", "WordPress", true),
    ("xbox", "Xbox", true),
    ("xml", "XML", true),
    ("yaml", "YAML", true),
    ("yarn", "yarn", true),
    ("youtube", "YouTube", true),
    ("zip", "ZIP", true),
    ("zoom", "Zoom", true),
];

/// Returns `true` if `raw` is an ASCII word/identifier eligible for English/ASCII
/// candidate generation (printable ASCII with at least one ASCII letter).
#[inline]
pub fn is_english_candidate_eligible(raw: &str) -> bool {
    !raw.is_empty()
        && raw.bytes().all(|b| b.is_ascii_graphic())
        && raw.bytes().any(|b| b.is_ascii_alphabetic())
}

/// Result of looking up an ASCII token in the embedded English & tech/brand dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnglishLookup {
    /// True if the word exists in either the curated tech/brand list or the SCOWL list.
    pub in_dictionary: bool,
    /// Optional canonical display casing (e.g. `"Google"`, `"GitHub"`, `"Wi-Fi"`).
    pub canonical: Option<&'static str>,
    /// True if unambiguous tech/brand/acronym term that should prioritize English even
    /// when romaji DP cost happens to be `0.0`.
    pub force_priority: bool,
}

/// Looks up `raw` case-insensitively in the embedded tech/brand table and SCOWL dictionary.
pub fn lookup_english_word(raw: &str) -> EnglishLookup {
    if !is_english_candidate_eligible(raw) {
        return EnglishLookup {
            in_dictionary: false,
            canonical: None,
            force_priority: false,
        };
    }

    let lower = raw.to_ascii_lowercase();
    let tech = TECH_BRAND_WORDS
        .binary_search_by_key(&lower.as_str(), |(k, _, _)| *k)
        .ok()
        .map(|idx| TECH_BRAND_WORDS[idx]);

    let in_scowl = scowl_words().binary_search(&lower.as_str()).is_ok();

    match tech {
        Some((_, canonical, force_priority)) => EnglishLookup {
            in_dictionary: true,
            canonical: Some(canonical),
            force_priority,
        },
        None => EnglishLookup {
            in_dictionary: in_scowl,
            canonical: None,
            force_priority: false,
        },
    }
}

/// Placement policy for ASCII/English candidates inside the `Converting` candidate list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnglishPlacement {
    /// Place exact raw ASCII first (plus optional canonical form), ahead of Japanese
    /// engine candidates (still after any user-learned entry).
    PromoteTop,
    /// Keep the top Japanese candidate first (so `Enter` commits Japanese), and insert
    /// the English candidate immediately at rank #2 for one-tap `Space` -> `Tab`/`↓`.
    SecondAfterTopJapanese,
    /// Append the raw ASCII candidate at the end so unknown product names or romaji
    /// strings are always selectable without affecting Japanese conversion or typo repair.
    AppendEnd,
}

/// Decides where English/ASCII candidates should be placed relative to Japanese candidates.
pub fn classify_english_placement(
    raw: &str,
    romaji_cost: f32,
    lookup: EnglishLookup,
) -> EnglishPlacement {
    // Explicit uppercase input of length >= 2 (e.g. "Google", "MyApp", "TSF", "API")
    // strongly signals an intentional English/ASCII token.
    let explicit_uppercase = raw.len() >= 2 && raw.bytes().any(|b| b.is_ascii_uppercase());
    if explicit_uppercase {
        return EnglishPlacement::PromoteTop;
    }

    if lookup.in_dictionary {
        if romaji_cost > 0.0 || lookup.force_priority {
            EnglishPlacement::PromoteTop
        } else {
            // Valid zero-cost Japanese romaji that is also an English word (e.g. "make",
            // "take", "sake", "sushi", "code", "note") -> keep Japanese first on Enter,
            // offer English right at #2 in Converting.
            EnglishPlacement::SecondAfterTopJapanese
        }
    } else {
        EnglishPlacement::AppendEnd
    }
}

/// Builds the ordered list of English/ASCII candidate strings for `raw` (deduplicated).
///
/// Always puts the exact typed `raw` string first, followed by `lookup.canonical`
/// when it differs from `raw` (e.g. typing `google` produces `["google", "Google"]`;
/// typing `Google` produces `["Google"]`).
pub fn build_english_candidates(raw: &str, lookup: EnglishLookup) -> Vec<String> {
    if !is_english_candidate_eligible(raw) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(2);
    out.push(raw.to_string());
    if let Some(canonical) = lookup.canonical {
        if canonical != raw {
            out.push(canonical.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tech_brand_table_is_strictly_sorted_and_unique() {
        for pair in TECH_BRAND_WORDS.windows(2) {
            assert!(
                pair[0].0 < pair[1].0,
                "TECH_BRAND_WORDS must be strictly sorted: {:?} >= {:?}",
                pair[0].0,
                pair[1].0
            );
        }
        assert!(scowl_words().len() >= 50_000);
        for pair in scowl_words().windows(2) {
            assert!(pair[0] < pair[1], "SCOWL list must be strictly sorted");
        }
    }

    #[test]
    fn lookup_recognizes_common_english_and_tech_words_without_matching_japanese() {
        for word in ["google", "python", "github", "wifi", "docker", "chatgpt", "search", "server"] {
            let res = lookup_english_word(word);
            assert!(res.in_dictionary, "{word} should be in English dictionary");
        }
        assert_eq!(lookup_english_word("google").canonical, Some("Google"));
        assert_eq!(lookup_english_word("github").canonical, Some("GitHub"));
        assert_eq!(lookup_english_word("wifi").canonical, Some("Wi-Fi"));

        for jp in ["nihongo", "nihongp", "tenki", "ashita", "tsuzuri", "tsuduri", "henkan"] {
            let res = lookup_english_word(jp);
            assert!(!res.in_dictionary, "{jp} must NOT match English dictionary");
        }
    }

    #[test]
    fn placement_promotes_english_words_and_preserves_japanese_words_and_typos() {
        // google (cost > 0, in dict) -> PromoteTop
        assert_eq!(
            classify_english_placement("google", 1.0, lookup_english_word("google")),
            EnglishPlacement::PromoteTop
        );
        // wifi (cost == 0, force_priority) -> PromoteTop
        assert_eq!(
            classify_english_placement("wifi", 0.0, lookup_english_word("wifi")),
            EnglishPlacement::PromoteTop
        );
        // make / sushi (cost == 0, in SCOWL, NOT force_priority) -> SecondAfterTopJapanese
        assert_eq!(
            classify_english_placement("make", 0.0, lookup_english_word("make")),
            EnglishPlacement::SecondAfterTopJapanese
        );
        assert_eq!(
            classify_english_placement("sushi", 0.0, lookup_english_word("sushi")),
            EnglishPlacement::SecondAfterTopJapanese
        );
        // Explicit uppercase "MyBrand" -> PromoteTop
        assert_eq!(
            classify_english_placement("MyBrand", 1.0, lookup_english_word("MyBrand")),
            EnglishPlacement::PromoteTop
        );
        // Unknown product name or Japanese typo -> AppendEnd (never overrides Japanese typo repair)
        assert_eq!(
            classify_english_placement("nihongp", 1.0, lookup_english_word("nihongp")),
            EnglishPlacement::AppendEnd
        );
        assert_eq!(
            classify_english_placement("fogrex", 1.0, lookup_english_word("fogrex")),
            EnglishPlacement::AppendEnd
        );
    }
}
