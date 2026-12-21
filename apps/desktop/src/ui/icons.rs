//! Lucide icons (via `nsh-icon`), transport/skill tiles, and vendor agent marks.

use std::sync::LazyLock;

use agent_env::mcp::McpTransportType;
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_base::{button, checkbox, theme};
use nsh_core::prelude::*;
use nsh_icon::{Icon, icon};
use nsh_icon_lucide::Lucide;

use super::primitives::styled_tooltip;
use super::tokens::*;

macro_rules! vendor_logo {
    ($name:literal) => {{
        static URI: LazyLock<String> = LazyLock::new(|| {
            let png = include_bytes!(concat!("../../assets/agents/", $name));
            format!("data:image/png;base64,{}", STANDARD.encode(png))
        });
        URI.as_str()
    }};
}

fn vendor_logo_uri(key: &str) -> Option<&'static str> {
    match key {
        "amp" => Some(vendor_logo!("amp-color.png")),
        "antigravity" => Some(vendor_logo!("antigravity-color.png")),
        "claude_code" => Some(vendor_logo!("claudecode-color.png")),
        "cline" => Some(vendor_logo!("cline.png")),
        "codex" => Some(vendor_logo!("codex-color.png")),
        "cursor" => Some(vendor_logo!("cursor.png")),
        "gemini" | "gemini_cli" => Some(vendor_logo!("gemini-color.png")),
        "copilot" | "github_copilot" => Some(vendor_logo!("githubcopilot.png")),
        "goose" => Some(vendor_logo!("goose.png")),
        "opencode" | "open_code" => Some(vendor_logo!("opencode.png")),
        "qwen" | "qwen_code" => Some(vendor_logo!("qwen-color.png")),
        "roo" | "roo_code" => Some(vendor_logo!("roocode.png")),
        "trae" => Some(vendor_logo!("trae-color.png")),
        "windsurf" => Some(vendor_logo!("windsurf.png")),
        _ => None,
    }
}

/// Renders a decorative Lucide vector icon at `size_px` inheriting the surrounding text color.
pub(super) fn lucide(glyph: Icon, size_px: f32) -> impl IntoElement {
    icon(glyph).size(px(size_px))
}

fn agent_mark_tile(
    key: &str,
    display_name: &str,
    box_px: f32,
    img_px: f32,
    initial_px: f32,
    small_radius: bool,
    enabled: bool,
) -> impl IntoElement + use<> {
    let mut tile = view()
        .w(px(box_px))
        .h(px(box_px))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(divider)
        .when(!enabled, |tile| tile.grayscale(1.0).opacity(0.6));
    tile = if small_radius {
        tile.rounded_sm()
    } else {
        tile.rounded_md()
    };
    if let Some(logo) = vendor_logo_uri(key) {
        tile.bg(vendor_icon_surface)
            .child(image(logo).w(px(img_px)).h(px(img_px)))
    } else {
        let initial: String = display_name
            .trim_start()
            .chars()
            .take(1)
            .flat_map(char::to_uppercase)
            .collect();
        tile.bg(secondary_surface).child(
            text(initial)
                .text_size(px(initial_px))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(info_foreground),
        )
    }
}

pub(crate) fn agent_toggle<F: Fn(&bool) + 'static>(
    key: &str,
    display_name: &str,
    enabled: bool,
    on_change: F,
) -> impl IntoElement + use<F> {
    checkbox()
        .test_id(&format!("target-agent-{key}"))
        .accessibility_label(display_name.to_owned())
        .checked(enabled)
        .on_change(on_change)
        .app_class(PRESSABLE)
        .w_9()
        .h_9()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .tooltip(styled_tooltip(display_name))
        .child(agent_mark_tile(
            key,
            display_name,
            30.0,
            20.0,
            14.0,
            false,
            enabled,
        ))
}

pub(crate) fn agent_badge(key: &str, display_name: &str) -> impl IntoElement + use<> {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .pl_1()
        .pr_2()
        .py(px(3.0))
        .rounded_md()
        .border_1()
        .border_color(divider)
        .bg(workspace_surface)
        .child(agent_mark_tile(
            key,
            display_name,
            20.0,
            14.0,
            10.0,
            true,
            true,
        ))
        .child(
            text(display_name.to_owned())
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM),
        )
}

