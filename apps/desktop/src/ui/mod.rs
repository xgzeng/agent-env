//! Shared styling, icons, and reusable UI primitives for workspace controls.

mod icons;
mod primitives;
mod tokens;

pub(crate) use icons::{
    agent_badge, agent_toggle, import_icon, inspect_icon, library_disclosure, mapping_arrow,
    plus_icon, preset_header_tile, preset_tile, project_mark, refresh_icon, sidebar_toggle_button,
    skill_tile, transport_badge, transport_svg, transport_tile, warning_icon,
};
pub(crate) use primitives::{
    add_mapping, alert_banner, availability_badge, breadcrumb, breadcrumb_back, breadcrumb_root,
    breadcrumb_subpage, command_input, enable_switch, filter_chip, filter_select, info_hint,
    inline_header_input, inline_row_field, kv_custom_row, kv_row, library_item_title,
    library_kind_badge, library_warning, mapping_input, markdown_view, pill_badge, plural,
    preset_actions, primary_button, remove_mapping, repair_button, repair_button_label,
    search_input, secondary_button, section_card, selection_mark, server_actions,
    sidebar_add_button, sidebar_indicator, sidebar_section_title, sidebar_trash_button,
    styled_tooltip, two_col_grid,
};
pub(crate) use tokens::{
    CARD_DIVIDER, ERROR_FOREGROUND, ERROR_SURFACE, HTTP_FOREGROUND, HTTP_SURFACE, LIBRARY_SURFACE,
    MUTED_TILE_FOREGROUND, MUTED_TILE_SURFACE, PENDING_FOREGROUND, PENDING_SURFACE,
    PRESET_BADGE_FOREGROUND, PRESET_BADGE_SURFACE, PRESET_DISABLED_SURFACE, PRESET_SURFACE,
    PRESSABLE, ROW_ENABLED_SURFACE, SAVE_FOREGROUND, SAVE_SURFACE, SELECTED_PROJECT,
    SIDEBAR_FOREGROUND, SIDEBAR_HOVER, SIDEBAR_PRESSABLE, SIDEBAR_SECONDARY, SIDEBAR_SURFACE,
    STDIO_FOREGROUND, STDIO_SURFACE, SUCCESS_FOREGROUND, SUCCESS_SURFACE, TERMINAL_FOREGROUND,
    TERMINAL_SURFACE, WARNING_BADGE_SURFACE, WARNING_BORDER, WARNING_FOREGROUND, WARNING_SURFACE,
    WORKSPACE_BORDER, WORKSPACE_SURFACE,
};
