//! MCP preset editor page and inline metadata auto-commit helpers.

use std::time::Duration;

use agent_env::skills_manager::Catalog;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::editor::{Editor, Page, PresetForm};
use super::library_view::server_summary;
use crate::{Ui, skills, ui};

fn commit_preset_fields(ui: &Ui) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || apply_preset_commit(&ui)
}

fn apply_preset_commit(ui: &Ui) {
    let should_commit = {
        let workspace = ui.workspace.borrow();
        workspace.registry_prompt.is_none()
            && workspace.is_registry()
            && matches!(workspace.registry.page, Page::Preset(_))
            && workspace.registry.dirty()
    };
    if should_commit {
        ui.edit(|workspace| workspace.registry.commit_preset_fields());
    }
}

fn blur_fields(ui: &Ui) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || {
        let ui = ui.clone();
        let revision = ui.revision.get_untracked();
        let text_revision = ui.workspace.borrow().registry_text_revision;
        // Finish click activation before a saved sidebar name can rebuild the pane.
        set_timeout(Duration::from_millis(160), move || {
            if ui.revision.get_untracked() == revision
                && ui.workspace.borrow().registry_text_revision == text_revision
            {
                apply_preset_commit(&ui);
            }
        });
    }
}

pub(super) fn preset_page(
    ui: &Ui,
    editor: &Editor,
    id: &str,
    form: &PresetForm,
    catalog: Option<&Catalog>,
) -> impl IntoElement + use<> {
    let editable = !editor.stale && editor.snapshot.is_some();
    let name_ui = ui.clone();
    let description_ui = ui.clone();
    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::preset_header_tile())
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(ui::inline_header_input(
                    "Name",
                    form.name.clone(),
                    "Preset name",
                    true,
                    move |value| {
                        name_ui.edit_registry_text(|editor| {
                            if let Some(form) = &mut editor.preset_draft {
                                form.name = value.to_owned();
                            }
                        });
                    },
                    blur_fields(ui),
                    commit_preset_fields(ui),
                ))
                .child(ui::inline_header_input(
                    "Description",
                    form.description.clone(),
                    "Add a description",
                    false,
                    move |value| {
                        description_ui.edit_registry_text(|editor| {
                            if let Some(form) = &mut editor.preset_draft {
                                form.description = value.to_owned();
                            }
                        });
                    },
                    blur_fields(ui),
                    commit_preset_fields(ui),
                )),
        );

    let (enabled_count, total_count) = editor
        .registry()
        .and_then(|registry| {
            let preset = registry.presets.get(id)?;
            let enabled = registry
                .servers
                .keys()
                .filter(|server_id| preset.members.contains(*server_id))
                .count();
            Some((enabled, registry.servers.len()))
        })
        .unwrap_or((0, 0));

    let mut members_card = view()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px_4()
                .py(px(14.0))
                .border_b_1()
                .border_color(ui::CARD_DIVIDER)
                .child(
                    text("Members")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    format!("{enabled_count} of {total_count} enabled"),
                    ui::STDIO_SURFACE,
                    ui::STDIO_FOREGROUND,
                ))
                .child(view().flex_1())
                .child(
                    text("Enabled")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if let Some(registry) = editor.registry()
        && let Some(preset) = registry.presets.get(id)
    {
        if registry.servers.is_empty() {
            members_card = members_card.child(
                view().p_4().child(
                    text("Add a server in MCP Library to include it in this preset.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                ),
            );
        }
        let mut servers: Vec<_> = registry.servers.iter().collect();
        servers.sort_by_key(|(_, server)| server.name.as_deref());
        let len = servers.len();
        for (idx, (server_id, server)) in servers.into_iter().enumerate() {
            let name = server.display_name("Unnamed server");
            let enabled = preset.members.contains(server_id);
            let transport = server.connection.transport();
            let event_ui = ui.clone();
            let preset_id = id.to_owned();
            let item_id = server_id.clone();
            let mut row = view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .bg(if enabled {
                    ui::ROW_ENABLED_SURFACE
                } else {
                    ui::LIBRARY_SURFACE
                })
                .when(idx + 1 < len, |r| {
                    r.border_b_1().border_color(ui::CARD_DIVIDER)
                })
                .child(ui::transport_tile(transport, 32.0, 16.0, enabled))
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(name.to_owned())
                                .text_size(px(13.5))
                                .font_weight(if enabled {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .when(!enabled, |t| t.text_color(|| theme().muted_foreground))
                                .truncate(),
                        )
                        .child(
                            text(server_summary(server))
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground)
                                .truncate(),
                        ),
                )
                .child(ui::transport_badge(transport, enabled));
            row = if editable {
                row.child(ui::enable_switch(
                    "preset-member",
                    format!("Enable {name}"),
                    enabled,
                    move |value| {
                        event_ui.edit(|w| w.registry.set_member(&preset_id, &item_id, *value));
                    },
                ))
            } else {
                row.child(text(if enabled { "Enabled" } else { "Disabled" }).text_sm())
            };
            members_card = members_card.child(row);
            if let Some((key, message)) = &editor.member_error
                && key == server_id
            {
                members_card = members_card.child(
                    view()
                        .px_4()
                        .py_2()
                        .child(text(message.clone()).role(AccessibilityRole::Alert)),
                );
            }
        }
    }

    let saved_name = editor
        .registry()
        .and_then(|r| r.presets.get(id))
        .and_then(|p| p.name.as_deref());
    let paired_skill_preset = saved_name
        .and_then(|name| catalog.and_then(|cat| cat.find_preset(name).map(|_| (cat, name))));

    let breadcrumb_name = if form.name.trim().is_empty() {
        "Unnamed preset".to_owned()
    } else {
        form.name.clone()
    };
    let mut out = view()
        .gap(px(14.0))
        .child(ui::breadcrumb(ui, "Presets", breadcrumb_name))
        .child(header)
        .child(members_card);
    if let Some((cat, preset_name)) = paired_skill_preset {
        out = out.child(skills::read_only_skills_card(
            ui,
            cat,
            preset_name,
            skills::Origin::McpPreset(id.to_owned()),
        ));
    }
    out
}
