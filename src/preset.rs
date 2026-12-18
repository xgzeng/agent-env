//! Shared presets grouping skills and MCP servers.

use std::collections::BTreeSet;

/// A named unified preset holding both central skill names and MCP server references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    /// Required unique trimmed display name (matches its `[presets.<name>]` table key).
    pub name: String,
    /// Optional summary for display in the Library.
    pub description: Option<String>,
    /// Central skill names (from Skills Manager) included in this preset.
    pub skills: BTreeSet<String>,
    /// MCP server names (matching `mcps/<name>.toml`) included in this preset.
    pub mcps: BTreeSet<String>,
}

/// Tests whether a preset table key is non-empty, already trimmed, and free of control characters.
#[must_use]
pub fn valid_preset_name(name: &str) -> bool {
    !name.is_empty() && name.trim() == name && !name.chars().any(char::is_control)
}