pub(crate) fn project_mark() -> impl IntoElement {
    view()
        .w_10()
        .h_10()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(primary)
        .text_color(primary_foreground)
        .child(lucide(Lucide::Folder, 20.0))
}

pub(crate) fn library_disclosure(expanded: bool) -> impl IntoElement {
    let glyph = if expanded {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
    };
    lucide(glyph, 16.0)
}

pub(crate) fn inspect_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::ScanSearch, size_px)
}

pub(crate) fn transport_svg(transport: McpTransportType, size_px: f32) -> impl IntoElement {
    let glyph = match transport {
        McpTransportType::Stdio => Lucide::SquareTerminal,
        McpTransportType::Http => Lucide::Globe,
    };
    lucide(glyph, size_px)
}

pub(crate) fn transport_tile(
    transport: McpTransportType,
    box_px: f32,
    icon_px: f32,
    active: bool,
) -> impl IntoElement {
    let (label, bg, fg): (&str, ThemeColor, ThemeColor) = match (transport, active) {
        (McpTransportType::Stdio, true) => ("Stdio", stdio_surface, stdio_foreground),
        (McpTransportType::Http, true) => ("Streamable HTTP", http_surface, http_foreground),
        (McpTransportType::Stdio, false) => ("Stdio", muted_surface, muted_foreground),
        (McpTransportType::Http, false) => ("Streamable HTTP", muted_surface, muted_foreground),
    };
    view()
        .w(px(box_px))
        .h(px(box_px))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(bg)
        .text_color(fg)
        .role(AccessibilityRole::Image)
        .label(label)
        .child(transport_svg(transport, icon_px))
}

pub(crate) fn transport_badge(transport: McpTransportType, active: bool) -> impl IntoElement {
    let (label, bg, fg): (&str, ThemeColor, ThemeColor) = match (transport, active) {
        (McpTransportType::Stdio, true) => ("STDIO", stdio_surface, stdio_foreground),
        (McpTransportType::Http, true) => ("HTTP", http_surface, http_foreground),
        (McpTransportType::Stdio, false) => ("STDIO", muted_surface, muted_foreground),
        (McpTransportType::Http, false) => ("HTTP", muted_surface, muted_foreground),
    };
    super::primitives::pill_badge(label, bg, fg)
}

pub(crate) fn plus_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::Plus, size_px)
}

pub(crate) fn import_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::Download, size_px)
}

pub(crate) fn refresh_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::RefreshCw, size_px)
}

pub(super) fn palette_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::Palette, size_px)
}

pub(super) fn check_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::Check, size_px)
}

pub(super) fn chevron_down_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::ChevronDown, size_px)
}

pub(super) fn chevrons_up_down_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::ChevronsUpDown, size_px)
}

pub(super) fn trash_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::Trash, size_px)
}

pub(super) fn wrench_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::Wrench, size_px)
}

pub(super) fn warning_glyph(size_px: f32) -> impl IntoElement {
    lucide(Lucide::TriangleAlert, size_px)
}

pub(super) fn server_actions_icon(size_px: f32) -> impl IntoElement {
    lucide(Lucide::Ellipsis, size_px)
}

pub(super) fn appearance_icon(
    appearance: nsh_core::platform::Appearance,
    size_px: f32,
) -> impl IntoElement {
    let glyph = match appearance {
        nsh_core::platform::Appearance::System => Lucide::Monitor,
        nsh_core::platform::Appearance::Light => Lucide::Sun,
        nsh_core::platform::Appearance::Dark => Lucide::Moon,
    };
    lucide(glyph, size_px)
}

pub(crate) fn preset_tile(box_px: f32, icon_px: f32, active: bool) -> impl IntoElement {
    let (bg, fg): (ThemeColor, ThemeColor) = if active {
        (preset_badge_surface, preset_badge_foreground)
    } else {
        (muted_surface, muted_foreground)
    };
    view()
        .w(px(box_px))
        .h(px(box_px))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(bg)
        .text_color(fg)
        .role(AccessibilityRole::Image)
        .label("Preset")
        .child(lucide(Lucide::Layers, icon_px))
}

