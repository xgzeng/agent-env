//! Shared reusable desktop UI primitives and form controls.

use agent_env::ResourceKind;
use agent_env::mcp::McpTransportType;
use agent_env::mcp::health::{Availability, HealthEntry};
use nsh_base::{SelectEntry, SelectItem, button, input, select, switch, theme, tooltip};
use nsh_core::prelude::*;

use super::icons::{
    appearance_icon, back_chevron, check_icon, chevron_down_icon, chevrons_up_down_icon,
    import_icon, palette_icon, plus_icon, search_icon, server_actions_icon, sidebar_toggle_button,
    transport_svg, trash_icon, wrench_icon,
};
use super::themes::{APPEARANCES, ThemePreference, ThemePreset, appearance_label};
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
        .bg(popover_surface)
        .text_color(popover_foreground)
        .border_1()
        .border_color(border)
        .px_2()
        .py_1()
        .child(text(label.into()).text_sm().text_color(popover_foreground))
}

/// Full-width status/alert banner with semantic background and foreground colors.
pub(crate) fn alert_banner(bg: ThemeColor, fg: ThemeColor, message: impl Into<String>) -> View {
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
        .border_color(border)
        .bg(card_surface)
        .child(
            text(title.to_uppercase())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_foreground),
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
    bg: ThemeColor,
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
        .border_color(border)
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
    bg: ThemeColor,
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
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px_3()
                .h(px(34.0))
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(bg)
                .child(
                    text(trigger_text)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    view()
                        .flex_shrink_0()
                        .text_color(muted_foreground)
                        .child(chevron_down_icon(13.0)),
                ),
        )
        .popup_style(move |s| {
            let s = s
                .p_1()
                .rounded_md()
                .bg(popover_surface)
                .text_color(popover_foreground)
                .shadow_md();
            if bordered_popup {
                s.border_1().border_color(border)
            } else {
                s
            }
        })
        .render_item(|entry: &SelectEntry| view().px_2().py_1().child(text(entry.title.clone())))
        .item_class("rounded-md focus:bg-accent selected:font-medium")
}

/// Secondary bordered toolbar/footer button.
pub(crate) fn secondary_button(
    label: impl Into<String>,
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
        .border_color(border)
        .bg(card_surface)
        .on_press(on_press)
        .child(
            text(label.into())
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM),
        )
}

