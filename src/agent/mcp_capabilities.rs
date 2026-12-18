//! Capabilities verified against native clients for the current operating system.

use crate::agent::AgentAdapter;

/// Platform-verified MCP capabilities reported by an [`AgentAdapter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub removal: bool,
    pub recovery: bool,
}

impl Capabilities {
    /// Default empty capabilities for agents without MCP support.
    pub const UNSUPPORTED: Self = Self {
        removal: false,
        recovery: false,
    };

    pub(crate) fn require_recovery(self, adapter: &dyn AgentAdapter) -> anyhow::Result<()> {
        if self.recovery {
            Ok(())
        } else {
            anyhow::bail!(
                "MCP apply stopped: MCP recovery for {} is unverified on this platform",
                adapter.display_name(),
            )
        }
    }
}
