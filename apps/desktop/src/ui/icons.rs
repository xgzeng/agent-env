//! SVG icons, transport/skill tiles, and vendor agent marks.

use std::sync::LazyLock;

use agent_env::mcp::McpTransportType;
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_base::{button, checkbox, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use super::primitives::styled_tooltip;
use super::tokens::*;

pub(super) const TRASH_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M3 6h18M19 6v14a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6m3 0V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m-6 4v7m4-7v7"/>
</svg>"#;

pub(super) const WARNING_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M10.3 4.9 2.5 18a2 2 0 0 0 1.7 3h15.6a2 2 0 0 0 1.7-3L13.7 4.9a2 2 0 0 0-3.4 0ZM12 9v4m0 4h.01"/>
</svg>"#;

pub(super) const PLUS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
    <path d="M12 5v14M5 12h14"/>
</svg>"#;

pub(super) const SERVER_ACTIONS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
    <circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/>
</svg>"#;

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

const SKILL_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2Z"/>
</svg>"#;

const SIDEBAR_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>
</svg>"#;

const IMPORT_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/><path d="M12 15V3"/>
</svg>"#;

const REFRESH_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/>
</svg>"#;

pub(super) const WRENCH_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"/>
</svg>"#;

const PALETTE_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M12 22a1 1 0 0 1 0-20 10 9 0 0 1 10 9 5 5 0 0 1-5 5h-2.25a1.75 1.75 0 0 0-1.4 2.8l.3.4a1.75 1.75 0 0 1-1.4 2.8z"/>
    <circle cx="13.5" cy="6.5" r=".5" fill="currentColor"/>
    <circle cx="17.5" cy="10.5" r=".5" fill="currentColor"/>
    <circle cx="6.5" cy="12.5" r=".5" fill="currentColor"/>
    <circle cx="8.5" cy="7.5" r=".5" fill="currentColor"/>
</svg>"#;

const CHECK_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M20 6 9 17l-5-5"/>
</svg>"#;

const CHEVRONS_UP_DOWN_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="m7 15 5 5 5-5"/><path d="m7 9 5-5 5 5"/>
</svg>"#;

const MONITOR_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8M12 17v4"/>
</svg>"#;

const SUN_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2m-7.07-15.07 1.41 1.41m11.32 11.32 1.41 1.41M2 12h2m16 0h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>
</svg>"#;

const MOON_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>
</svg>"#;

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
        .child(
            view()
                .items_start()
                .child(view().w_2().h_1().rounded_sm().bg(primary_foreground))
                .child(view().w_5().h_3().rounded_sm().bg(primary_foreground)),
        )
}

pub(crate) fn library_disclosure(expanded: bool) -> impl IntoElement {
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

pub(crate) fn inspect_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(INSPECT_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(crate) fn transport_svg(transport: McpTransportType, size_px: f32) -> impl IntoElement {
    let icon = match transport {
        McpTransportType::Stdio => STDIO_ICON,
        McpTransportType::Http => HTTP_ICON,
    };
    svg(ImageSrc::svg_markup(icon))
        .w(px(size_px))
        .h(px(size_px))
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
    svg(ImageSrc::svg_markup(PLUS_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(crate) fn import_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(IMPORT_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(crate) fn refresh_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(REFRESH_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(super) fn palette_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(PALETTE_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(super) fn check_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(CHECK_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(super) fn chevrons_up_down_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(CHEVRONS_UP_DOWN_ICON))
        .w(px(size_px))
        .h(px(size_px))
}

pub(super) fn appearance_icon(
    appearance: nsh_core::platform::Appearance,
    size_px: f32,
) -> impl IntoElement {
    let icon = match appearance {
        nsh_core::platform::Appearance::System => MONITOR_ICON,
        nsh_core::platform::Appearance::Light => SUN_ICON,
        nsh_core::platform::Appearance::Dark => MOON_ICON,
    };
    svg(ImageSrc::svg_markup(icon))
        .w(px(size_px))
        .h(px(size_px))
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
        .child(
            svg(ImageSrc::svg_markup(LAYERS_ICON))
                .w(px(icon_px))
                .h(px(icon_px)),
        )
}

pub(crate) fn preset_header_tile() -> impl IntoElement {
    preset_tile(40.0, 20.0, true)
}

pub(super) fn back_chevron() -> impl IntoElement {
    svg(ImageSrc::svg_markup(CHEVRON_LEFT_ICON))
        .w(px(14.0))
        .h(px(14.0))
}

pub(crate) fn mapping_arrow() -> impl IntoElement {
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

pub(crate) fn search_icon() -> impl IntoElement {
    view()
        .flex_shrink_0()
        .text_color(|| theme().muted_foreground)
        .child(
            svg(ImageSrc::svg_markup(SEARCH_ICON))
                .w(px(14.0))
                .h(px(14.0)),
        )
}

pub(crate) fn warning_icon() -> impl IntoElement {
    view().flex_shrink_0().text_color(warning_foreground).child(
        svg(ImageSrc::svg_markup(WARNING_ICON))
            .w(px(15.0))
            .h(px(15.0)),
    )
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
        .child(
            svg(ImageSrc::svg_markup(SKILL_ICON))
                .w(px(icon_px))
                .h(px(icon_px)),
        )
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
        .child(
            svg(ImageSrc::svg_markup(SIDEBAR_ICON))
                .w(px(15.0))
                .h(px(15.0)),
        );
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
