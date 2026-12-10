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

pub(super) const STDIO_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xe9ecfb, 0x252f52);
pub(super) const STDIO_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x394ab5, 0xabbaff);
pub(super) const HTTP_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xe3f3f6, 0x18343d);
pub(super) const HTTP_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x0e6f80, 0x76d6e6);
pub(super) const PRESET_BADGE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf0e8ff, 0x31234a);
pub(super) const PRESET_BADGE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x5e3c8b, 0xd8bbff);
pub(super) const TERMINAL_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x0f1626, 0x0b101c);
pub(super) const TERMINAL_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xe4e9f6, 0xe4e9f6);
pub(super) const TERMINAL_PROMPT: AdaptiveColor = AdaptiveColor::rgb(0x7f93ff, 0x8ea2ff);
pub(super) const ROW_ENABLED_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfafbff, 0x1d2538);
pub(super) const CARD_DIVIDER: AdaptiveColor = AdaptiveColor::rgb(0xeef0f6, 0x263147);
pub(super) const CHIP_ACTIVE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0x1e2941, 0xabbaff);
pub(super) const CHIP_ACTIVE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xffffff, 0x151d43);
pub(super) const MUTED_TILE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xeef0f6, 0x242e42);
pub(super) const MUTED_TILE_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x7a8497, 0x8a95ab);
pub(super) const SKILL_BADGE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xe3f6ee, 0x16382f);
pub(super) const WARNING_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfffbeb, 0x2b2316);
pub(super) const WARNING_BORDER: AdaptiveColor = AdaptiveColor::rgb(0xfde68a, 0x59421d);
pub(super) const WARNING_BADGE_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfef3c7, 0x3d2e14);
pub(super) const PRESET_DISABLED_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xf4f5f9, 0x1f2738);
pub(super) const SUCCESS_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xe3f6ee, 0x16382f);
pub(super) const SUCCESS_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x11614e, 0x8ee7cb);
pub(super) const ERROR_SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xfdecea, 0x3b1c1c);
pub(super) const ERROR_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0xb42318, 0xfca5a5);

pub(super) const WARNING_FOREGROUND: AdaptiveColor = AdaptiveColor::rgb(0x8a4b0f, 0xf8c66d);

