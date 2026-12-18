//! Reusable library surface for `agent-env`.

pub mod agent;
pub mod blocker;
pub mod fs_ops;
pub mod mcp;
pub mod preset;
pub mod project;
pub mod registry;
pub mod skill;

/// A resource that can be selected for a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceKind {
    Preset,
    Skill,
    McpServer,
}

impl ResourceKind {
    #[must_use]
    pub const fn is_preset(self) -> bool {
        matches!(self, Self::Preset)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Preset => "Preset",
            Self::Skill => "Skill",
            Self::McpServer => "MCP server",
        }
    }
}

fn to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