pub(crate) fn preset_header_tile() -> impl IntoElement {
    preset_tile(40.0, 20.0, true)
}

pub(super) fn back_chevron() -> impl IntoElement {
    lucide(Lucide::ChevronLeft, 14.0)
}

pub(crate) fn mapping_arrow() -> impl IntoElement {
    view()
        .w_4()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .text_color(|| theme().muted_foreground)
        .child(lucide(Lucide::ArrowRight, 15.0))
}

pub(crate) fn search_icon() -> impl IntoElement {
    view()
        .flex_shrink_0()
        .text_color(|| theme().muted_foreground)
        .child(lucide(Lucide::Search, 14.0))
}

pub(crate) fn warning_icon() -> impl IntoElement {
    view()
        .flex_shrink_0()
        .text_color(warning_foreground)
        .child(warning_glyph(15.0))
}

pub(crate) fn skill_tile(box_px: f32, icon_px: f32, active: bool) -> impl IntoElement {
    let (bg, fg): (ThemeColor, ThemeColor) = if active {
        (success_surface, success_foreground)
    } else {
        (muted_surface, muted_foreground)
    };
    view()
        .w(px(box_px))
        .h(px(box_px))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(bg)
        .text_color(fg)
        .role(AccessibilityRole::Image)
        .label("Skill")
        .child(lucide(Lucide::Book, icon_px))
}

/// Compact resource type icon for project rows (layers/book/terminal/globe + fallback name).
pub(crate) fn resource_type_icon(
    kind: agent_env::ResourceKind,
    transport: Option<McpTransportType>,
    enabled: bool,
) -> impl IntoElement {
    let (glyph, label, bg, fg): (Icon, &'static str, ThemeColor, ThemeColor) = match kind {
        agent_env::ResourceKind::Preset => (
            Lucide::Layers,
            "Preset",
            if enabled {
                preset_badge_surface
            } else {
                muted_surface
            },
            if enabled {
                preset_badge_foreground
            } else {
                muted_foreground
            },
        ),
        agent_env::ResourceKind::Skill => (
            Lucide::Book,
            "Skill",
            if enabled {
                success_surface
            } else {
                muted_surface
            },
            if enabled {
                success_foreground
            } else {
                muted_foreground
            },
        ),
        agent_env::ResourceKind::McpServer => match transport {
            Some(McpTransportType::Stdio) => (
                Lucide::SquareTerminal,
                "Stdio MCP server",
                if enabled {
                    stdio_surface
                } else {
                    muted_surface
                },
                if enabled {
                    stdio_foreground
                } else {
                    muted_foreground
                },
            ),
            Some(McpTransportType::Http) => (
                Lucide::Globe,
                "Streamable HTTP MCP server",
                if enabled { http_surface } else { muted_surface },
                if enabled {
                    http_foreground
                } else {
                    muted_foreground
                },
            ),
            None => (
                Lucide::SquareTerminal,
                "MCP server (unknown transport)",
                muted_surface,
                muted_foreground,
            ),
        },
    };
    view()
        .w(px(22.0))
        .h(px(22.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(bg)
        .text_color(fg)
        .role(AccessibilityRole::Image)
        .label(label)
        .child(lucide(glyph, 12.5))
}

pub(crate) fn sidebar_toggle_button(
    visible: bool,
    on_dark: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label = if visible {
        "Hide sidebar"
    } else {
        "Show sidebar"
    };
    let mut btn = button()
        .test_id("sidebar-toggle")
        .accessibility_label(label)
        .w_7()
        .h_7()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .on_press(on_press)
        .tooltip(styled_tooltip(label))
        .child(lucide(Lucide::PanelLeft, 15.0));
    if on_dark {
        btn = btn
            .app_class(SIDEBAR_PRESSABLE)
            .text_color(sidebar_muted_foreground)
            .hover(|style| style.bg(sidebar_hover).text_color(sidebar_foreground));
    } else {
        btn = btn
            .app_class(PRESSABLE)
            .border_1()
            .border_color(border)
            .bg(card_surface)
            .text_color(muted_foreground);
    }
    btn
}
