//! Persistent user learning dictionary (SPEC.md §3.5).
//!
//! Records committed `(normalized_romaji -> japanese_text)` pairs and prioritizes
//! previously committed outputs when the same romaji sequence is entered again
//! (same concept as `togatoga/karukan`'s learning cache).
//!
//! Storage defaults to the user's OS data directory and can be disabled via config.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::romaji::normalize_romaji_input;

const MAX_ENTRIES_PER_KEY: usize = 8;
const MAX_TOTAL_KEYS: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearnedEntry {
    pub text: String,
    pub count: u64,
    pub last_used_seq: u64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct LearningStoreData {
    #[serde(default)]
    next_seq: u64,
    #[serde(default)]
    entries: HashMap<String, Vec<LearnedEntry>>,
}

/// User learning dictionary mapping normalized romaji strings to prioritized Japanese texts.
#[derive(Debug, Clone)]
pub struct LearningDictionary {
    enabled: bool,
    path: Option<PathBuf>,
    data: LearningStoreData,
}

impl Default for LearningDictionary {
    fn default() -> Self {
        Self::in_memory()
    }
}

/// Returns the default user-directory path for `learning.json`.
///
/// - Windows: `%APPDATA%\tsuzuri\learning.json` (fallback `%LOCALAPPDATA%` / `%USERPROFILE%\.tsuzuri`)
/// - Unix/Linux: `$XDG_DATA_HOME/tsuzuri/learning.json` (fallback `$HOME/.local/share/tsuzuri/learning.json`)
pub fn default_learning_dict_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return Some(PathBuf::from(appdata).join("tsuzuri").join("learning.json"));
            }
        }
        if let Ok(local) = env::var("LOCALAPPDATA") {
            if !local.trim().is_empty() {
                return Some(PathBuf::from(local).join("tsuzuri").join("learning.json"));
            }
        }
        if let Ok(profile) = env::var("USERPROFILE") {
            if !profile.trim().is_empty() {
                return Some(PathBuf::from(profile).join(".tsuzuri").join("learning.json"));
            }
        }
        None
    }

    #[cfg(not(windows))]
    {
        if let Ok(xdg) = env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return Some(PathBuf::from(xdg).join("tsuzuri").join("learning.json"));
            }
        }
        if let Ok(home) = env::var("HOME") {
            if !home.trim().is_empty() {
                return Some(
                    PathBuf::from(home)
                        .join(".local")
                        .join("share")
                        .join("tsuzuri")
                        .join("learning.json"),
                );
            }
        }
        None
    }
}

impl LearningDictionary {
    /// Creates an enabled in-memory dictionary (does not touch disk; ideal for unit tests).
    pub fn in_memory() -> Self {
        Self {
            enabled: true,
            path: None,
            data: LearningStoreData::default(),
        }
    }

    /// Creates a disabled dictionary that never records or returns learned entries.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            path: None,
            data: LearningStoreData::default(),
        }
    }

    /// Loads an existing learning dictionary from `path`, or initializes an empty one bound to `path`.
    pub fn open_or_create(path: PathBuf) -> Self {
        let data = match fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str::<LearningStoreData>(&raw).unwrap_or_else(|err| {
                warn!(path = %path.display(), error = %err, "failed to parse learning dictionary; starting fresh");
                LearningStoreData::default()
            }),
            Err(_) => LearningStoreData::default(),
        };

        Self {
            enabled: true,
            path: Some(path),
            data,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Looks up previously committed Japanese strings for `raw_romaji`, ordered by recency & frequency.
    pub fn lookup(&self, raw_romaji: &str) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let key = normalize_romaji_input(raw_romaji);
        if key.is_empty() {
            return Vec::new();
        }
        match self.data.entries.get(&key) {
            Some(list) => list.iter().map(|e| e.text.clone()).collect(),
            None => Vec::new(),
        }
    }

    /// Records a committed `(raw_romaji -> committed_text)` pair and persists if file-backed.
    pub fn record(&mut self, raw_romaji: &str, committed_text: &str) {
        if !self.enabled {
            return;
        }
        let key = normalize_romaji_input(raw_romaji);
        let text = committed_text.trim();
        if key.is_empty() || text.is_empty() {
            return;
        }

        self.data.next_seq = self.data.next_seq.saturating_add(1);
        let seq = self.data.next_seq;

        // Evict oldest key if over capacity.
        if !self.data.entries.contains_key(&key) && self.data.entries.len() >= MAX_TOTAL_KEYS {
            if let Some(oldest_key) = self
                .data
                .entries
                .iter()
                .min_by_key(|(_, list)| list.first().map(|e| e.last_used_seq).unwrap_or(0))
                .map(|(k, _)| k.clone())
            {
                self.data.entries.remove(&oldest_key);
            }
        }

        let bucket = self.data.entries.entry(key).or_default();
        if let Some(existing) = bucket.iter_mut().find(|e| e.text == text) {
            existing.count = existing.count.saturating_add(1);
            existing.last_used_seq = seq;
        } else {
            bucket.push(LearnedEntry {
                text: text.to_string(),
                count: 1,
                last_used_seq: seq,
            });
        }

        // Most recently committed rises to top (tie-break by count).
        bucket.sort_by(|a, b| {
            b.last_used_seq
                .cmp(&a.last_used_seq)
                .then_with(|| b.count.cmp(&a.count))
        });
        bucket.truncate(MAX_ENTRIES_PER_KEY);

        if let Err(err) = self.save() {
            warn!(error = %err, "failed to persist learning dictionary");
        }
    }

    /// Persists the dictionary atomically if a file path is configured.
    pub fn save(&self) -> Result<(), std::io::Error> {
        if !self.enabled {
            return Ok(());
        }
        let Some(ref path) = self.path else {
            return Ok(());
        };

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let tmp = path.with_extension("json.tmp");
        let serialized = serde_json::to_string_pretty(&self.data)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(&tmp, serialized)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_prioritizes_most_recent_commitment() {
        let mut dict = LearningDictionary::in_memory();
        dict.record("tsuzuri", "つづり");
        assert_eq!(dict.lookup("TSUZURI"), vec!["つづり"]);

        dict.record("tsuzuri", "綴り");
        assert_eq!(dict.lookup("tsuzuri"), vec!["綴り", "つづり"]);
    }

    #[test]
    fn disabled_dictionary_does_not_store_or_return_entries() {
        let mut dict = LearningDictionary::disabled();
        assert!(!dict.is_enabled());
        dict.record("nihongo", "日本語");
        assert!(dict.lookup("nihongo").is_empty());
    }

    #[test]
    fn persists_to_disk_and_reloads() {
        let unique = format!(
            "tsuzuri_learning_test_{}_{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = env::temp_dir().join(unique);

        {
            let mut dict = LearningDictionary::open_or_create(path.clone());
            dict.record("kanjihenkan", "漢字変換");
            dict.record("kanjihenkan", "感じ変換");
        }

        let reloaded = LearningDictionary::open_or_create(path.clone());
        assert_eq!(reloaded.lookup("kanjihenkan"), vec!["感じ変換", "漢字変換"]);

        let _ = fs::remove_file(path);
    }
}