pub(super) const SKILL_ENABLED: AdaptiveColor = AdaptiveColor::rgb(0x11614e, 0x8ee7cb);
const MCP_SERVER_ENABLED: AdaptiveColor = AdaptiveColor::rgb(0x235491, 0xadcaff);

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
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .bg(WARNING_BADGE_SURFACE)
        .flex_shrink_0()
        .text_color(WARNING_FOREGROUND)
        .tooltip(
            tooltip()
                .rounded_md()
                .bg(LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(status.clone()).text_sm()),
        )
        .child(svg(ImageSrc::svg_markup(WARNING_ICON)).w_3().h_3())
        .child(
            text(status)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

pub(super) fn info_hint(tip: &'static str) -> impl IntoElement {
    view()
        .w(px(15.0))
        .h(px(15.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .text_color(|| theme().muted_foreground)
        .role(AccessibilityRole::Image)
        .label(tip)
        .tooltip(
            tooltip()
                .rounded_md()
                .bg(LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(tip).text_sm()),
        )
        .child(
            text("?")
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

pub(super) fn sidebar_indicator(active: bool) -> impl IntoElement {
    view()
        .w(px(3.0))
        .h_4()
        .flex_shrink_0()
        .rounded_sm()
        .bg(if active {
            SIDEBAR_INDICATOR
        } else {
            AdaptiveColor::TRANSPARENT
        })
}

pub(super) fn sidebar_section_title(title: &str) -> impl IntoElement {
    text(title.to_uppercase())
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(SIDEBAR_SECONDARY)
}

pub(super) fn sidebar_add_button(
    label: &'static str,
    reference: Option<ElementRef>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut btn = button()
        .app_class(SIDEBAR_PRESSABLE)
        .hover(|style| style.bg(SELECTED_PROJECT))
        .accessibility_label(label)
        .w_6()
        .h_6()
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .rounded_sm()
        .bg(SIDEBAR_HOVER)
        .text_color(SIDEBAR_FOREGROUND)
        .on_press(on_press)
        .tooltip(tooltip().child(text(label)))
        .child(svg(ImageSrc::svg_markup(PLUS_ICON)).w(px(14.0)).h(px(14.0)));
    if let Some(reference) = reference {
        btn = btn.element_ref(&reference);
    }
    btn
}

pub(super) fn remove_project_button(
    name: String,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_shrink_0()
        .opacity(0.0)
        .group_hover(|s| s.opacity(1.0))
        .group_focus_within(|s| s.opacity(1.0))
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
                .child(
                    svg(ImageSrc::svg_markup(TRASH_ICON))
                        .w(px(14.0))
                        .h(px(14.0)),
                ),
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

pub(super) fn library_item_title(name: String, is_preset: bool, enabled: bool) -> impl IntoElement {
    text(name)
        .truncate()
        .text_size(if is_preset { px(13.5) } else { px(13.0) })
        .font_weight(if enabled {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .when(!enabled, |t| t.text_color(|| theme().muted_foreground))
}

pub(super) fn library_kind_badge(kind: Kind, enabled: bool) -> impl IntoElement {
    let (short, full, bg, fg) = match (kind, enabled) {
        (Kind::SkillPreset | Kind::McpPreset, true) => {
            ("P", "Preset", PRESET_BADGE_SURFACE, PRESET_BADGE_FOREGROUND)
        }
        (Kind::Skill, true) => ("S", "Skill", SKILL_BADGE_SURFACE, SKILL_ENABLED),
        (Kind::McpServer, true) => ("M", "MCP server", STDIO_SURFACE, MCP_SERVER_ENABLED),
        (Kind::SkillPreset | Kind::McpPreset, false) => {
            ("P", "Preset", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND)
        }
        (Kind::Skill, false) => ("S", "Skill", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
        (Kind::McpServer, false) => ("M", "MCP server", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
    };
    view()
        .w(px(22.0))
        .h(px(22.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(bg)
        .role(AccessibilityRole::Image)
        .label(full)
        .tooltip(
            tooltip()
                .rounded_md()
                .bg(LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(full).text_sm()),
        )
        .child(
            text(short)
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(fg),
        )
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
        .w_9()
        .h_9()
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
        .w(px(30.0))
        .h(px(30.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .border_1()
        .border_color(CARD_DIVIDER)
        .when(!enabled, |tile| tile.grayscale(1.0).opacity(0.6));
    if let Some(logo) = logo {
        tile.bg(VENDOR_ICON_SURFACE).child(image(logo).w_5().h_5())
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
                .text_sm()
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

pub(super) fn inline_row_field(
    label: &'static str,
    value: String,
    placeholder: &'static str,
    leading_icon: Option<Transport>,
    change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    let input = nsh_base::input()
        .label(label)
        .placeholder(placeholder)
        .value(move || live_value.get())
        .on_change(move |value: &str| {
            live_value.set(value.to_owned());
            change(value);
        })
        .flex_1()
        .min_w_0()
        .text_size(px(12.5));

    let control = if let Some(transport) = leading_icon {
        view()
            .flex_1()
            .min_w_0()
            .h_9()
            .px_3()
            .gap_2()
            .flex_row()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(WORKSPACE_BORDER)
            .bg(LIBRARY_SURFACE)
            .child(
                view()
                    .flex_shrink_0()
                    .text_color(HTTP_FOREGROUND)
                    .child(transport_svg(transport, 14.0)),
            )
            .child(input.bg(AdaptiveColor::TRANSPARENT))
            .into_element()
    } else {
        input
            .h_9()
            .px_3()
            .rounded_md()
            .bg(LIBRARY_SURFACE)
            .border_1()
            .border_color(WORKSPACE_BORDER)
            .focus(|style| style.border_color(SAVE_SURFACE))
            .into_element()
    };

    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            text(label)
                .w(px(104.0))
                .flex_shrink_0()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM),
        )
        .child(control)
}

pub(super) fn inline_header_input(
    label: impl Into<String>,
    value: String,
    placeholder: &'static str,
    title: bool,
    change: impl Fn(&str) + 'static,
    blur: impl Fn() + 'static,
    commit: impl Fn() + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    let mut field = nsh_base::input()
        .label(label.into())
        .placeholder(placeholder)
        .value(move || live_value.get())
        .on_change(move |value: &str| {
            live_value.set(value.to_owned());
            change(value);
        })
        .on_blur(blur)
        .submit_behavior(SubmitBehavior::Submit)
        .on_submit(move |_: &str| commit())
        .px_2()
        .rounded_md()
        .border_1()
        .border_color(AdaptiveColor::TRANSPARENT)
        .bg(AdaptiveColor::TRANSPARENT)
        .hover(|style| style.border_color(WORKSPACE_BORDER))
        .focus(|style| style.border_color(SAVE_SURFACE).bg(LIBRARY_SURFACE));
    if title {
        field = field
            .h(px(34.0))
            .text_size(px(22.0))
            .font_weight(FontWeight::SEMIBOLD);
    } else {
        field = field
            .h(px(26.0))
            .text_size(px(13.0))
            .text_color(|| theme().muted_foreground);
    }
    field
}

pub(super) fn command_input(
    label: impl Into<String>,
    value: String,
    change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    view()
        .h(px(38.0))
        .px_3()
        .gap_2()
        .flex_row()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .bg(TERMINAL_SURFACE)
        .child(
            text("$")
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(TERMINAL_PROMPT),
        )
        .child(
            nsh_base::input()
                .label(label.into())
                .flex_1()
                .min_w_0()
                .value(move || live_value.get())
                .on_change(move |value: &str| {
                    live_value.set(value.to_owned());
                    change(value);
                })
                .bg(AdaptiveColor::TRANSPARENT)
                .text_color(TERMINAL_FOREGROUND)
                .text_size(px(12.5)),
        )
}

pub(super) fn mapping_input(
    label: String,
    value: String,
    placeholder: &'static str,
    is_new_row: bool,
    change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    nsh_base::input()
        .label(label)
        .placeholder(placeholder)
        .value(move || live_value.get())
        .on_change(move |value: &str| {
            live_value.set(value.to_owned());
            change(value);
        })
        .h(px(34.0))
        .px(px(10.0))
        .rounded_md()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .bg(if is_new_row {
            ROW_ENABLED_SURFACE
        } else {
            LIBRARY_SURFACE
        })
        .text_size(px(12.5))
        .focus(|style| style.border_color(SAVE_SURFACE).bg(LIBRARY_SURFACE))
}

const SERVER_ACTIONS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
    <circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/>
</svg>"#;

pub(super) fn server_actions(
    name: &str,
    disabled: bool,
    edit: impl Fn() + 'static,
    inspect: impl Fn() + 'static,
    check: impl Fn() + 'static,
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
                .w_7()
                .h_7()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_color(|| theme().muted_foreground)
                .child(svg(ImageSrc::svg_markup(SERVER_ACTIONS_ICON)).w_4().h_4()),
        )
        .child(
            nsh_base::menu_item()
                .app_class(PRESSABLE)
                .px_3()
                .py_1()
                .rounded_sm()
                .on_select(edit)
                .child(text("Edit").text_sm()),
        )
        .child(
            nsh_base::menu_item()
                .app_class(PRESSABLE)
                .px_3()
                .py_1()
                .rounded_sm()
                .on_select(inspect)
                .child(text("Inspect").text_sm()),
        )
        .child(
            nsh_base::menu_item()
                .app_class(PRESSABLE)
                .px_3()
                .py_1()
                .rounded_sm()
                .on_select(check)
                .child(text("Check").text_sm()),
        )
        .child(
            nsh_base::menu_item()
                .destructive(true)
                .app_class(PRESSABLE)
                .px_3()
                .py_1()
                .rounded_sm()
                .on_select(delete)
                .child(text("Delete").text_sm()),
        )
}

pub(super) fn add_mapping(ready: Signal<bool>, add: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .accessibility_label("Add mapping")
        .disabled(move || !ready.get())
        .bg(move || {
            if ready.get() {
                SAVE_SURFACE
            } else {
                MUTED_TILE_SURFACE
            }
        })
        .text_color(move || {
            if ready.get() {
                SAVE_FOREGROUND
            } else {
                MUTED_TILE_FOREGROUND
            }
        })
        .opacity(move || if ready.get() { 1.0 } else { 0.6_f32 })
        .w_8()
        .h(px(34.0))
        .rounded_md()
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
        .child(svg(ImageSrc::svg_markup(PLUS_ICON)).w(px(15.0)).h(px(15.0)))
}

pub(super) fn remove_mapping(index: usize, remove: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .accessibility_label(format!("Remove mapping {}", index + 1))
        .w_8()
        .h(px(34.0))
        .rounded_md()
        .text_color(|| theme().muted_foreground)
        .items_center()
        .justify_center()
        .on_press(remove)
        .child(
            svg(ImageSrc::svg_markup(TRASH_ICON))
                .w(px(15.0))
                .h(px(15.0)),
        )
}

const STDIO_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <rect x="3" y="5" width="18" height="14" rx="2"/><path d="m7 9 3 3-3 3m6 0h4"/>
</svg>"#;

const HTTP_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
    <circle cx="12" cy="12" r="9"/><ellipse cx="12" cy="12" rx="4" ry="9"/><path d="M3 12h18"/>
</svg>"#;

const LAYERS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="m12 3 9 5-9 5-9-5 9-5Zm-9 9 9 5 9-5M3 16l9 5 9-5"/>
</svg>"#;

const CHEVRON_LEFT_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="m15 18-6-6 6-6"/>
</svg>"#;

const ARROW_RIGHT_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M5 12h14m-6-6 6 6-6 6"/>
</svg>"#;

const SEARCH_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
    <circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>
</svg>"#;

const INSPECT_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2"/>
    <circle cx="12" cy="12" r="3"/><path d="m16 16-1.9-1.9"/>
</svg>"#;

pub(super) fn inspect_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(INSPECT_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(super) fn transport_svg(transport: Transport, size_px: f32) -> impl IntoElement {
    let icon = match transport {
        Transport::Stdio => STDIO_ICON,
        Transport::Http => HTTP_ICON,
    };
    svg(ImageSrc::svg_markup(icon))
        .w(px(size_px))
        .h(px(size_px))
}

pub(super) fn transport_tile(
    transport: Transport,
    box_px: f32,
    icon_px: f32,
    active: bool,
) -> impl IntoElement {
    let (label, bg, fg) = match (transport, active) {
        (Transport::Stdio, true) => ("Stdio", STDIO_SURFACE, STDIO_FOREGROUND),
        (Transport::Http, true) => ("Streamable HTTP", HTTP_SURFACE, HTTP_FOREGROUND),
        (Transport::Stdio, false) => ("Stdio", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
        (Transport::Http, false) => ("Streamable HTTP", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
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

pub(super) fn transport_badge(transport: Transport, active: bool) -> impl IntoElement {
    let (label, bg, fg) = match (transport, active) {
        (Transport::Stdio, true) => ("STDIO", STDIO_SURFACE, STDIO_FOREGROUND),
        (Transport::Http, true) => ("HTTP", HTTP_SURFACE, HTTP_FOREGROUND),
        (Transport::Stdio, false) => ("STDIO", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
        (Transport::Http, false) => ("HTTP", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
    };
    view()
        .flex_shrink_0()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .bg(bg)
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg),
        )
}

pub(super) fn preset_header_tile() -> impl IntoElement {
    view()
        .w_10()
        .h_10()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(PRESET_BADGE_SURFACE)
        .text_color(PRESET_BADGE_FOREGROUND)
        .child(svg(ImageSrc::svg_markup(LAYERS_ICON)).w_5().h_5())
}

pub(super) fn back_chevron() -> impl IntoElement {
    svg(ImageSrc::svg_markup(CHEVRON_LEFT_ICON))
        .w(px(14.0))
        .h(px(14.0))
}

pub(super) fn breadcrumb(
    ui: &super::Ui,
    section: &str,
    current: impl Into<String>,
) -> impl IntoElement {
    let mut bar = view().flex_row().items_center().gap(px(6.0));
    if !ui.sidebar_visible.get() {
        let show_ui = ui.clone();
        bar = bar
            .child(sidebar_toggle_button(false, false, move || {
                show_ui.toggle_sidebar();
            }))
            .child(view().w(px(2.0)));
    }
    bar.child(
        text(section.to_uppercase())
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground),
    )
    .child(
        text("/")
            .text_size(px(12.5))
            .text_color(|| theme().muted_foreground),
    )
    .child(
        text(current.into())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .truncate(),
    )
}

pub(super) fn breadcrumb_subpage(
    ui: &super::Ui,
    section: &str,
    parent: impl Into<String>,
    parent_accessibility_label: &'static str,
    on_back: impl Fn() + 'static,
    current: impl Into<String>,
) -> impl IntoElement {
    let mut bar = view().flex_row().items_center().gap(px(6.0));
    if !ui.sidebar_visible.get() {
        let show_ui = ui.clone();
        bar = bar
            .child(sidebar_toggle_button(false, false, move || {
                show_ui.toggle_sidebar();
            }))
            .child(view().w(px(2.0)));
    }
    bar.child(
        text(section.to_uppercase())
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground),
    )
    .child(
        text("/")
            .text_size(px(12.5))
            .text_color(|| theme().muted_foreground),
    )
    .child(
        button()
            .app_class(PRESSABLE)
            .accessibility_label(parent_accessibility_label)
            .flex_row()
            .items_center()
            .gap_1()
            .px_1()
            .py(px(2.0))
            .rounded_sm()
            .text_color(STDIO_FOREGROUND)
            .on_press(on_back)
            .child(back_chevron())
            .child(
                text(parent.into())
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate(),
            ),
    )
    .child(
        text("/")
            .text_size(px(12.5))
            .text_color(|| theme().muted_foreground),
    )
    .child(
        text(current.into())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .truncate(),
    )
}

pub(super) fn mapping_arrow() -> impl IntoElement {
    view()
        .w_4()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .text_color(|| theme().muted_foreground)
        .child(
            svg(ImageSrc::svg_markup(ARROW_RIGHT_ICON))
                .w(px(15.0))
                .h(px(15.0)),
        )
}

pub(super) fn search_icon() -> impl IntoElement {
    view()
        .flex_shrink_0()
        .text_color(|| theme().muted_foreground)
        .child(
            svg(ImageSrc::svg_markup(SEARCH_ICON))
                .w(px(14.0))
                .h(px(14.0)),
        )
}

pub(super) fn warning_icon() -> impl IntoElement {
    view().flex_shrink_0().text_color(WARNING_FOREGROUND).child(
        svg(ImageSrc::svg_markup(WARNING_ICON))
            .w(px(15.0))
            .h(px(15.0)),
    )
}

const PLUS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
    <path d="M12 5v14M5 12h14"/>
</svg>"#;

const SKILL_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2Z"/>
</svg>"#;

pub(super) fn skill_tile(box_px: f32, icon_px: f32, active: bool) -> impl IntoElement {
    let (bg, fg) = if active {
        (SKILL_BADGE_SURFACE, SKILL_ENABLED)
    } else {
        (MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND)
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
        .child(
            svg(ImageSrc::svg_markup(SKILL_ICON))
                .w(px(icon_px))
                .h(px(icon_px)),
        )
}

pub(super) fn pill_badge(
    label: impl Into<String>,
    bg: AdaptiveColor,
    fg: AdaptiveColor,
) -> impl IntoElement {
    view()
        .flex_shrink_0()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .bg(bg)
        .child(
            text(label.into())
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg),
        )
}

pub(super) fn filter_chip(
    label: String,
    active: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .h_7()
        .px_3()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(if active {
            CHIP_ACTIVE_SURFACE
        } else {
            WORKSPACE_BORDER
        })
        .bg(if active {
            CHIP_ACTIVE_SURFACE
        } else {
            LIBRARY_SURFACE
        })
        .text_color(move || {
            if active {
                CHIP_ACTIVE_FOREGROUND
            } else {
                theme().muted_foreground
            }
        })
        .on_press(on_press)
        .child(text(label).text_size(px(12.0)).font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        }))
}

pub(super) fn agent_badge(agent: &AgentInfo) -> impl IntoElement + use<> {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .pl_1()
        .pr_2()
        .py(px(3.0))
        .rounded_md()
        .border_1()
        .border_color(CARD_DIVIDER)
        .bg(WORKSPACE_SURFACE)
        .child(agent_mark_small(agent))
        .child(
            text(agent.display_name.clone())
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM),
        )
}

fn agent_mark_small(agent: &AgentInfo) -> impl IntoElement + use<> {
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
        .w(px(20.0))
        .h(px(20.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .border_color(CARD_DIVIDER);
    if let Some(logo) = logo {
        tile.bg(VENDOR_ICON_SURFACE)
            .child(image(logo).w(px(14.0)).h(px(14.0)))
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
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(PENDING_FOREGROUND),
        )
    }
}

pub(super) fn markdown_view(markdown: String) -> impl IntoElement {
    nsh_base::text_view()
        .markdown(Some(SharedString::from(markdown)))
        .selectable(true)
        .code_block_actions(vec![
            nsh_base::TextViewCodeAction::new("copy").with_label("Copy"),
        ])
        .classes(nsh_base::TextViewClasses {
            heading1: Some("text-xl font-semibold".into()),
            heading2: Some("text-lg font-semibold".into()),
            heading3: Some("text-base font-semibold".into()),
            code: Some("font-mono text-xs px-1 py-0.5 rounded bg-muted".into()),
            code_block: Some("rounded-md p-3 bg-muted".into()),
            blockquote: Some("border-l-2 pl-3 text-muted-foreground".into()),
            ..Default::default()
        })
        .gap_3()
        .text_size(px(13.5))
        .line_height(px(20.0))
        .text_color(|| theme().foreground)
}

const SIDEBAR_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>
</svg>"#;

pub(super) fn sidebar_toggle_button(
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
        .tooltip(
            tooltip()
                .rounded_md()
                .bg(LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(label).text_sm()),
        )
        .child(
            svg(ImageSrc::svg_markup(SIDEBAR_ICON))
                .w(px(15.0))
                .h(px(15.0)),
        );
    if on_dark {
        btn = btn
            .app_class(SIDEBAR_PRESSABLE)
            .text_color(SIDEBAR_SECONDARY)
            .hover(|style| style.bg(SIDEBAR_HOVER).text_color(SIDEBAR_FOREGROUND));
    } else {
        btn = btn
            .app_class(PRESSABLE)
            .border_1()
            .border_color(WORKSPACE_BORDER)
            .bg(LIBRARY_SURFACE)
            .text_color(|| theme().muted_foreground);
    }
    btn
}

pub(super) fn preset_trash(name: String, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(SIDEBAR_PRESSABLE)
        .hover(|style| {
            style
                .bg(SIDEBAR_FOREGROUND.opacity(0.12))
                .text_color(SIDEBAR_FOREGROUND)
        })
        .accessibility_label(format!("Delete preset {name}"))
        .w_6()
        .h_6()
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .rounded_sm()
        .text_color(SIDEBAR_SECONDARY)
        .opacity(0.0)
        .group_hover(|style| style.opacity(1.0))
        .group_focus_within(|style| style.opacity(1.0))
        .focus(|style| style.opacity(1.0))
        .on_press(on_press)
        .child(
            svg(ImageSrc::svg_markup(TRASH_ICON))
                .w(px(14.0))
                .h(px(14.0)),
        )
}
