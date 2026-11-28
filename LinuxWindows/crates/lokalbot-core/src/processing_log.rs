use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const PROCESSING_LOG_FILE: &str = "processing-log.json";
const MAX_ENTRIES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProcessingPreset {
    Lightweight,
    Balanced,
    AsymmetricMultiStt,
}

impl ProcessingPreset {
    pub const ALL: [ProcessingPreset; 3] = [
        ProcessingPreset::Lightweight,
        ProcessingPreset::Balanced,
        ProcessingPreset::AsymmetricMultiStt,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProcessingPreset::Lightweight => "Lightweight",
            ProcessingPreset::Balanced => "Balanced",
            ProcessingPreset::AsymmetricMultiStt => "Asymmetric Multi-STT",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepKind {
    Vad,
    Diarization,
    Transcription,
    PostCorrection,
    Summarization,
}

impl StepKind {
    pub fn label(self) -> &'static str {
        match self {
            StepKind::Vad => "VAD",
            StepKind::Diarization => "Diarization",
            StepKind::Transcription => "Transcription",
            StepKind::PostCorrection => "Post-correction",
            StepKind::Summarization => "Summary",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Completed,
    Fallback,
    Failed,
    Skipped,
}

impl StepStatus {
    pub fn label(self) -> &'static str {
        match self {
            StepStatus::Completed => "Completed",
            StepStatus::Fallback => "Fallback",
            StepStatus::Failed => "Failed",
            StepStatus::Skipped => "Skipped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessingStepEntry {
    pub step: StepKind,
    pub status: StepStatus,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<ProcessingPreset>,
    pub started_at: String,
    pub finished_at: String,
    pub elapsed_seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessingLog {
    pub schema_version: u32,
    pub entries: Vec<ProcessingStepEntry>,
}

pub fn load(folder: &Path) -> ProcessingLog {
    let path = folder.join(PROCESSING_LOG_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return ProcessingLog {
            schema_version: 1,
            entries: Vec::new(),
        };
    };
    serde_json::from_str::<ProcessingLog>(&raw).unwrap_or_else(|_| ProcessingLog {
        schema_version: 1,
        entries: Vec::new(),
    })
}

pub fn append(folder: &Path, entry: ProcessingStepEntry) -> Result<()> {
    let mut log = load(folder);
    log.schema_version = 1;
    log.entries.push(entry);
    if log.entries.len() > MAX_ENTRIES {
        let excess = log.entries.len() - MAX_ENTRIES;
        log.entries.drain(..excess);
    }
    crate::library::write_json(&folder.join(PROCESSING_LOG_FILE), &log)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(idx: usize) -> ProcessingStepEntry {
        ProcessingStepEntry {
            step: StepKind::Transcription,
            status: StepStatus::Completed,
            model: format!("model-{idx}"),
            preset: Some(ProcessingPreset::Balanced),
            started_at: "2026-11-28T10:00:00Z".into(),
            finished_at: "2026-11-28T10:00:10Z".into(),
            elapsed_seconds: 10.0,
            detail: Some(format!("step {idx}")),
            error: None,
        }
    }

    #[test]
    fn roundtrip_load_append_and_truncate() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).entries.is_empty());

        for i in 0..205 {
            append(dir.path(), sample_entry(i)).unwrap();
        }
        let loaded = load(dir.path());
        assert_eq!(loaded.schema_version, 1);
        assert_eq!(loaded.entries.len(), MAX_ENTRIES);
        assert_eq!(loaded.entries.first().unwrap().model, "model-5");
        assert_eq!(loaded.entries.last().unwrap().model, "model-204");
    }
}
