//! Project detail router and card-based Project MCP Server detail view.

use agent_env::ResourceKind;
use agent_env::mcp::health::{Availability, HealthEntry, HealthMonitor};
use agent_env::mcp::{Connection, McpServer};
use agent_env::project::items::{ProjectItem, ProjectItems};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::registry::{self, server_summary};
use crate::{Destination, Project, Ui, folder_name, mcp_inspector, ui};

const META_LABEL_WIDTH: f32 = 136.0;

#[derive(Clone)]
pub(crate) enum Detail {
    Item(ResourceKind, String),
}

fn preset_pill(
    ui: &Ui,
    preset_id: Option<String>,
    preset_name: String,
) -> impl IntoElement + use<> {
    if let Some(id) = preset_id {
        let open_ui = ui.clone();
        button()
            .app_class(ui::PRESSABLE)
            .px_2()
            .py(px(2.0))
            .rounded_md()
            .bg(ui::PRESET_SURFACE)
            .accessibility_label(format!("Open preset {preset_name}"))
            .on_press(move || {
                open_ui.edit(|w| w.request(Destination::Preset(id.clone())));
            })
            .child(
                text(preset_name)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ui::STDIO_FOREGROUND),
            )
            .into_element()
    } else {
        view()
            .px_2()
            .py(px(2.0))
            .rounded_md()
            .bg(ui::PRESET_SURFACE)
            .child(
                text(preset_name)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ui::STDIO_FOREGROUND),
            )
            .into_element()
    }
}

fn project_mcp_status_card(
    ui: &Ui,
    p: &Project,
    rows: &ProjectItems,
    id: &str,
    row: &ProjectItem,
    status_text: String,
) -> impl IntoElement + use<> {
    let mut card =
        ui::section_card("Project").child(ui::kv_row("Status", META_LABEL_WIDTH, status_text));

    let enabled_presets: Vec<(Option<String>, String)> = rows
        .get(&ResourceKind::Preset)
        .into_iter()
        .flatten()
        .filter(|(_, r)| {
            r.selection.enabled
                && r.preset
                    .as_ref()
                    .is_some_and(|preset| preset.contains_member(ResourceKind::McpServer, id))
        })
        .map(|(_, r)| {
            (
                r.preset.as_ref().and_then(|p| p.registry_id.clone()),
                r.label.clone(),
            )
        })
        .collect();

    let selection_label = if row.selection.disabled {
        "Disabled by project override"
    } else if row.selection.direct && !enabled_presets.is_empty() {
        "Selected directly and via presets"
    } else if row.selection.direct {
        "Selected directly"
    } else if !enabled_presets.is_empty() {
        "Enabled via presets"
    } else if !row.selection.enabled {
        "Unselected in this project"
    } else {
        "Enabled"
    };
    card = card.child(ui::kv_row(
        "Selection",
        META_LABEL_WIDTH,
        selection_label.to_owned(),
    ));

    if !enabled_presets.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for (preset_id, preset_name) in enabled_presets {
            pills = pills.child(preset_pill(ui, preset_id, preset_name));
        }
        card = card.child(ui::kv_custom_row(
            "Enabled presets",
            META_LABEL_WIDTH,
            false,
            pills,
        ));
    }

    if row.targets.is_empty() {
        let target_note = if row.selection.enabled {
            "No eligible target"
        } else {
            "None"
        };
        card = card.child(ui::kv_row(
            "Targets",
            META_LABEL_WIDTH,
            target_note.to_owned(),
        ));
    } else {
        let mut targets_col = view().gap_2();
        let entry_key = p.definitions().map_or(id, |reg| reg.server_key(id));
        for (agent_key, status) in &row.targets {
            let file = p
                .mcp_plan()
                .and_then(|plan| plan.files.iter().find(|f| f.agent == *agent_key));
            let display_name = agent_env::agent::display_name(agent_key);
            let reason = file
                .and_then(|f| f.statuses.get(entry_key))
                .map(|s| s.label())
                .unwrap_or_else(|| status.label());
            let mut target_row = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(ui::agent_badge(agent_key, display_name))
                .child(
                    text(reason.to_owned())
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                );
            if let Some(file) = file {
                for action in file.actions.iter().filter(|a| a.server == entry_key) {
                    target_row = target_row.child(ui::pill_badge(
                        action.kind.to_string(),
                        ui::PENDING_SURFACE,
                        ui::PENDING_FOREGROUND,
                    ));
                }
            }
            targets_col = targets_col.child(target_row);
        }
        card = card.child(ui::kv_custom_row(
            "Targets",
            META_LABEL_WIDTH,
            true,
            targets_col,
        ));
    }

    card
}

