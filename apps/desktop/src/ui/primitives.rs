//! Shared reusable desktop UI primitives and form controls.

use agent_env::ResourceKind;
use agent_env::mcp::McpTransportType;
use agent_env::mcp::health::{Availability, HealthEntry};
use nsh_base::{SelectEntry, SelectItem, button, input, select, switch, theme, tooltip};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use super::icons::{
    PLUS_ICON, SERVER_ACTIONS_ICON, TRASH_ICON, WARNING_ICON, WRENCH_ICON, back_chevron,
    search_icon, sidebar_toggle_button, transport_svg,
};
use super::tokens::*;

/// Formats a count with singular or plural noun (`1 skill` vs `3 skills`).
pub(crate) fn plural(count: usize, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{count} {noun}")
}

/// Standard styled tooltip matching the workspace surface and border.
pub(crate) fn styled_tooltip(label: impl Into<String>) -> impl nsh_core::element::IntoTooltip {
    tooltip()
        .rounded_md()
        .bg(LIBRARY_SURFACE)
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .px_2()
        .py_1()
        .child(text(label.into()).text_sm())
}

/// Full-width status/alert banner with semantic background and foreground colors.
pub(crate) fn alert_banner(
    bg: AdaptiveColor,
    fg: AdaptiveColor,
    message: impl Into<String>,
) -> impl IntoElement {
    view()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(bg)
        .role(AccessibilityRole::Alert)
        .child(
            text(message.into())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg),
        )
}

/// Card container with an uppercase muted section heading.
pub(crate) fn section_card(title: &str) -> View {
    view()
        .p_4()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .bg(LIBRARY_SURFACE)
        .child(
            text(title.to_uppercase())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
}

/// Key-value row with a fixed-width muted label and arbitrary content.
pub(crate) fn kv_custom_row<E: IntoElement>(
    label: &str,
    label_width: f32,
    align_start: bool,
    content: E,
) -> impl IntoElement + use<E> {
    let row = view().flex_row().gap_3();
    let row = if align_start {
        row.items_start()
    } else {
        row.items_center()
    };
    row.child(
        text(label.to_owned())
            .w(px(label_width))
            .flex_shrink_0()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(|| theme().muted_foreground),
    )
    .child(view().flex_1().min_w_0().child(content))
}

/// Key-value row with plain text value.
pub(crate) fn kv_row(label: &str, label_width: f32, value: String) -> impl IntoElement + use<> {
    kv_custom_row(label, label_width, true, text(value).text_size(px(12.5)))
}

/// Bordered search input with leading magnifying glass icon.
pub(crate) fn search_input(
    label: &'static str,
    placeholder: &'static str,
    test_id: Option<&'static str>,
    bg: AdaptiveColor,
    max_width: Option<f32>,
    value: impl Fn() -> String + 'static,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let mut field = input()
        .flex_1()
        .min_w_0()
        .label(label)
        .placeholder(placeholder)
        .bg(AdaptiveColor::TRANSPARENT)
        .text_size(px(13.0))
        .value(value)
        .on_change(on_change);
    if let Some(id) = test_id {
        field = field.test_id(id);
    }
    let mut box_view = view()
        .h(px(34.0))
        .px(px(10.0))
        .flex_row()
        .items_center()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .bg(bg);
    if let Some(max_w) = max_width {
        box_view = box_view.flex_1().max_w(px(max_w));
    } else {
        box_view = box_view.flex_1();
    }
    box_view.child(search_icon()).child(field)
}

/// Dropdown filter select styled for toolbars.
pub(crate) fn filter_select(
    accessibility_label: &'static str,
    items: Vec<SelectItem>,
    bg: AdaptiveColor,
    bordered_popup: bool,
    value: impl Fn() -> Option<SharedString> + 'static,
    trigger_text: impl Fn() -> String + 'static,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    select()
        .accessibility_label(accessibility_label)
        .items(items)
        .value(value)
        .on_change(move |selected: &Option<SharedString>| {
            if let Some(v) = selected {
                on_change(v.as_str());
            }
        })
        .trigger(
            view()
                .px_3()
                .h(px(34.0))
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .bg(bg)
                .child(
                    text(trigger_text)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM),
                ),
        )
        .popup_style(move |s| {
            let s = s.p_1().rounded_md().bg(|| theme().popover).shadow_md();
            if bordered_popup {
                s.border_1().border_color(WORKSPACE_BORDER)
            } else {
                s
            }
        })
        .render_item(|entry: &SelectEntry| view().px_2().py_1().child(text(entry.title.clone())))
        .item_class("rounded-md focus:bg-accent selected:font-medium")
}

/// Secondary bordered toolbar/footer button.
pub(crate) fn secondary_button(
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .h(px(34.0))
        .px(px(14.0))
        .items_center()
        .justify_center()
        .rounded_md()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .bg(LIBRARY_SURFACE)
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM),
        )
}

