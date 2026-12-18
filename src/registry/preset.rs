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
