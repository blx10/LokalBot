use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::Transcript;

pub const IGNORED_SPEAKERS_FILE: &str = "ignored-speakers.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IgnoredSpeakers {
    pub schema_version: u32,
    #[serde(default)]
    pub speakers: BTreeSet<String>,
}

impl IgnoredSpeakers {
    pub fn contains(&self, speaker: &str) -> bool {
        let key = Transcript::canonical_speaker_key(speaker);
        !key.is_empty() && self.speakers.contains(&key)
    }

    pub fn is_empty(&self) -> bool {
        self.speakers.is_empty()
    }

    pub fn insert(&mut self, speaker: &str) -> bool {
        let key = Transcript::canonical_speaker_key(speaker);
        if key.is_empty() {
            return false;
        }
        self.speakers.insert(key)
    }

    pub fn remove(&mut self, speaker: &str) -> bool {
        let key = Transcript::canonical_speaker_key(speaker);
        if key.is_empty() {
            return false;
        }
        self.speakers.remove(&key)
    }
}

pub fn load(folder: &Path) -> IgnoredSpeakers {
    let path = folder.join(IGNORED_SPEAKERS_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return IgnoredSpeakers {
            schema_version: 1,
            speakers: BTreeSet::new(),
        };
    };
    serde_json::from_str::<IgnoredSpeakers>(&raw).unwrap_or_else(|_| IgnoredSpeakers {
        schema_version: 1,
        speakers: BTreeSet::new(),
    })
}

pub fn save(folder: &Path, state: &IgnoredSpeakers) -> Result<()> {
    let path = folder.join(IGNORED_SPEAKERS_FILE);
    if state.is_empty() {
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    } else {
        let mut persisted = state.clone();
        persisted.schema_version = 1;
        crate::library::write_json(&path, &persisted)
    }
}

pub fn set_ignored(folder: &Path, speaker: &str, ignored: bool) -> Result<IgnoredSpeakers> {
    let mut state = load(folder);
    state.schema_version = 1;
    if ignored {
        state.insert(speaker);
    } else {
        state.remove(speaker);
    }
    save(folder, &state)?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_ignore_and_restore_speaker() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).is_empty());

        let updated = set_ignored(dir.path(), "  Them 2  ", true).unwrap();
        assert!(updated.contains("them 2"));
        assert!(updated.contains("THEM 2"));
        assert!(dir.path().join(IGNORED_SPEAKERS_FILE).is_file());

        let reloaded = load(dir.path());
        assert_eq!(reloaded.schema_version, 1);
        assert!(reloaded.contains("them 2"));
        assert!(!reloaded.contains("them 1"));

        let restored = set_ignored(dir.path(), "them 2", false).unwrap();
        assert!(restored.is_empty());
        assert!(!dir.path().join(IGNORED_SPEAKERS_FILE).exists());
        assert!(load(dir.path()).is_empty());
    }

    #[test]
    fn blank_speaker_key_is_not_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let state = set_ignored(dir.path(), "   ", true).unwrap();
        assert!(state.is_empty());
        assert!(!dir.path().join(IGNORED_SPEAKERS_FILE).exists());
    }
}