/// Primary accent button (e.g., Save).
pub(crate) fn primary_button(
    label: &'static str,
    disabled: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .disabled(disabled)
        .h(px(34.0))
        .px(px(18.0))
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(SAVE_SURFACE)
        .text_color(SAVE_FOREGROUND)
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

/// Lays out rendered cards into a 2-column grid, padding an odd last row so cards keep equal width.
pub(crate) fn two_col_grid<T, E: IntoElement>(
    items: &[T],
    render: impl Fn(&T) -> E,
) -> impl IntoElement {
    let mut grid = view().gap_3();
    for pair in items.chunks(2) {
        let mut row = view().flex_row().gap_3();
        for item in pair {
            row = row.child(render(item));
        }
        if pair.len() == 1 {
            row = row.child(view().flex_1().min_w_0());
        }
        grid = grid.child(row);
    }
    grid
}

/// Formats the Repair button label, appending a short state when more specific than "Needs repair".
pub(crate) fn repair_button_label(status: &str) -> String {
    if status.is_empty() || status == "Needs repair" {
        "Repair".to_owned()
    } else {
        format!("Repair({status})")
    }
}

/// Action button for repairing drifted or unapplied project items.
pub(crate) fn repair_button<F: Fn() + 'static>(
    id: &str,
    label: String,
    accessibility_label: String,
    tooltip_text: String,
    compact: bool,
    on_press: F,
) -> impl IntoElement + use<F> {
    let (height, pad_x, icon_size, font_size) = if compact {
        (26.0, 8.0, 12.0, 11.5)
    } else {
        (34.0, 14.0, 14.0, 13.0)
    };
    button()
        .test_id(id)
        .accessibility_label(accessibility_label)
        .tooltip(styled_tooltip(tooltip_text))
        .app_class(PRESSABLE)
        .h(px(height))
        .px(px(pad_x))
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .rounded_md()
        .border_1()
        .border_color(WARNING_BORDER)
        .bg(WARNING_BADGE_SURFACE)
        .text_color(WARNING_FOREGROUND)
        .on_press(on_press)
        .child(
            svg(ImageSrc::svg_markup(WRENCH_ICON))
                .w(px(icon_size))
                .h(px(icon_size)),
        )
        .child(
            text(label)
                .text_size(px(font_size))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

pub(crate) fn library_warning(id: &str, status: String) -> impl IntoElement + use<> {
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
        .tooltip(styled_tooltip(status.clone()))
        .child(svg(ImageSrc::svg_markup(WARNING_ICON)).w_3().h_3())
        .child(
            text(status)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

pub(crate) fn info_hint(tip: &'static str) -> impl IntoElement {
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
        .tooltip(styled_tooltip(tip))
        .child(
            text("?")
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

pub(crate) fn sidebar_indicator(active: bool) -> impl IntoElement {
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

pub(crate) fn sidebar_section_title(title: &str) -> impl IntoElement {
    text(title.to_uppercase())
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(SIDEBAR_SECONDARY)
}

pub(crate) fn sidebar_add_button(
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

/// Hover-revealed trash button inside a grouped sidebar row (recent projects & presets).
pub(crate) fn sidebar_trash_button(
    accessibility_label: String,
    focusable: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut btn = button()
        .app_class(SIDEBAR_PRESSABLE)
        .hover(|style| {
            style
                .bg(SIDEBAR_FOREGROUND.opacity(0.12))
                .text_color(SIDEBAR_FOREGROUND)
        })
        .active(|s| s.opacity(0.75))
        .accessibility_label(accessibility_label)
        .w_6()
        .h_6()
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .rounded_sm()
        .text_color(SIDEBAR_SECONDARY)
        .on_press(on_press)
        .child(
            svg(ImageSrc::svg_markup(TRASH_ICON))
                .w(px(14.0))
                .h(px(14.0)),
        );
    if !focusable {
        btn = btn.focusable(false);
    }
    view()
        .flex_shrink_0()
        .opacity(0.0)
        .group_hover(|s| s.opacity(1.0))
        .group_focus_within(|s| s.opacity(1.0))
        .child(btn)
}

pub(crate) fn library_item_title(name: String, is_preset: bool, enabled: bool) -> impl IntoElement {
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

pub(crate) fn library_kind_badge(kind: ResourceKind, enabled: bool) -> impl IntoElement {
    let (short, full, bg, fg) = match (kind, enabled) {
        (ResourceKind::Preset, true) => {
            ("P", "Preset", PRESET_BADGE_SURFACE, PRESET_BADGE_FOREGROUND)
        }
        (ResourceKind::Skill, true) => ("S", "Skill", SUCCESS_SURFACE, SUCCESS_FOREGROUND),
        (ResourceKind::McpServer, true) => ("M", "MCP server", STDIO_SURFACE, MCP_SERVER_ENABLED),
        (ResourceKind::Preset, false) => ("P", "Preset", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
        (ResourceKind::Skill, false) => ("S", "Skill", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND),
        (ResourceKind::McpServer, false) => {
            ("M", "MCP server", MUTED_TILE_SURFACE, MUTED_TILE_FOREGROUND)
        }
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
        .tooltip(styled_tooltip(full))
        .child(
            text(short)
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(fg),
        )
}

pub(crate) fn selection_mark(checked: bool) -> impl IntoElement {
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

pub(crate) fn enable_switch<F: Fn(&bool) + 'static>(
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

pub(crate) fn inline_row_field(
    label: &'static str,
    value: String,
    placeholder: &'static str,
    leading_icon: Option<McpTransportType>,
    change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    let field = input()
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
            .child(field.bg(AdaptiveColor::TRANSPARENT))
            .into_element()
    } else {
        field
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

pub(crate) fn inline_header_input(
    label: impl Into<String>,
    value: String,
    placeholder: &'static str,
    title: bool,
    change: impl Fn(&str) + 'static,
    blur: impl Fn() + 'static,
    commit: impl Fn() + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    let mut field = input()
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

pub(crate) fn command_input(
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
            input()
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

pub(crate) fn mapping_input(
    label: String,
    value: String,
    placeholder: &'static str,
    is_new_row: bool,
    change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let live_value = signal(value);
    input()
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

fn action_menu_item(
    text_label: &'static str,
    destructive: bool,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    let mut el = nsh_base::menu_item()
        .app_class(PRESSABLE)
        .px_3()
        .py_1()
        .rounded_sm()
        .on_select(on_select)
        .child(text(text_label).text_sm());
    if destructive {
        el = el.destructive(true);
    }
    el
}

pub(crate) fn server_actions(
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
        .child(action_menu_item("Edit", false, edit))
        .child(action_menu_item("Inspect", false, inspect))
        .child(action_menu_item("Check", false, check))
        .child(action_menu_item("Delete", true, delete))
}

pub(crate) fn preset_actions(
    name: &str,
    disabled: bool,
    edit: impl Fn() + 'static,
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
        .child(action_menu_item("Edit", false, edit))
        .child(action_menu_item("Delete", true, delete))
}

pub(crate) fn add_mapping(ready: Signal<bool>, add: impl Fn() + 'static) -> impl IntoElement {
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

pub(crate) fn remove_mapping(index: usize, remove: impl Fn() + 'static) -> impl IntoElement {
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

fn breadcrumb_prefix(ui: &crate::Ui) -> View {
    let mut bar = view().flex_row().items_center().gap(px(6.0));
    if !ui.sidebar_visible.get() {
        let show_ui = ui.clone();
        bar = bar
            .child(sidebar_toggle_button(false, false, move || {
                show_ui.toggle_sidebar();
            }))
            .child(view().w(px(2.0)));
    }
    bar
}

fn breadcrumb_bar(ui: &crate::Ui, section: &str) -> View {
    breadcrumb_prefix(ui)
        .child(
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
}

pub(crate) fn breadcrumb_root(ui: &crate::Ui, section: &str) -> impl IntoElement {
    breadcrumb_prefix(ui).child(
        text(section.to_uppercase())
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground),
    )
}

pub(crate) fn breadcrumb_back(
    ui: &crate::Ui,
    parent: &str,
    parent_accessibility_label: &'static str,
    on_back: impl Fn() + 'static,
    current: impl Into<String>,
) -> impl IntoElement {
    breadcrumb_prefix(ui)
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
                    text(parent.to_owned())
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

pub(crate) fn breadcrumb(
    ui: &crate::Ui,
    section: &str,
    current: impl Into<String>,
) -> impl IntoElement {
    breadcrumb_bar(ui, section).child(
        text(current.into())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .truncate(),
    )
}

pub(crate) fn breadcrumb_subpage(
    ui: &crate::Ui,
    section: &str,
    parent: impl Into<String>,
    parent_accessibility_label: &'static str,
    on_back: impl Fn() + 'static,
    current: impl Into<String>,
) -> impl IntoElement {
    breadcrumb_bar(ui, section)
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

pub(crate) fn pill_badge(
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

pub(crate) fn availability_badge(
    entry: &HealthEntry,
    test_id: Option<&str>,
) -> impl IntoElement + use<> {
    let (label, bg, fg) = match entry.availability() {
        Availability::Checking => ("Checking…", PENDING_SURFACE, PENDING_FOREGROUND),
        Availability::Available => ("Available", SUCCESS_SURFACE, SUCCESS_FOREGROUND),
        Availability::Unavailable => ("Unavailable", ERROR_SURFACE, ERROR_FOREGROUND),
    };
    let detail = entry.summary_line();
    let mut badge = view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .bg(bg)
        .role(AccessibilityRole::Image)
        .label(format!("{label}: {detail}"))
        .tooltip(styled_tooltip(detail))
        .child(view().w(px(6.0)).h(px(6.0)).rounded_full().bg(fg))
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg),
        );
    if let Some(id) = test_id {
        badge = badge.test_id(id);
    }
    badge
}

pub(crate) fn filter_chip(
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

pub(crate) fn markdown_view(markdown: String) -> impl IntoElement {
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