/// Primary accent button (e.g., Save).
pub(crate) fn primary_button(
    label: impl Into<String>,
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
        .bg(primary)
        .text_color(primary_foreground)
        .when(disabled, |b| b.opacity(0.5))
        .on_press(on_press)
        .child(
            text(label.into())
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

/// Primary destructive confirmation button (e.g., Delete, Overwrite local edits, Disable 1 server).
pub(crate) fn destructive_button(
    label: impl Into<String>,
    disabled: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .disabled(disabled)
        .h(px(34.0))
        .px(px(16.0))
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(destructive)
        .text_color(|| {
            let t = theme();
            t.color("destructive-foreground")
                .unwrap_or(t.primary_foreground)
        })
        .when(disabled, |b| b.opacity(0.5))
        .on_press(on_press)
        .child(
            text(label.into())
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

/// Secondary destructive button placed beside a primary Save action (e.g., Discard).
pub(crate) fn destructive_secondary_button(
    label: impl Into<String>,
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
        .border_color(destructive)
        .bg(error_surface)
        .text_color(destructive)
        .on_press(on_press)
        .child(
            text(label.into())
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
        // Keep card borders and padding out of the row's flex calculation.
        for column in 0..2 {
            let slot = view().flex_1().min_w_0();
            row = row.child(match pair.get(column) {
                Some(item) => slot.child(render(item)),
                None => slot,
            });
        }
        grid = grid.child(row);
    }
    grid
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
        .border_color(warning_border)
        .bg(warning_badge_surface)
        .text_color(warning_foreground)
        .on_press(on_press)
        .child(wrench_icon(icon_size))
        .child(
            text(label)
                .text_size(px(font_size))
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
        .border_color(border)
        .text_color(muted_foreground)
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
        .bg(move || {
            if active {
                sidebar_primary()
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
}

pub(crate) fn sidebar_section_title(title: &str) -> impl IntoElement {
    text(title.to_uppercase())
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(sidebar_muted_foreground)
}

pub(crate) fn sidebar_add_button(
    label: &'static str,
    reference: Option<ElementRef>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut btn = button()
        .app_class(SIDEBAR_PRESSABLE)
        .hover(|style| style.bg(sidebar_selected))
        .accessibility_label(label)
        .w_6()
        .h_6()
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .rounded_sm()
        .bg(sidebar_hover)
        .text_color(sidebar_foreground)
        .on_press(on_press)
        .tooltip(styled_tooltip(label))
        .child(plus_icon(14.0));
    if let Some(reference) = reference {
        btn = btn.element_ref(&reference);
    }
    btn
}

/// Hover-revealed trash button inside a grouped sidebar row (recent projects).
pub(crate) fn sidebar_trash_button(
    accessibility_label: String,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let btn = button()
        .focusable(false)
        .tooltip(styled_tooltip("Remove from recents"))
        .app_class(SIDEBAR_PRESSABLE)
        .hover(|style| {
            style
                .bg(|| sidebar_foreground().opacity(0.12))
                .text_color(sidebar_foreground)
        })
        .active(|s| s.opacity(0.75))
        .accessibility_label(accessibility_label)
        .w_6()
        .h_6()
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .rounded_sm()
        .text_color(sidebar_muted_foreground)
        .on_press(on_press)
        .child(trash_icon(14.0));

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
        .when(!enabled, |t| t.text_color(muted_foreground))
}

pub(crate) fn library_kind_badge(kind: ResourceKind, enabled: bool) -> impl IntoElement {
    let (short, full, bg, fg): (&str, &str, ThemeColor, ThemeColor) = match (kind, enabled) {
        (ResourceKind::Preset, true) => {
            ("P", "Preset", preset_badge_surface, preset_badge_foreground)
        }
        (ResourceKind::Skill, true) => ("S", "Skill", success_surface, success_foreground),
        (ResourceKind::McpServer, true) => ("M", "MCP server", stdio_surface, mcp_server_enabled),
        (ResourceKind::Preset, false) => ("P", "Preset", muted_surface, muted_foreground),
        (ResourceKind::Skill, false) => ("S", "Skill", muted_surface, muted_foreground),
        (ResourceKind::McpServer, false) => ("M", "MCP server", muted_surface, muted_foreground),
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
                primary()
            } else {
                muted_foreground()
            }
        })
        .bg(move || {
            if checked {
                primary()
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .text_color(primary_foreground)
        .when(checked, |v| v.child(check_icon(11.0)))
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
        .app_class(
            "disabled:opacity-50 hover:opacity-90 focus-visible:opacity-100 active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring",
        )
        .w_14()
        .h_7()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_full()
        .track_class("w-9 rounded-full p-0.5 transition-colors")
        .track_style(|s| s.bg(switch_off).checked(|s| s.bg(primary)))
        .thumb_class("size-4 rounded-full bg-card transition-transform checked:translate-x-4")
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

    let mut control = view()
        .min_w_0()
        .h_9()
        .px_3()
        .gap_2()
        .flex_row()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(card_surface);
    if let Some(transport) = leading_icon {
        control = control.child(transport_svg(transport, 14.0));
    } else {
        control = control.child(text("$").text_color(muted_foreground));
    }
    view()
        .gap_1()
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM),
        )
        .child(control.child(field.bg(AdaptiveColor::TRANSPARENT)))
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
        .hover(|style| style.border_color(border))
        .focus(|style| style.border_color(primary).bg(card_surface));
    if title {
        field = field
            .h(px(34.0))
            .text_size(px(22.0))
            .font_weight(FontWeight::SEMIBOLD);
    } else {
        field = field
            .h(px(26.0))
            .text_size(px(13.0))
            .text_color(muted_foreground);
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
        .border_color(border)
        .bg(terminal_surface)
        .child(
            text("$")
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(terminal_prompt),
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
                .text_color(terminal_foreground)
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
        .border_color(border)
        .bg(move || {
            if is_new_row {
                row_enabled_surface()
            } else {
                card_surface()
            }
        })
        .text_size(px(12.5))
        .focus(|style| style.border_color(primary).bg(card_surface))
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
                .border_color(border)
                .bg(popover_surface)
                .text_color(popover_foreground)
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
                .child(server_actions_icon(16.0)),
        )
        .child(action_menu_item("Edit", false, edit))
        .child(action_menu_item("Inspect", false, inspect))
        .child(action_menu_item("Check", false, check))
        .child(action_menu_item("Delete", true, delete))
}

pub(crate) fn preset_actions(
    name: &str,
    disabled: bool,
    sidebar: Option<Signal<bool>>,
    edit: impl Fn() + 'static,
    delete: impl Fn() + 'static,
) -> impl IntoElement {
    let menu = nsh_base::menu();
    let (label, menu) = if let Some(open) = sidebar {
        let menu = menu.open(move || Some(open.get())).on_open_change(
            move |event: &nsh_base::MenuEvent| {
                if let nsh_base::MenuEvent::OpenChange(next, _) = event {
                    open.set(*next);
                }
            },
        );
        (format!("Actions for preset {name}"), menu)
    } else {
        (format!("Actions for {name}"), menu)
    };
    menu.align(nsh_core::overlay::Align::End)
        .margin(px(8.0))
        .offset(px(4.0))
        .popup_style(|style| {
            style
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(popover_surface)
                .text_color(popover_foreground)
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
                .child(server_actions_icon(16.0)),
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
                primary()
            } else {
                muted_surface()
            }
        })
        .text_color(move || {
            if ready.get() {
                primary_foreground()
            } else {
                muted_foreground()
            }
        })
        .opacity(move || if ready.get() { 1.0 } else { 0.6_f32 })
        .w_8()
        .h(px(34.0))
        .rounded_md()
        .items_center()
        .justify_center()
        .tooltip(styled_tooltip("Add mapping"))
        .on_press(add)
        .child(plus_icon(15.0))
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
        .child(trash_icon(15.0))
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

fn breadcrumb_back_button(
    accessibility_label: &'static str,
    on_back: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id("breadcrumb-back")
        .app_class(PRESSABLE)
        .accessibility_label(accessibility_label)
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.0))
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(card_surface)
        .text_color(primary)
        .on_press(on_back)
        .child(back_chevron())
        .child(
            text("Back")
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM),
        )
}

fn breadcrumb_bar(ui: &crate::Ui, section: &str) -> View {
    breadcrumb_prefix(ui)
        .child(
            text(section.to_owned())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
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
        text(section.to_owned())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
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
        .child(breadcrumb_back_button(parent_accessibility_label, on_back))
        .child(
            text(parent.to_owned())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().muted_foreground)
                .truncate(),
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
    breadcrumb_prefix(ui)
        .child(breadcrumb_back_button(parent_accessibility_label, on_back))
        .child(
            text(section.to_owned())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text("/")
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(parent.into())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().muted_foreground)
                .truncate(),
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

pub(crate) fn pill_badge(label: impl Into<String>, bg: ThemeColor, fg: ThemeColor) -> View {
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
    let (label, bg, fg): (&str, ThemeColor, ThemeColor) = match entry.availability() {
        Availability::Checking => ("Checking…", info_surface, info_foreground),
        Availability::Available => ("Available", success_surface, success_foreground),
        Availability::Unavailable => ("Unavailable", error_surface, destructive),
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
        .border_color(move || {
            if active {
                chip_active_surface()
            } else {
                border()
            }
        })
        .bg(move || {
            if active {
                chip_active_surface()
            } else {
                card_surface()
            }
        })
        .text_color(move || {
            if active {
                chip_active_foreground()
            } else {
                muted_foreground()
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

fn menu_section_label(title: &'static str) -> impl IntoElement {
    view().px_2().py_1().child(
        text(title)
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(muted_foreground),
    )
}

fn theme_radio_item(
    label: String,
    swatch: AdaptiveColor,
    checked: impl Fn() -> bool + Copy + 'static,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    nsh_base::menu_item()
        .role(Some(AccessibilityRole::MenuItemRadio))
        .checked(move || Some(checked()))
        .app_class(PRESSABLE)
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .py(px(5.0))
        .rounded_sm()
        .on_select(on_select)
        .child(
            view()
                .w(px(10.0))
                .h(px(10.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(swatch)
                .border_1()
                .border_color(border),
        )
        .child(
            text(label)
                .flex_1()
                .truncate()
                .text_sm()
                .text_color(popover_foreground),
        )
        .child(
            view()
                .w(px(14.0))
                .h(px(14.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .text_color(primary)
                .opacity(move || if checked() { 1.0 } else { 0.0_f32 })
                .child(check_icon(13.0)),
        )
}

/// Sidebar footer trigger and popover menu for switching theme presets, custom `theme.json`,
/// and Light/Dark/System appearance at runtime.
pub(crate) fn theme_switcher(
    pref: Signal<ThemePreference>,
    on_select_preset: impl Fn(ThemePreset) + Clone + 'static,
    on_select_custom: impl Fn() + 'static,
    on_load_custom: impl Fn() + 'static,
    on_select_appearance: impl Fn(nsh_core::platform::Appearance) + Clone + 'static,
) -> impl IntoElement {
    let trigger = button()
        .test_id("theme-switcher")
        .accessibility_label("Theme and appearance")
        .app_class(SIDEBAR_PRESSABLE)
        .h_8()
        .px_2()
        .rounded_md()
        .flex_row()
        .items_center()
        .gap_2()
        .bg(sidebar_surface)
        .hover(|style| style.bg(sidebar_hover))
        .text_color(sidebar_foreground)
        .child(
            view()
                .flex_shrink_0()
                .text_color(sidebar_muted_foreground)
                .child(palette_icon(14.0)),
        )
        .child(
            text(move || pref.with(|p| p.theme_label().to_owned()))
                .flex_1()
                .truncate()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM),
        )
        .child(
            text(move || pref.with(|p| p.appearance_label()))
                .text_xs()
                .text_color(sidebar_muted_foreground),
        )
        .child(
            view()
                .flex_shrink_0()
                .text_color(sidebar_muted_foreground)
                .child(chevrons_up_down_icon(13.0)),
        );

    let mut menu = nsh_base::menu()
        .placement(nsh_core::overlay::Placement::Top)
        .align(nsh_core::overlay::Align::Start)
        .offset(px(6.0))
        .margin(px(8.0))
        .popup_style(|style| {
            style
                .min_w(px(210.0))
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(popover_surface)
                .text_color(popover_foreground)
                .shadow_md()
        })
        .trigger(trigger)
        .child(menu_section_label("THEME"));

    for preset in ThemePreset::ALL {
        let select = on_select_preset.clone();
        menu = menu.child(theme_radio_item(
            preset.label().to_owned(),
            preset.preview_primary(),
            move || pref.with(|p| p.is_preset_active(preset)),
            move || select(preset),
        ));
    }

    if let Some(custom) = pref.with_untracked(|p| p.custom.clone()) {
        let swatch = custom.preview_primary().unwrap_or_else(primary);
        menu = menu.child(theme_radio_item(
            custom.name,
            swatch,
            move || pref.with(|p| p.is_custom_active()),
            on_select_custom,
        ));
    }

    menu = menu
        .child(
            nsh_base::menu_item()
                .app_class(PRESSABLE)
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(5.0))
                .rounded_sm()
                .on_select(on_load_custom)
                .child(
                    view()
                        .flex_shrink_0()
                        .text_color(muted_foreground)
                        .child(import_icon(13.0)),
                )
                .child(
                    text("Load theme.json…")
                        .text_sm()
                        .text_color(popover_foreground),
                ),
        )
        .child(nsh_base::menu_separator().h(px(1.0)).my_1().bg(divider))
        .child(menu_section_label("APPEARANCE"));

    for appearance in APPEARANCES {
        let select = on_select_appearance.clone();
        menu = menu.child(
            nsh_base::menu_item()
                .role(Some(AccessibilityRole::MenuItemRadio))
                .checked(move || Some(pref.with(|p| p.appearance == appearance)))
                .app_class(PRESSABLE)
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(5.0))
                .rounded_sm()
                .on_select(move || select(appearance))
                .child(
                    view()
                        .flex_shrink_0()
                        .text_color(muted_foreground)
                        .child(appearance_icon(appearance, 13.0)),
                )
                .child(
                    text(appearance_label(appearance))
                        .flex_1()
                        .text_sm()
                        .text_color(popover_foreground),
                )
                .child(
                    view()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .text_color(primary)
                        .opacity(move || {
                            if pref.with(|p| p.appearance == appearance) {
                                1.0
                            } else {
                                0.0_f32
                            }
                        })
                        .child(check_icon(13.0)),
                ),
        );
    }

    menu
}
