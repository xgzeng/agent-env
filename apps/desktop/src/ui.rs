//! Shared styling for workspace controls.

use std::sync::LazyLock;

use agent_env::skills_manager::AgentInfo;
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_base::{checkbox, switch, theme, tooltip};
use nsh_core::prelude::*;

pub(super) const PRESSABLE: &str =
    "hover:bg-accent active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring";

pub(super) const WORKSPACE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf4f5f9, 0x101522);
pub(super) const LIBRARY_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0x181f2e);
pub(super) const WORKSPACE_BORDER: AdaptiveColor = AdaptiveColor::rgb(0xdde2ed, 0x303b51);
pub(super) const PRESET_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf0f3fa, 0x242e42);
pub(super) const PENDING_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xedf0ff, 0x293251);

pub(super) const SIDEBAR_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x1e2941, 0x121927);
pub(super) const SIDEBAR_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xf1f4ff, 0xe4e9f6);
pub(super) const SIDEBAR_SECONDARY: AdaptiveColor = AdaptiveColor::rgb(0xb6c2da, 0xa6b2c9);
pub(super) const SIDEBAR_HOVER: AdaptiveColor = AdaptiveColor::rgb(0x2a3855, 0x202c44);
pub(super) const SELECTED_PROJECT: AdaptiveColor = AdaptiveColor::rgb(0x394b76, 0x2d3d66);
pub(super) const SIDEBAR_INDICATOR: AdaptiveColor = AdaptiveColor::rgb(0xa7baff, 0xa7baff);

pub(super) const SAVE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x394ab5, 0xabbaff);
pub(super) const SAVE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0x151d43);
pub(super) const PENDING_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x364797, 0xb7c7ff);

const SKILL_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xdff3f0, 0x153a3a);
const SKILL_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x236966, 0x9cdbd2);

pub(super) fn project_mark() -> impl IntoElement {
    view()
        .w_10()
        .h_10()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(SAVE_SURFACE)
        .child(
            view()
                .items_start()
                .child(view().w_2().h_1().rounded_sm().bg(SAVE_FOREGROUND))
                .child(view().w_5().h_3().rounded_sm().bg(SAVE_FOREGROUND)),
        )
}

pub(super) fn library_mark(kind: agent_env::library::Kind) -> impl IntoElement {
    use agent_env::library::Kind;

    let (symbol, surface, foreground) = match kind {
        Kind::Skill => ("⌘", SKILL_SURFACE, SKILL_FOREGROUND),
        Kind::SkillPreset => ("▤", SKILL_SURFACE, SKILL_FOREGROUND),
        Kind::McpServer => ("↔", PENDING_SURFACE, PENDING_FOREGROUND),
        Kind::McpPreset => ("▤", PENDING_SURFACE, PENDING_FOREGROUND),
    };
    view()
        .w_6()
        .h_6()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_sm()
        .bg(surface)
        .child(text(symbol).text_sm().text_color(foreground))
}

const VENDOR_ICON_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0xf4f6ff);

macro_rules! vendor_logo {
    ($name:literal) => {{
        static URI: LazyLock<String> = LazyLock::new(|| {
            let png = include_bytes!(concat!("../assets/agents/", $name));
            format!("data:image/png;base64,{}", STANDARD.encode(png))
        });
        URI.as_str()
    }};
}

pub(super) fn agent_toggle<F: Fn(&bool) + 'static>(
    agent: &AgentInfo,
    enabled: bool,
    on_change: F,
) -> impl IntoElement + use<F> {
    let action = if enabled { "Disable" } else { "Enable" };
    checkbox()
        .test_id(&format!("target-agent-{}", agent.key))
        .accessibility_label(agent.display_name.clone())
        .checked(enabled)
        .on_change(on_change)
        .app_class(PRESSABLE)
        .w_9()
        .h_9()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .border_1()
        .border_color(if enabled {
            SAVE_SURFACE
        } else {
            AdaptiveColor::TRANSPARENT
        })
        .tooltip(
            tooltip()
                .rounded_md()
                .bg(LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(format!("{action} {}", agent.display_name)).text_sm()),
        )
        .child(agent_mark(agent, enabled))
}

fn agent_mark(agent: &AgentInfo, enabled: bool) -> impl IntoElement + use<> {
    let logo = if agent.is_custom {
        None
    } else {
        match agent.key.as_str() {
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
    };
    let tile = view()
        .w_6()
        .h_6()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_sm()
        .opacity(if enabled { 1.0 } else { 0.65 });
    if let Some(logo) = logo {
        tile.bg(VENDOR_ICON_SURFACE).child(image(logo).w_4().h_4())
    } else {
        let initial: String = agent
            .display_name
            .trim_start()
            .chars()
            .take(1)
            .flat_map(char::to_uppercase)
            .collect();
        tile.bg(PRESET_SURFACE).child(
            text(initial)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(PENDING_FOREGROUND),
        )
    }
}

pub(super) fn selection_mark(checked: bool) -> impl IntoElement {
    view()
        .w_4()
        .h_4()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .border_color(move || {
            if checked {
                SAVE_SURFACE
            } else {
                theme().muted_foreground
            }
        })
        .bg(move || {
            if checked {
                SAVE_SURFACE
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .child(
            text(if checked { "✓" } else { "" })
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(SAVE_FOREGROUND),
        )
}

pub(super) fn enable_switch<F: Fn(&bool) + 'static>(
    id: &str,
    label: String,
    enabled: bool,
    on_change: F,
) -> impl IntoElement + use<F> {
    switch()
        .test_id(id)
        .accessibility_label(label)
        .checked(enabled)
        .on_change(on_change)
        .app_class(PRESSABLE)
        .w_14()
        .h_7()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_sm()
        .track_class("w-9 rounded-full p-0.5 transition-colors")
        .track_style(|s| {
            s.bg(|| theme().muted_foreground)
                .checked(|s| s.bg(SAVE_SURFACE))
        })
        .thumb_class("size-4 rounded-full bg-background transition-transform checked:translate-x-4")
}
