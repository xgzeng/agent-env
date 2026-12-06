//! Shared styling for workspace controls.

use std::sync::LazyLock;

use agent_env::library::Kind;
use agent_env::mcp::registry::Transport;
use agent_env::skills_manager::AgentInfo;
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_base::{button, checkbox, switch, theme, tooltip};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

pub(super) const PRESSABLE: &str =
    "hover:bg-accent active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring";

pub(super) const SIDEBAR_PRESSABLE: &str =
    "active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring";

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

const WARNING_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x8a4b0f, 0xf8c66d);

const SKILL_ENABLED: AdaptiveColor = AdaptiveColor::rgb(0x11614e, 0x8ee7cb);
const SKILL_DISABLED: AdaptiveColor = AdaptiveColor::rgb(0x536962, 0x91aaa2);
const SKILL_PRESET_ENABLED: AdaptiveColor = AdaptiveColor::rgb(0x325228, 0xa9df98);
const SKILL_PRESET_DISABLED: AdaptiveColor = AdaptiveColor::rgb(0x586b52, 0x9daea0);
const MCP_SERVER_ENABLED: AdaptiveColor = AdaptiveColor::rgb(0x235491, 0xadcaff);
const MCP_SERVER_DISABLED: AdaptiveColor = AdaptiveColor::rgb(0x54657e, 0x979fb6);
const MCP_PRESET_ENABLED: AdaptiveColor = AdaptiveColor::rgb(0x5e3c8b, 0xd8bbff);
const MCP_PRESET_DISABLED: AdaptiveColor = AdaptiveColor::rgb(0x685d78, 0xada0bf);

const TRASH_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M3 6h18M19 6v14a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6m3 0V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m-6 4v7m4-7v7"/>
</svg>"#;

const WARNING_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M10.3 4.9 2.5 18a2 2 0 0 0 1.7 3h15.6a2 2 0 0 0 1.7-3L13.7 4.9a2 2 0 0 0-3.4 0ZM12 9v4m0 4h.01"/>
</svg>"#;

pub(super) fn library_warning(id: &str, status: String) -> impl IntoElement + use<> {
    view()
        .test_id(id)
        .role(AccessibilityRole::Image)
        .label(status.clone())
        .w_6()
        .h_6()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .text_color(WARNING_FOREGROUND)
        .tooltip(
            tooltip()
                .rounded_md()
                .bg(LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(status).text_sm()),
        )
        .child(svg(ImageSrc::svg_markup(WARNING_ICON)).w_4().h_4())
}

pub(super) fn remove_project_button(
    name: String,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_shrink_0()
        .opacity(0.0)
        .group_hover(|s| s.opacity(1.0))
        .child(
            button()
                .focusable(false)
                .accessibility_label(format!("Remove {name} from Projects"))
                .w_6()
                .h_6()
                .items_center()
                .justify_center()
                .rounded_sm()
                .text_color(SIDEBAR_SECONDARY)
                .hover(|s| {
                    s.bg(SIDEBAR_FOREGROUND.opacity(0.12))
                        .text_color(SIDEBAR_FOREGROUND)
                })
                .active(|s| s.opacity(0.75))
                .on_press(on_press)
                .child(svg(ImageSrc::svg_markup(TRASH_ICON)).w_4().h_4()),
        )
}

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

pub(super) fn library_item_name(name: String, kind: Kind, enabled: bool) -> impl IntoElement {
    let color = library_item_color(kind, enabled);
    view()
        .self_start()
        .max_w(percentage(1.0))
        .px_1()
        .rounded_sm()
        .when(enabled, |name| name.bg(color.opacity(0.12)))
        .child(
            text(name)
                .truncate()
                .text_color(color)
                .font_weight(if enabled {
                    FontWeight::BOLD
                } else if kind.member_kind().is_some() {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                }),
        )
}

fn library_item_color(kind: Kind, enabled: bool) -> AdaptiveColor {
    match (kind, enabled) {
        (Kind::Skill, true) => SKILL_ENABLED,
        (Kind::Skill, false) => SKILL_DISABLED,
        (Kind::SkillPreset, true) => SKILL_PRESET_ENABLED,
        (Kind::SkillPreset, false) => SKILL_PRESET_DISABLED,
        (Kind::McpServer, true) => MCP_SERVER_ENABLED,
        (Kind::McpServer, false) => MCP_SERVER_DISABLED,
        (Kind::McpPreset, true) => MCP_PRESET_ENABLED,
        (Kind::McpPreset, false) => MCP_PRESET_DISABLED,
    }
}

