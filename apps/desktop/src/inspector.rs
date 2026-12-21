//! Project detail router and card-based Project MCP Server detail view.

use agent_env::ResourceKind;
use agent_env::mcp::health::{Availability, HealthEntry, HealthMonitor};
use agent_env::mcp::{Connection, McpServer};
use agent_env::project::items::{ProjectItem, ProjectItems};
use nsh_base::{button, menu, menu_item, theme};
use nsh_core::prelude::*;

use crate::presentation::{
    ProjectPresentation, ProposedAction, RowIssueSummary, describe_selection_source, issue_chip,
};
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
            .bg(ui::secondary_surface)
            .accessibility_label(format!("Open preset {preset_name}"))
            .on_press(move || {
                open_ui.edit(|w| w.request(Destination::Preset(id.clone())));
            })
            .child(
                text(preset_name)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ui::primary),
            )
            .into_element()
    } else {
        view()
            .px_2()
            .py(px(2.0))
            .rounded_md()
            .bg(ui::secondary_surface)
            .child(
                text(preset_name)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ui::primary),
            )
            .into_element()
    }
}

fn project_mcp_status_card(
    ui: &Ui,
    root: &std::path::Path,
    rows: &ProjectItems,
    id: &str,
    row: &ProjectItem,
    status_text: String,
    summary: Option<&RowIssueSummary>,
) -> impl IntoElement + use<> {
    let mut card =
        ui::section_card("Project").child(ui::kv_row("Status", META_LABEL_WIDTH, status_text));

    if let Some(reasons) = summary.filter(|s| !s.reasons.is_empty()) {
        let mut reasons_col = view().gap_1();
        for reason in &reasons.reasons {
            reasons_col = reasons_col.child(
                text(reason.message.clone())
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
            );
        }
        card = card.child(ui::kv_custom_row(
            "Details",
            META_LABEL_WIDTH,
            true,
            reasons_col,
        ));
    }

    let selection = describe_selection_source(ResourceKind::McpServer, id, row, rows);
    card = card.child(ui::kv_row("Selection", META_LABEL_WIDTH, selection.summary));

    if !selection.deployed_presets.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for (preset_id, preset_name) in selection.deployed_presets {
            pills = pills.child(preset_pill(ui, preset_id, preset_name));
        }
        card = card.child(ui::kv_custom_row(
            "Enabled presets",
            META_LABEL_WIDTH,
            false,
            pills,
        ));
    }

    let targets = summary.map(|s| s.targets.as_slice()).unwrap_or(&[]);
    if targets.is_empty() {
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
        for target in targets {
            let target_row = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(ui::agent_badge(target.agent, target.display_name))
                .child(
                    text(target.diagnosis_and_plan())
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                );
            let mut deployment = view().child(target_row);
            if let Some(relative) =
                agent_env::agent::find(target.agent).and_then(|adapter| adapter.mcp_config_path())
            {
                deployment = deployment.child(crate::paths::row(
                    &format!("{} config path", target.display_name),
                    &root.join(relative),
                    Some(root),
                ));
            }
            targets_col = targets_col.child(deployment);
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

fn env_var_is_set(var_name: &str) -> bool {
    std::env::var_os(var_name).is_some_and(|v| !v.is_empty())
}

fn env_var_status_badge(is_set: bool) -> impl IntoElement + use<> {
    if is_set {
        ui::pill_badge("Set", ui::success_surface, ui::success_foreground)
    } else {
        ui::pill_badge("Unset", ui::warning_badge_surface, ui::warning_foreground)
    }
}

fn server_missing_env_vars(server: &McpServer) -> Vec<String> {
    let mut missing = Vec::new();
    match &server.connection {
        Connection::Stdio { env, .. } => {
            for source in env.values() {
                if !env_var_is_set(source) && !missing.contains(source) {
                    missing.push(source.clone());
                }
            }
        }
        Connection::Http {
            bearer_token_env_var,
            header_env,
            ..
        } => {
            if let Some(var) = bearer_token_env_var
                && !env_var_is_set(var)
            {
                missing.push(var.clone());
            }
            for source in header_env.values() {
                if !env_var_is_set(source) && !missing.contains(source) {
                    missing.push(source.clone());
                }
            }
        }
    }
    missing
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
        .border_color(ui::border)
        .bg(ui::workspace_surface)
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

    let missing_vars = server_missing_env_vars(server);
    if !missing_vars.is_empty() {
        let hint = format!(
            "Unset environment variables ({}). Set them in your shell, then Recheck.",
            missing_vars.join(", ")
        );
        card = card.child(
            view()
                .test_id("project-mcp-env-hint")
                .flex_row()
                .items_start()
                .justify_between()
                .gap_3()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(ui::warning_border)
                .bg(ui::warning_surface)
                .child(
                    text(hint)
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(ui::warning_foreground),
                ),
        );
    }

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
                            ui::danger_foreground()
                        } else {
                            ui::muted_foreground()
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
                    let is_set = env_var_is_set(source);
                    rows_col = rows_col.child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(format!("{target} ← ${source}"))
                                    .text_size(px(12.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(env_var_status_badge(is_set)),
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
                let is_set = env_var_is_set(var);
                card = card.child(ui::kv_custom_row(
                    "Bearer token",
                    META_LABEL_WIDTH,
                    false,
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(format!("${var}"))
                                .text_size(px(12.5))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(env_var_status_badge(is_set)),
                ));
            }
            if !header_env.is_empty() {
                let mut rows_col = view().gap_1();
                for (header, source) in header_env {
                    let is_set = env_var_is_set(source);
                    rows_col = rows_col.child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(format!("{header}: ${source}"))
                                    .text_size(px(12.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(env_var_status_badge(is_set)),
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
                text("This item is no longer in project Resources.")
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
            );
        return scroll().flex_1().child(body);
    };

    let presentation = ProjectPresentation::from_project(p, rows, health);
    let summary = presentation.row(ResourceKind::McpServer, id);
    let server = p.definitions().and_then(|r| r.mcp_servers.get(id));
    let status_text = summary
        .map(|s| s.status_label(row, rows))
        .unwrap_or_else(|| row.status(ResourceKind::McpServer, rows));
    let review_open = signal(false);

    let description = row
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or(if !row.defined && !row.registry_unavailable {
            "Not found in MCP Library"
        } else {
            "No description"
        })
        .to_owned();

    let proposed = summary.and_then(|s| s.proposed_action);
    let mut trailing = view().flex_row().items_center().gap_2().flex_shrink_0();

    if let Some(chip) = summary.and_then(|s| s.primary_chip) {
        let tooltip = summary
            .and_then(RowIssueSummary::combined_reasons)
            .unwrap_or_else(|| chip.label.to_owned());
        trailing = trailing.child(issue_chip(
            Some(&format!("project-mcp-detail/{id}/warning")),
            chip,
            tooltip,
        ));
    } else {
        let (badge_bg, badge_fg): (ui::ThemeColor, ui::ThemeColor) = if row.selection.enabled {
            (ui::success_surface, ui::success_foreground)
        } else {
            (ui::muted_surface, ui::muted_foreground)
        };
        trailing = trailing.child(ui::pill_badge(status_text.clone(), badge_bg, badge_fg));
    }

    match proposed {
        Some(ProposedAction::Repair) => {
            let detail = summary
                .and_then(RowIssueSummary::combined_reasons)
                .unwrap_or_else(|| status_text.clone());
            let repair_ui = ui.clone();
            let repair_id = id.to_owned();
            trailing = trailing.child(ui::repair_button(
                &format!("project-mcp-detail/{id}/repair"),
                ProposedAction::Repair.label().to_owned(),
                format!("Repair {label}"),
                detail,
                false,
                move || repair_ui.repair_item(ResourceKind::McpServer, repair_id.clone()),
            ));
        }
        Some(ProposedAction::Review) => {
            let detail = summary
                .and_then(RowIssueSummary::combined_reasons)
                .unwrap_or_else(|| status_text.clone());
            trailing = trailing.child(ui::repair_button(
                &format!("project-mcp-detail/{id}/review"),
                ProposedAction::Review.label().to_owned(),
                format!("Review {label}"),
                detail,
                false,
                move || review_open.update(|open| *open = !*open),
            ));
        }
        Some(ProposedAction::Disable) => {
            let detail = summary
                .and_then(RowIssueSummary::combined_reasons)
                .unwrap_or_else(|| status_text.clone());
            let disable_ui = ui.clone();
            let disable_id = id.to_owned();
            trailing = trailing.child(ui::repair_button(
                &format!("project-mcp-detail/{id}/repair"),
                ProposedAction::Disable.label().to_owned(),
                format!("Disable {label}"),
                detail,
                false,
                move || {
                    disable_ui.set_item_enabled(ResourceKind::McpServer, disable_id.clone(), false)
                },
            ));
        }
        _ => {}
    }

    // Secondary menu keeps Inspect and Edit accessible without crowding or wrapping the detail header.
    if let Some(srv) = server
        && summary.is_none_or(|s| s.controls.can_inspect || s.controls.can_edit)
    {
        let inspect_ui = ui.clone();
        let inspect_root = p.root().to_owned();
        let inspect_id = id.to_owned();
        let inspect_name = label.clone();
        let inspect_server = srv.clone();
        let edit_ui = ui.clone();
        let edit_id = id.to_owned();
        trailing = trailing.child(
            menu()
                .align(nsh_core::overlay::Align::End)
                .margin(px(8.0))
                .offset(px(4.0))
                .popup_style(|style| {
                    style
                        .p_1()
                        .rounded_md()
                        .border_1()
                        .border_color(ui::border)
                        .bg(ui::card_surface)
                        .shadow_md()
                })
                .trigger(
                    button()
                        .test_id(&format!("project-mcp-detail/{id}/more"))
                        .app_class(ui::PRESSABLE)
                        .accessibility_label(format!("More actions for {label}"))
                        .h(px(34.0))
                        .px(px(10.0))
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .border_1()
                        .border_color(ui::border)
                        .bg(ui::card_surface)
                        .child(
                            text("More")
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM),
                        ),
                )
                .child(
                    menu_item()
                        .app_class(ui::PRESSABLE)
                        .px_3()
                        .py(px(6.0))
                        .rounded_sm()
                        .on_select(move || {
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
                        .child(text("Inspect server").text_size(px(13.0))),
                )
                .child(
                    menu_item()
                        .app_class(ui::PRESSABLE)
                        .px_3()
                        .py(px(6.0))
                        .rounded_sm()
                        .on_select(move || {
                            edit_ui.edit(|w| {
                                w.request(Destination::Registry(registry::Page::Server(
                                    edit_id.clone(),
                                )))
                            });
                        })
                        .child(text("Edit server").text_size(px(13.0))),
                ),
        );
    }

    if summary.map_or(row.editable, |s| s.controls.can_toggle) {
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
            .bg(ui::muted_surface)
            .child(
                text("M")
                    .text_size(px(16.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(ui::muted_foreground),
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

    body = body.child(header);
    if proposed == Some(ProposedAction::Review) {
        let overwrite_ui = ui.clone();
        let overwrite_id = id.to_owned();
        let mcp_diff = crate::review_diff::mcp_change_field_summary(p, id);
        body = body.child(dynamic(move || {
            if !review_open.get() {
                return view().into_element();
            }
            let overwrite_ui = overwrite_ui.clone();
            let overwrite_id = overwrite_id.clone();
            view()
                .test_id("project-mcp-review-bar")
                .gap_3()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(ui::warning_border)
                .bg(ui::warning_surface)
                .child(
                    view()
                        .gap_3()
                        .child(
                            text("Review local changes before applying.")
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ui::warning_foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(ui::secondary_button("Keep local edits", move || {
                                    review_open.set(false);
                                }))
                                .child(ui::destructive_button(
                                    "Overwrite local edits",
                                    false,
                                    move || {
                                        review_open.set(false);
                                        overwrite_ui.repair_item(
                                            ResourceKind::McpServer,
                                            overwrite_id.clone(),
                                        );
                                    },
                                )),
                        ),
                )
                .child(crate::review_diff::render_mcp_diff(&mcp_diff))
                .into_element()
        }));
    }
    body = body.child(project_mcp_status_card(
        ui,
        p.root(),
        rows,
        id,
        row,
        status_text,
        summary,
    ));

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
