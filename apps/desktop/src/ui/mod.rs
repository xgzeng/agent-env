//! Shared styling, icons, and reusable UI primitives for workspace controls.

mod icons;
mod primitives;
mod themes;
mod tokens;

pub(crate) use icons::{
    agent_badge, agent_toggle, import_icon, inspect_icon, library_disclosure, mapping_arrow,
    plus_icon, preset_header_tile, preset_tile, project_mark, refresh_icon, resource_type_icon,
    sidebar_toggle_button, skill_tile, transport_badge, transport_svg, transport_tile,
    warning_icon,
};
pub(crate) use primitives::{
    add_mapping, alert_banner, availability_badge, breadcrumb, breadcrumb_back, breadcrumb_root,
    breadcrumb_subpage, command_input, destructive_button, destructive_secondary_button,
    enable_switch, filter_chip, filter_select, info_hint, inline_header_input, inline_row_field,
    kv_custom_row, kv_row, library_item_title, library_kind_badge, mapping_input, markdown_view,
    pill_badge, plural, preset_actions, primary_button, remove_mapping, repair_button,
    search_input, secondary_button, section_card, selection_mark, server_actions,
    sidebar_add_button, sidebar_indicator, sidebar_section_title, sidebar_trash_button,
    styled_tooltip, theme_switcher, two_col_grid,
};
pub(crate) use themes::{CustomTheme, ThemePreference, ThemePreset, ThemeSelection};
pub(crate) use tokens::{
    PRESSABLE, SIDEBAR_PRESSABLE, ThemeColor, border, card_surface, danger_border,
    danger_foreground, destructive, divider, error_surface, http_foreground, http_surface,
    info_foreground, info_surface, muted_foreground, muted_surface, preset_badge_foreground,
    preset_badge_surface, preset_disabled_surface, primary, primary_foreground,
    row_enabled_surface, secondary_surface, sidebar_border, sidebar_foreground, sidebar_hover,
    sidebar_muted_foreground, sidebar_selected, sidebar_surface, stdio_foreground, stdio_surface,
    success_foreground, success_surface, terminal_foreground, terminal_surface, transparent,
    warning_badge_surface, warning_border, warning_foreground, warning_surface, workspace_surface,
};