pub(super) fn library_disclosure(expanded: bool) -> impl IntoElement {
    let path = if expanded {
        "m6 9 6 6 6-6"
    } else {
        "m9 6 6 6-6 6"
    };
    let icon = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"
        stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        <path d="{path}"/></svg>"#
    );
    svg(ImageSrc::svg_markup(&icon)).w_4().h_4()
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
    checkbox()
        .test_id(&format!("target-agent-{}", agent.key))
        .accessibility_label(agent.display_name.clone())
        .checked(enabled)
        .on_change(on_change)
        .app_class(PRESSABLE)
        .w_10()
        .h_10()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .tooltip(
            tooltip()
                .rounded_md()
                .bg(LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(agent.display_name.clone()).text_sm()),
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
        .w_8()
        .h_8()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_sm()
        .when(!enabled, |tile| tile.grayscale(1.0).opacity(0.65));
    if let Some(logo) = logo {
        tile.bg(VENDOR_ICON_SURFACE).child(image(logo).w_6().h_6())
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
                .text_base()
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

pub(super) fn editor_field(
    label: impl Into<String>,
    value: String,
    change: impl Fn(&str) + 'static,
    blur: impl Fn() + 'static,
    commit: impl Fn() + 'static,
) -> impl IntoElement {
    let label = label.into();
    view()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(text(label.clone()).text_sm())
        .child(editor_input(label, value, change, blur, commit))
}

pub(super) fn editor_input(
    label: String,
    value: String,
    change: impl Fn(&str) + 'static,
    blur: impl Fn() + 'static,
    commit: impl Fn() + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    nsh_base::input()
        .label(label)
        .value(move || live_value.get())
        .on_change(move |value: &str| {
            live_value.set(value.to_owned());
            change(value);
        })
        .on_blur(blur)
        .submit_behavior(SubmitBehavior::Submit)
        .on_submit(move |_: &str| commit())
        .h_9()
        .px_3()
        .rounded_md()
        .border_1()
        .border_color(|| theme().input)
        .focus(|style| style.border_color(|| theme().ring))
}

const SERVER_ACTIONS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
    <circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/>
</svg>"#;

pub(super) fn server_actions(
    name: &str,
    disabled: bool,
    delete: impl Fn() + 'static,
) -> impl IntoElement {
    let label = format!("Actions for {name}");
    nsh_base::menu()
        .align(nsh_core::overlay::Align::End)
        .margin(px(8.0))
        .offset(px(4.0))
        .popup_style(|style| {
            style
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .bg(|| theme().popover)
                .shadow_md()
        })
        .trigger(
            button()
                .app_class(PRESSABLE)
                .accessibility_label(label)
                .disabled(disabled)
                .w_8()
                .h_8()
                .items_center()
                .justify_center()
                .rounded_sm()
                .child(svg(ImageSrc::svg_markup(SERVER_ACTIONS_ICON)).w_4().h_4()),
        )
        .child(
            nsh_base::menu_item()
                .destructive(true)
                .app_class(PRESSABLE)
                .px_3()
                .py_1()
                .rounded_sm()
                .on_select(delete)
                .child(text("Delete")),
        )
}

pub(super) fn add_mapping(ready: Signal<bool>, add: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .accessibility_label("Add mapping")
        .disabled(move || !ready.get())
        .opacity(move || if ready.get() { 1.0 } else { 0.45_f32 })
        .w_8()
        .h_9()
        .rounded_sm()
        .items_center()
        .justify_center()
        .tooltip(
            tooltip()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(|| theme().popover)
                .child(text("Add mapping")),
        )
        .on_press(add)
        .child(svg(ImageSrc::svg_markup(PLUS_ICON)).w_4().h_4())
}

pub(super) fn remove_mapping(index: usize, remove: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .accessibility_label(format!("Remove mapping {}", index + 1))
        .w_8()
        .h_9()
        .rounded_sm()
        .items_center()
        .justify_center()
        .on_press(remove)
        .child(svg(ImageSrc::svg_markup(TRASH_ICON)).w_4().h_4())
}

pub(super) fn transport_icon(transport: Transport) -> impl IntoElement {
    const STDIO: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
        fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        <rect x="3" y="5" width="18" height="14" rx="2"/><path d="m7 9 3 3-3 3m6 0h4"/>
    </svg>"#;
    const HTTP: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
        fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
        <circle cx="12" cy="12" r="9"/><ellipse cx="12" cy="12" rx="4" ry="9"/><path d="M3 12h18"/>
    </svg>"#;
    let (label, icon) = match transport {
        Transport::Stdio => ("Stdio", STDIO),
        Transport::Http => ("Streamable HTTP", HTTP),
    };
    view()
        .w_5()
        .h_5()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .role(AccessibilityRole::Image)
        .label(label)
        .text_color(|| theme().muted_foreground)
        .tooltip(
            tooltip()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(|| theme().popover)
                .child(text(label)),
        )
        .child(svg(ImageSrc::svg_markup(icon)).w_4().h_4())
}

const PLUS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
    <path d="M12 5v14M5 12h14"/>
</svg>"#;

pub(super) fn preset_plus(
    reference: ElementRef,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .element_ref(&reference)
        .app_class(SIDEBAR_PRESSABLE)
        .hover(|style| style.bg(SIDEBAR_HOVER))
        .accessibility_label("Add preset")
        .w_7()
        .h_7()
        .justify_center()
        .items_center()
        .rounded_sm()
        .bg(SIDEBAR_HOVER)
        .text_color(SIDEBAR_FOREGROUND)
        .on_press(on_press)
        .tooltip(tooltip().child(text("Add preset")))
        .child(svg(ImageSrc::svg_markup(PLUS_ICON)).w_4().h_4())
}

pub(super) fn preset_trash(name: String, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(SIDEBAR_PRESSABLE)
        .hover(|style| style.bg(SIDEBAR_HOVER))
        .accessibility_label(format!("Delete preset {name}"))
        .w_6()
        .h_6()
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .rounded_sm()
        .text_color(SIDEBAR_FOREGROUND)
        .opacity(0.0)
        .group_hover(|style| style.opacity(1.0))
        .group_focus_within(|style| style.opacity(1.0))
        .focus(|style| style.opacity(1.0))
        .on_press(on_press)
        .child(svg(ImageSrc::svg_markup(TRASH_ICON)).w_4().h_4())
}