fn server_definition_card(
    ui: &Ui,
    id: &str,
    server: &McpServer,
    health: Option<&HealthEntry>,
) -> impl IntoElement + use<> {
    let mut card = ui::section_card("Server");
    let checking = health.is_some_and(|entry| entry.availability() == Availability::Checking);
    let check_ui = ui.clone();
    let check_id = id.to_owned();
    let check_server = server.clone();
    let check_button = button()
        .app_class(ui::PRESSABLE)
        .test_id("project-mcp-recheck")
        .disabled(checking)
        .h(px(28.0))
        .px(px(10.0))
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .rounded_md()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::WORKSPACE_SURFACE)
        .on_press(move || {
            check_ui.edit(|w| {
                w.health.force_check([(check_id.as_str(), &check_server)]);
            });
        })
        .child(ui::refresh_icon(12.0))
        .child(
            text(if checking {
                "Checking…"
            } else if health.is_some() {
                "Recheck"
            } else {
                "Check"
            })
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM),
        );

    let availability_content =
        if let Some(entry) = health {
            let mut row =
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(ui::availability_badge(
                        entry,
                        Some("project-mcp-detail-availability"),
                    ));
            if !entry.checking {
                let is_unavailable = entry.availability() == Availability::Unavailable;
                row = row.child(text(entry.summary_line()).text_size(px(12.5)).text_color(
                    move || {
                        if is_unavailable {
                            ui::ERROR_FOREGROUND
                        } else {
                            theme().muted_foreground
                        }
                    },
                ));
            }
            row.child(check_button).into_element()
        } else {
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    text("Not checked")
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(check_button)
                .into_element()
        };

    card = card.child(ui::kv_custom_row(
        "Availability",
        META_LABEL_WIDTH,
        false,
        availability_content,
    ));

    match &server.connection {
        Connection::Stdio { env, .. } => {
            card = card
                .child(ui::kv_row("Transport", META_LABEL_WIDTH, "Stdio".into()))
                .child(ui::kv_row(
                    "Command",
                    META_LABEL_WIDTH,
                    server_summary(server),
                ));
            if !env.is_empty() {
                let mut rows_col = view().gap_1();
                for (target, source) in env {
                    rows_col = rows_col.child(
                        text(format!("{target} ← ${source}"))
                            .text_size(px(12.5))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                card = card.child(ui::kv_custom_row(
                    "Environment",
                    META_LABEL_WIDTH,
                    true,
                    rows_col,
                ));
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            card = card
                .child(ui::kv_row(
                    "Transport",
                    META_LABEL_WIDTH,
                    "Streamable HTTP".into(),
                ))
                .child(ui::kv_row("Endpoint", META_LABEL_WIDTH, url.clone()));
            if let Some(var) = bearer_token_env_var {
                card = card.child(ui::kv_row(
                    "Bearer token",
                    META_LABEL_WIDTH,
                    format!("${var}"),
                ));
            }
            if !header_env.is_empty() {
                let mut rows_col = view().gap_1();
                for (header, source) in header_env {
                    rows_col = rows_col.child(
                        text(format!("{header}: ${source}"))
                            .text_size(px(12.5))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                card = card.child(ui::kv_custom_row(
                    "Headers",
                    META_LABEL_WIDTH,
                    true,
                    rows_col,
                ));
            }
        }
    }
    card
}

fn project_mcp_page(
    ui: &Ui,
    p: &Project,
    rows: &ProjectItems,
    id: &str,
    health: &HealthMonitor,
) -> impl IntoElement + use<> {
    let row = rows
        .get(&ResourceKind::McpServer)
        .and_then(|group| group.get(id));
    let label = p.mcp_label(ResourceKind::McpServer, id).to_owned();
    let back = ui.clone();
    let mut body =
        view()
            .px(px(28.0))
            .py_5()
            .gap(px(14.0))
            .min_w_0()
            .child(ui::breadcrumb_subpage(
                ui,
                "Projects",
                folder_name(p.root()),
                "Back to project",
                move || back.edit(|w| w.set_detail(None)),
                label.clone(),
            ));

    let Some(row) = row else {
        body = body
            .child(
                text(label)
                    .text_size(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text("Item is no longer in the Library.")
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
            );
        return scroll().flex_1().child(body);
    };

    let server = p.definitions().and_then(|r| r.mcp_servers.get(id));
    let status_text = row.status(ResourceKind::McpServer, rows);
    let needs_warning = row.repair
        || row.registry_unavailable
        || !row.defined
        || (row.selection.enabled && row.targets.is_empty());
    let (badge_bg, badge_fg) = if needs_warning {
        (ui::WARNING_BADGE_SURFACE, ui::WARNING_FOREGROUND)
    } else if row.selection.enabled {
        (ui::SUCCESS_SURFACE, ui::SUCCESS_FOREGROUND)
    } else {
        (ui::MUTED_TILE_SURFACE, ui::MUTED_TILE_FOREGROUND)
    };

    let description = row
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or("No description")
        .to_owned();

    let can_repair = row.repair && row.can_sync();
    let mut trailing = view().flex_row().items_center().gap_2().flex_shrink_0();
    if can_repair {
        let detail = p
            .repair_detail(ResourceKind::McpServer, id, rows)
            .unwrap_or_else(|| status_text.clone());
        let repair_ui = ui.clone();
        let repair_id = id.to_owned();
        trailing = trailing.child(ui::repair_button(
            &format!("project-mcp-detail/{id}/repair"),
            ui::repair_button_label(&status_text),
            format!("Repair {label}"),
            detail,
            false,
            move || repair_ui.repair_item(ResourceKind::McpServer, repair_id.clone()),
        ));
    } else {
        trailing = trailing.child(ui::pill_badge(status_text.clone(), badge_bg, badge_fg));
    }

    if let Some(srv) = server {
        let inspect_ui = ui.clone();
        let inspect_root = p.root().to_owned();
        let inspect_id = id.to_owned();
        let inspect_name = label.clone();
        let inspect_server = srv.clone();
        trailing = trailing.child(
            button()
                .app_class(ui::PRESSABLE)
                .h(px(34.0))
                .px(px(14.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .text_color(ui::STDIO_FOREGROUND)
                .on_press(move || {
                    mcp_inspector::open(
                        &inspect_ui,
                        mcp_inspector::Origin::Project {
                            root: inspect_root.clone(),
                        },
                        Some(inspect_id.clone()),
                        inspect_name.clone(),
                        inspect_server.clone(),
                    );
                })
                .child(ui::inspect_icon(14.0))
                .child(
                    text("Inspect server")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        );

        let edit_ui = ui.clone();
        let edit_id = id.to_owned();
        trailing = trailing.child(ui::secondary_button("Edit server", move || {
            edit_ui.edit(|w| {
                w.request(Destination::Registry(registry::Page::Server(
                    edit_id.clone(),
                )))
            });
        }));
    }

    if row.editable {
        let toggle_ui = ui.clone();
        let toggle_id = id.to_owned();
        trailing = trailing.child(ui::enable_switch(
            &format!("project-mcp-detail/{id}"),
            format!("Enable {label}"),
            row.selection.enabled,
            move |value| {
                toggle_ui.set_item_enabled(ResourceKind::McpServer, toggle_id.clone(), *value);
            },
        ));
    }

    let tile = match server {
        Some(srv) => ui::transport_tile(
            srv.connection.transport(),
            40.0,
            20.0,
            row.selection.enabled,
        )
        .into_element(),
        None => view()
            .w_10()
            .h_10()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded_lg()
            .bg(ui::MUTED_TILE_SURFACE)
            .child(
                text("M")
                    .text_size(px(16.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(ui::MUTED_TILE_FOREGROUND),
            )
            .into_element(),
    };

    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(tile)
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(label)
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    text(description)
                        .text_size(px(13.0))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(trailing);

    body = body
        .child(header)
        .child(project_mcp_status_card(ui, p, rows, id, row, status_text));

    if let Some(srv) = server {
        let entry = health.get(id, &srv.connection);
        body = body.child(server_definition_card(ui, id, srv, entry));
    }

    scroll().flex_1().child(body)
}

pub(crate) fn page(
    ui: &Ui,
    p: &Project,
    detail: &Detail,
    health: &HealthMonitor,
) -> impl IntoElement + use<> {
    let rows = p.items();
    let Detail::Item(kind, id) = detail;
    match kind {
        ResourceKind::Skill => crate::skills::project_skill_page(ui, p, &rows, id).into_element(),
        ResourceKind::Preset => {
            crate::presets::project_preset_page(ui, p, &rows, id).into_element()
        }
        ResourceKind::McpServer => project_mcp_page(ui, p, &rows, id, health).into_element(),
    }
}
