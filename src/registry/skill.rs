use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Central skill entry from `skills-manager-cli --json skills list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub path: PathBuf,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub source_type: Option<String>,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub deployed_to: Vec<String>,
}

/// Preset definition read on-demand from Skills Manager for import into `presets.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPreset {
    pub name: String,
    pub description: Option<String>,
    pub skills: BTreeSet<String>,
}

fn default_true() -> bool {
    true
}
