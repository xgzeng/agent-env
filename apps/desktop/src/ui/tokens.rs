//! Shared color and style tokens for the desktop workspace.

use nsh_core::prelude::AdaptiveColor;

pub(crate) const PRESSABLE: &str =
    "hover:bg-accent active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring";

pub(crate) const SIDEBAR_PRESSABLE: &str =
    "active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring";

pub(crate) const WORKSPACE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf4f5f9, 0x101522);
pub(crate) const LIBRARY_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0x181f2e);
pub(crate) const WORKSPACE_BORDER: AdaptiveColor = AdaptiveColor::rgb(0xdde2ed, 0x303b51);
pub(crate) const PRESET_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf0f3fa, 0x242e42);
pub(crate) const PENDING_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xedf0ff, 0x293251);

pub(crate) const SIDEBAR_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x1e2941, 0x121927);
pub(crate) const SIDEBAR_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xf1f4ff, 0xe4e9f6);
pub(crate) const SIDEBAR_SECONDARY: AdaptiveColor = AdaptiveColor::rgb(0xb6c2da, 0xa6b2c9);
pub(crate) const SIDEBAR_HOVER: AdaptiveColor = AdaptiveColor::rgb(0x2a3855, 0x202c44);
pub(crate) const SELECTED_PROJECT: AdaptiveColor = AdaptiveColor::rgb(0x394b76, 0x2d3d66);
pub(crate) const SIDEBAR_INDICATOR: AdaptiveColor = AdaptiveColor::rgb(0xa7baff, 0xa7baff);

pub(crate) const SAVE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x394ab5, 0xabbaff);
pub(crate) const SAVE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0x151d43);
pub(crate) const PENDING_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x364797, 0xb7c7ff);

pub(crate) const STDIO_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xe9ecfb, 0x252f52);
pub(crate) const STDIO_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x394ab5, 0xabbaff);
pub(crate) const HTTP_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xe3f3f6, 0x18343d);
pub(crate) const HTTP_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x0e6f80, 0x76d6e6);
pub(crate) const PRESET_BADGE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf0e8ff, 0x31234a);
pub(crate) const PRESET_BADGE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x5e3c8b, 0xd8bbff);
pub(crate) const TERMINAL_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x0f1626, 0x0b101c);
pub(crate) const TERMINAL_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xe4e9f6, 0xe4e9f6);
pub(crate) const TERMINAL_PROMPT: AdaptiveColor = AdaptiveColor::rgb(0x7f93ff, 0x8ea2ff);
pub(crate) const ROW_ENABLED_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfafbff, 0x1d2538);
pub(crate) const CARD_DIVIDER: AdaptiveColor = AdaptiveColor::rgb(0xeef0f6, 0x263147);
pub(crate) const CHIP_ACTIVE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x1e2941, 0xabbaff);
pub(crate) const CHIP_ACTIVE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0x151d43);
pub(crate) const MUTED_TILE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xeef0f6, 0x242e42);
pub(crate) const MUTED_TILE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x7a8497, 0x8a95ab);
pub(crate) const WARNING_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfffbeb, 0x2b2316);
pub(crate) const WARNING_BORDER: AdaptiveColor = AdaptiveColor::rgb(0xfde68a, 0x59421d);
pub(crate) const WARNING_BADGE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfef3c7, 0x3d2e14);
pub(crate) const WARNING_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x8a4b0f, 0xf8c66d);
pub(crate) const PRESET_DISABLED_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf4f5f9, 0x1f2738);
pub(crate) const SUCCESS_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xe3f6ee, 0x16382f);
pub(crate) const SUCCESS_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x11614e, 0x8ee7cb);
pub(crate) const ERROR_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfdecea, 0x3b1c1c);
pub(crate) const ERROR_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xb42318, 0xfca5a5);

pub(super) const MCP_SERVER_ENABLED: AdaptiveColor = AdaptiveColor::rgb(0x235491, 0xadcaff);
pub(super) const VENDOR_ICON_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0xf4f6ff);
