//! Shared theme tokens backed by NSH's native `cssVars` theme (`nsh_base::theme`).

use nsh_base::{Theme, theme};
use nsh_core::prelude::{AdaptiveColor, rgb};

/// Reactive color accessor backed by [`nsh_base::theme`].
pub(crate) type ThemeColor = fn() -> AdaptiveColor;

pub(crate) const PRESSABLE: &str =
    "hover:bg-accent active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring";

pub(crate) const SIDEBAR_PRESSABLE: &str =
    "active:opacity-80 focus-visible:outline-2 focus-visible:outline-sidebar-ring";

fn color(name: &str, fallback: impl FnOnce(&Theme) -> AdaptiveColor) -> AdaptiveColor {
    let t = theme();
    t.color(name).unwrap_or_else(|| fallback(&t))
}

pub(crate) fn transparent() -> AdaptiveColor {
    AdaptiveColor::TRANSPARENT
}

// Standard shadcn/NSH theme roles.

pub(crate) fn workspace_surface() -> AdaptiveColor {
    theme().background
}

pub(crate) fn card_surface() -> AdaptiveColor {
    theme().card
}

pub(super) fn popover_surface() -> AdaptiveColor {
    theme().popover
}

pub(super) fn popover_foreground() -> AdaptiveColor {
    theme().popover_foreground
}

pub(crate) fn border() -> AdaptiveColor {
    theme().border
}

pub(super) fn switch_off() -> AdaptiveColor {
    AdaptiveColor::new(rgb(0x80858c), rgb(0x808791))
}

pub(crate) fn primary() -> AdaptiveColor {
    theme().primary
}

pub(crate) fn primary_foreground() -> AdaptiveColor {
    theme().primary_foreground
}

pub(crate) fn secondary_surface() -> AdaptiveColor {
    theme().secondary
}

pub(crate) fn muted_surface() -> AdaptiveColor {
    theme().muted
}

pub(crate) fn muted_foreground() -> AdaptiveColor {
    theme().muted_foreground
}

pub(crate) fn destructive() -> AdaptiveColor {
    theme().destructive
}

pub(crate) fn sidebar_surface() -> AdaptiveColor {
    theme().sidebar
}

pub(crate) fn sidebar_foreground() -> AdaptiveColor {
    theme().sidebar_foreground
}

pub(crate) fn sidebar_hover() -> AdaptiveColor {
    theme().sidebar_accent
}

pub(crate) fn sidebar_border() -> AdaptiveColor {
    theme().sidebar_border
}

pub(super) fn sidebar_primary() -> AdaptiveColor {
    theme().sidebar_primary
}

// App-specific semantic roles defined in theme.json with standard-theme fallbacks.

pub(crate) fn sidebar_selected() -> AdaptiveColor {
    color("sidebar-selected", |t| t.sidebar_accent)
}

pub(crate) fn sidebar_muted_foreground() -> AdaptiveColor {
    color("sidebar-muted-foreground", |t| {
        t.sidebar_foreground.opacity(0.72)
    })
}

pub(crate) fn divider() -> AdaptiveColor {
    color("divider", |t| t.border)
}

pub(crate) fn row_enabled_surface() -> AdaptiveColor {
    color("row-enabled", |t| t.accent.opacity(0.45))
}

pub(crate) fn preset_disabled_surface() -> AdaptiveColor {
    color("preset-disabled", |t| t.muted)
}

pub(super) fn chip_active_surface() -> AdaptiveColor {
    color("chip-active", |t| t.primary)
}

pub(super) fn chip_active_foreground() -> AdaptiveColor {
    color("chip-active-foreground", |t| t.primary_foreground)
}

pub(crate) fn info_surface() -> AdaptiveColor {
    color("info", |t| t.secondary)
}

pub(crate) fn info_foreground() -> AdaptiveColor {
    color("info-foreground", |t| t.primary)
}

pub(crate) fn success_surface() -> AdaptiveColor {
    color("success", |t| t.secondary)
}

pub(crate) fn success_foreground() -> AdaptiveColor {
    color("success-foreground", |t| t.primary)
}

pub(crate) fn warning_surface() -> AdaptiveColor {
    color("warning", |_| {
        AdaptiveColor::new(rgb(0xfefce8), rgb(0x2a2510))
    })
}

pub(crate) fn warning_badge_surface() -> AdaptiveColor {
    color("warning-badge", |_| {
        AdaptiveColor::new(rgb(0xfef08a), rgb(0x3d3512))
    })
}

pub(crate) fn warning_border() -> AdaptiveColor {
    color("warning-border", |_| {
        AdaptiveColor::new(rgb(0xca8a04), rgb(0xa16207))
    })
}

pub(crate) fn warning_foreground() -> AdaptiveColor {
    color("warning-foreground", |_| {
        AdaptiveColor::new(rgb(0x713f12), rgb(0xfde047))
    })
}

pub(crate) fn error_surface() -> AdaptiveColor {
    color("error", |_| {
        AdaptiveColor::new(rgb(0xfef2f2), rgb(0x3b1518))
    })
}

pub(crate) fn danger_border() -> AdaptiveColor {
    color("danger-border", |t| t.destructive)
}

pub(crate) fn danger_foreground() -> AdaptiveColor {
    color("danger-foreground", |_| {
        AdaptiveColor::new(rgb(0x991b1b), rgb(0xfca5a5))
    })
}

pub(crate) fn stdio_surface() -> AdaptiveColor {
    color("stdio", |t| t.secondary)
}

pub(crate) fn stdio_foreground() -> AdaptiveColor {
    color("stdio-foreground", |t| t.primary)
}

pub(crate) fn http_surface() -> AdaptiveColor {
    color("http", |t| t.secondary)
}

pub(crate) fn http_foreground() -> AdaptiveColor {
    color("http-foreground", |t| t.primary)
}

pub(crate) fn preset_badge_surface() -> AdaptiveColor {
    color("preset-badge", |t| t.secondary)
}

pub(crate) fn preset_badge_foreground() -> AdaptiveColor {
    color("preset-badge-foreground", |t| t.primary)
}

pub(crate) fn terminal_surface() -> AdaptiveColor {
    color("terminal", |t| t.sidebar)
}

pub(crate) fn terminal_foreground() -> AdaptiveColor {
    color("terminal-foreground", |t| t.sidebar_foreground)
}

pub(super) fn terminal_prompt() -> AdaptiveColor {
    color("terminal-prompt", |t| t.sidebar_primary)
}

pub(super) fn mcp_server_enabled() -> AdaptiveColor {
    color("mcp-enabled", |t| t.primary)
}

pub(super) fn vendor_icon_surface() -> AdaptiveColor {
    color("vendor-icon-surface", |t| {
        AdaptiveColor::new(t.card.light, t.foreground.dark)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nsh_json_uses_nsh_base_default_theme() {
        let nsh_json: serde_json::Value =
            serde_json::from_str(include_str!("../../nsh.json")).expect("valid nsh.json");
        assert!(nsh_json.get("theme").is_none());
    }

    #[test]
    fn default_theme_has_standard_tokens() {
        let default = Theme::default();
        assert_ne!(default.background, default.foreground);
        assert_ne!(default.primary, default.primary_foreground);
        assert_ne!(default.sidebar, default.sidebar_foreground);
    }
}
