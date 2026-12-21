//! Unified editable Preset detail page managing preset metadata, skills, and MCP servers.

use std::collections::BTreeSet;
use std::time::Duration;

use agent_env::ResourceKind;
use agent_env::project::items::{PresetData, ProjectItem, ProjectItems};
use agent_env::registry::Registry;
use agent_env::registry::editor::PresetMember;
use agent_env::skill::Skill;
use nsh_base::{button, checkbox, theme};
use nsh_core::prelude::*;

use crate::inspector::Detail;
use crate::registry::{Delete, Editor, PresetForm, server_summary};
use crate::{Destination, Project, Ui, action, folder_name, skills, ui};

fn commit_preset_fields(ui: &Ui) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || apply_preset_commit(&ui)
}

fn apply_preset_commit(ui: &Ui) {
    let should_commit = {
        let workspace = ui.workspace.borrow();
        workspace.registry_prompt.is_none()
            && workspace.is_preset()
            && workspace.registry.preset_dirty()
    };
    if should_commit {
        ui.edit(|workspace| workspace.commit_preset_fields());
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

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct MemberFilter {
    preset: String,
    query: String,
    included: bool,
}

impl MemberFilter {
    fn matches(&self, name: &str, selected: bool) -> bool {
        (!self.included || selected) && name.to_lowercase().contains(&self.query)
    }
}

fn header_section(
    ui: &Ui,
    preset_id: &str,
    form: &PresetForm,
    editable: bool,
) -> impl IntoElement + use<> {
    let name_ui = ui.clone();
    let description_ui = ui.clone();
    let delete_ui = ui.clone();
    let delete_id = preset_id.to_owned();
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::preset_header_tile())
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text("Edit name and description")
                        .text_xs()
                        .text_color(ui::muted_foreground),
                )
                .child(ui::inline_header_input(
                    "Name",
                    form.name.clone(),
                    "Preset name",
                    true,
                    move |value| {
                        name_ui.edit_registry_text(|editor| {
                            if let Some((_, form)) = &mut editor.preset_draft {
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
                            if let Some((_, form)) = &mut editor.preset_draft {
                                form.description = value.to_owned();
                            }
                        });
                    },
                    blur_fields(ui),
                    commit_preset_fields(ui),
                )),
        )
        .child(
            button()
                .app_class(ui::PRESSABLE)
                .accessibility_label("Delete preset")
                .disabled(!editable)
                .h(px(34.0))
                .px(px(14.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(ui::border)
                .bg(ui::card_surface)
                .text_color(ui::destructive)
                .on_press(move || {
                    delete_ui.edit(|w| w.confirm_registry_delete(Delete::Preset(delete_id.clone())))
                })
                .child(
                    text("Delete")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM),
                ),
        )
}

fn skills_card(
    ui: &Ui,
    editor: &Editor,
    preset_id: &str,
    filter: &MemberFilter,
    selected_skills: &BTreeSet<String>,
    catalog: Option<&Registry>,
    editable: bool,
) -> impl IntoElement + use<> {
    enum SkillEntry<'a> {
        Available(&'a Skill),
        Missing(&'a str),
    }

    impl SkillEntry<'_> {
        fn name(&self) -> &str {
            match self {
                Self::Available(skill) => skill.name.as_str(),
                Self::Missing(name) => name,
            }
        }
    }

    let mut entries: Vec<SkillEntry<'_>> = catalog
        .map(|cat| cat.skills.values().map(SkillEntry::Available).collect())
        .unwrap_or_default();
    for missing in selected_skills {
        if catalog.is_none_or(|cat| cat.find_skill(missing).is_none()) {
            entries.push(SkillEntry::Missing(missing.as_str()));
        }
    }
    entries.sort_by(|a, b| a.name().cmp(b.name()));

    let included_count = entries
        .iter()
        .filter(|entry| selected_skills.contains(entry.name()))
        .count();
    let total_count = entries.len();

    let mut card = view()
        .rounded_lg()
        .border_1()
        .border_color(ui::border)
        .bg(ui::card_surface)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px_4()
                .py(px(14.0))
                .border_b_1()
                .border_color(ui::divider)
                .child(
                    text("Skills")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    format!("{included_count} of {total_count} included"),
                    ui::success_surface,
                    ui::success_foreground,
                ))
                .child(view().flex_1())
                .child(
                    text("Included")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if catalog.is_none() {
        let refresh_ui = ui.clone();
        card = card.child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px_4()
                .py_3()
                .when(!entries.is_empty(), |row| {
                    row.border_b_1().border_color(ui::divider)
                })
                .child(
                    text("Skills Manager catalog is unavailable.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                )
                .child(ui::secondary_button("Refresh", move || {
                    refresh_ui.edit(|w| w.skills.reload())
                })),
        );
    } else if entries.is_empty() {
        card = card.child(
            view().p_4().child(
                text("No skills installed in Skills Manager yet.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            ),
        );
    }

    entries.retain(|entry| filter.matches(entry.name(), selected_skills.contains(entry.name())));
    if entries.is_empty() && total_count > 0 {
        card = card.child(text("No matching skills.").p_4());
    }
    let len = entries.len();
    for (idx, entry) in entries.into_iter().enumerate() {
        let skill_name = entry.name().to_owned();
        let included = selected_skills.contains(&skill_name);
        let error_key = format!("skill:{skill_name}");
        let (description, is_missing) = match entry {
            SkillEntry::Available(skill) => (
                skill
                    .description
                    .as_deref()
                    .filter(|d| !d.trim().is_empty())
                    .unwrap_or("No description")
                    .to_owned(),
                false,
            ),
            SkillEntry::Missing(_) => ("Missing from Skills Manager library".to_owned(), true),
        };

        let inspect_ui = ui.clone();
        let inspect_name = skill_name.clone();
        let inspect_preset = preset_id.to_owned();
        let info_button = button()
            .app_class(ui::PRESSABLE)
            .flex_1()
            .min_w_0()
            .flex_row()
            .items_center()
            .gap_3()
            .rounded_sm()
            .accessibility_label(format!("Inspect skill {skill_name}"))
            .on_press(move || {
                inspect_ui.edit(|w| {
                    w.request(Destination::Skills(skills::Page::Skill {
                        name: inspect_name.clone(),
                        origin: skills::Origin::Preset(inspect_preset.clone()),
                    }))
                });
            })
            .child(ui::skill_tile(32.0, 16.0, included && !is_missing))
            .child(
                view()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        text(skill_name.clone())
                            .text_size(px(13.5))
                            .font_weight(if included {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .when(!included, |t| t.text_color(|| theme().muted_foreground))
                            .truncate(),
                    )
                    .child(
                        text(description)
                            .text_size(px(11.5))
                            .text_color(move || {
                                if is_missing {
                                    ui::warning_foreground()
                                } else {
                                    ui::muted_foreground()
                                }
                            })
                            .truncate(),
                    ),
            );

        let mut row = view()
            .app_class("hover:bg-accent")
            .flex_row()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .bg(move || {
                if included {
                    ui::row_enabled_surface()
                } else {
                    ui::card_surface()
                }
            })
            .when(idx + 1 < len, |r| r.border_b_1().border_color(ui::divider))
            .child(info_button);

        if is_missing {
            row = row.child(ui::pill_badge(
                "MISSING",
                ui::warning_badge_surface,
                ui::warning_foreground,
            ));
        }

        let event_ui = ui.clone();
        let target_preset = preset_id.to_owned();
        let target_skill = skill_name.clone();
        row = if editable {
            row.child(ui::enable_switch(
                &format!("preset-skill/{skill_name}"),
                format!("Include skill {skill_name}"),
                included,
                move |value| {
                    event_ui.edit(|w| {
                        w.registry.set_preset_member(
                            &target_preset,
                            PresetMember::Skill(&target_skill),
                            *value,
                        )
                    });
                },
            ))
        } else {
            row.child(text(if included { "Included" } else { "Not included" }).text_sm())
        };

        card = card.child(row);
        if let Some((key, message)) = &editor.member_error
            && *key == error_key
        {
            card = card.child(
                view()
                    .px_4()
                    .py_2()
                    .child(text(message.clone()).role(AccessibilityRole::Alert)),
            );
        }
    }

    card
}

fn mcps_card(
    ui: &Ui,
    editor: &Editor,
    preset_id: &str,
    filter: &MemberFilter,
    selected_mcps: &BTreeSet<String>,
    editable: bool,
) -> impl IntoElement + use<> {
    let missing: Vec<_> = selected_mcps
        .iter()
        .filter(|key| {
            editor
                .registry()
                .is_none_or(|r| !r.mcp_servers.contains_key(*key))
        })
        .collect();
    let total_count = editor.registry().map_or(0, |r| r.mcp_servers.len()) + missing.len();
    let included_count = selected_mcps.len();

    let mut card = view()
        .rounded_lg()
        .border_1()
        .border_color(ui::border)
        .bg(ui::card_surface)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px_4()
                .py(px(14.0))
                .border_b_1()
                .border_color(ui::divider)
                .child(
                    text("MCP Servers")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    format!("{included_count} of {total_count} included"),
                    ui::stdio_surface,
                    ui::stdio_foreground,
                ))
                .child(view().flex_1())
                .child(
                    text("Included")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if let Some(registry) = editor.registry() {
        if total_count == 0 {
            card = card.child(
                view().p_4().child(
                    text("Add a server in MCP Library to include it in this preset.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                ),
            );
        }
        let mut servers: Vec<_> = registry.mcp_servers.iter().collect();
        servers.sort_by(|(_, a), (_, b)| a.name.cmp(&b.name));
        servers.retain(|(key, server)| filter.matches(&server.name, selected_mcps.contains(*key)));
        let mut visible = servers.len();
        for key in missing.into_iter().filter(|key| filter.matches(key, true)) {
            visible += 1;
            let target = preset_id.to_owned();
            let member = key.clone();
            let event_ui = ui.clone();
            let mut row = view()
                .flex_row()
                .items_center()
                .gap_3()
                .p_4()
                .bg(ui::warning_badge_surface)
                .app_class("hover:bg-accent")
                .child(text(format!("{key} · Missing from MCP library")).flex_1());
            if editable {
                row = row.child(ui::enable_switch(
                    &format!("preset-mcp/{key}"),
                    format!("Include {key}"),
                    true,
                    move |value| {
                        event_ui.edit(|w| {
                            w.registry.set_preset_member(
                                &target,
                                PresetMember::Mcp(&member),
                                *value,
                            )
                        });
                    },
                ));
            }
            card = card.child(row);
            if let Some((error, message)) = &editor.member_error
                && error == &format!("mcp:{key}")
            {
                card = card.child(text(message.clone()).role(AccessibilityRole::Alert));
            }
        }
        if visible == 0 && total_count > 0 {
            card = card.child(text("No matching servers.").p_4());
        }
        let len = servers.len();
        for (idx, (server_id, server)) in servers.into_iter().enumerate() {
            let name = server.name.as_str();
            let included = selected_mcps.contains(server_id);
            let transport = server.connection.transport();
            let event_ui = ui.clone();
            let target_preset = preset_id.to_owned();
            let item_id = server_id.clone();
            let error_key = format!("mcp:{server_id}");
            let mut row = view()
                .app_class("hover:bg-accent")
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .bg(move || {
                    if included {
                        ui::row_enabled_surface()
                    } else {
                        ui::card_surface()
                    }
                })
                .when(idx + 1 < len, |r| r.border_b_1().border_color(ui::divider))
                .child(ui::transport_tile(transport, 32.0, 16.0, included))
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(name.to_owned())
                                .text_size(px(13.5))
                                .font_weight(if included {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .when(!included, |t| t.text_color(|| theme().muted_foreground))
                                .truncate(),
                        )
                        .child(
                            text(server_summary(server))
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground)
                                .truncate(),
                        ),
                )
                .child(ui::transport_badge(transport, included));
            row = if editable {
                row.child(ui::enable_switch(
                    &format!("preset-mcp/{server_id}"),
                    format!("Include {name}"),
                    included,
                    move |value| {
                        event_ui.edit(|w| {
                            w.registry.set_preset_member(
                                &target_preset,
                                PresetMember::Mcp(&item_id),
                                *value,
                            )
                        });
                    },
                ))
            } else {
                row.child(text(if included { "Included" } else { "Not included" }).text_sm())
            };
            card = card.child(row);
            if let Some((key, message)) = &editor.member_error
                && *key == error_key
            {
                card = card.child(
                    view()
                        .px_4()
                        .py_2()
                        .child(text(message.clone()).role(AccessibilityRole::Alert)),
                );
            }
        }
    }

    card
}

pub(crate) fn page(
    ui: &Ui,
    editor: &Editor,
    preset_id: &str,
) -> impl IntoElement + use<> {
    let mut body = view().px(px(28.0)).py_5().gap(px(14.0)).min_w_0();
    if let Some(error) = editor.error() {
        body = body.child(text(error.to_owned()).role(AccessibilityRole::Alert));
    }
    if editor.stale || editor.registry().is_none() {
        let reload_ui = ui.clone();
        body = body.child(view().items_start().child(action("Reload", move || {
            reload_ui.edit(|w| w.registry.reload())
        })));
    }

    let back_ui = ui.clone();
    let Some(form) = editor.preset_form(preset_id) else {
        body = body
            .child(ui::breadcrumb_back(
                ui,
                "Presets",
                "Back to Presets",
                move || back_ui.edit(|w| w.request(Destination::Presets)),
                "Missing preset",
            ))
            .child(
                text("This preset is no longer in the registry.")
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
            );
        return scroll().flex_1().child(body);
    };

    let editable = !editor.stale && editor.registry().is_some();
    let filters = ui.presets_filter;
    let target = preset_id.to_owned();
    let current = move |state: &super::Filter| {
        if state.members.preset == target {
            state.members.clone()
        } else {
            MemberFilter {
                preset: target.clone(),
                ..Default::default()
            }
        }
    };
    let read = current.clone();
    let write = current.clone();
    let toggle = current.clone();
    let host = ui.clone();
    let id = preset_id.to_owned();

    let breadcrumb_name = if form.name.trim().is_empty() {
        "Preset".to_owned()
    } else {
        form.name.clone()
    };

    body = body
        .child(ui::breadcrumb_back(
            ui,
            "Presets",
            "Back to Presets",
            move || back_ui.edit(|w| w.request(Destination::Presets)),
            breadcrumb_name,
        ))
        .child(header_section(ui, preset_id, form, editable))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(ui::search_input(
                    "Search members",
                    "Search skills and servers",
                    Some("member-search"),
                    ui::card_surface,
                    Some(360.0),
                    move || read(&filters.get()).query,
                    move |value| {
                        filters.update(|state| {
                            state.members = write(state);
                            state.members.query = value.to_owned();
                        })
                    },
                ))
                .child(dynamic(move || {
                    let checked = toggle(&filters.get()).included;
                    let toggle = toggle.clone();
                    checkbox()
                        .checked(checked)
                        .accessibility_label("Included only")
                        .app_class(ui::PRESSABLE)
                        .on_change(move |v: &bool| {
                            filters.update(|state| {
                                state.members = toggle(state);
                                state.members.included = *v;
                            })
                        })
                        .child(text(if checked {
                            "✓ Included only"
                        } else {
                            "○ Included only"
                        }))
                })),
        )
        .child(dynamic(move || {
            let mut filter = current(&filters.get());
            filter.query = filter.query.trim().to_lowercase();
            let workspace = host.workspace.borrow();
            let editor = &workspace.registry;
            let Some(preset) = editor.registry().and_then(|r| r.presets.get(&id)) else {
                return view();
            };
            view()
                .gap_3()
                .child(skills_card(
                    &host,
                    editor,
                    &id,
                    &filter,
                    &preset.skills,
                    workspace.skills.catalog(),
                    editable,
                ))
                .child(mcps_card(
                    &host,
                    editor,
                    &id,
                    &filter,
                    &preset.mcps,
                    editable,
                ))
        }));

    scroll().flex_1().child(body)
}

const PROJECT_META_LABEL_WIDTH: f32 = 136.0;

fn member_status_pill(
    kind: ResourceKind,
    row: &ProjectItem,
    rows: &ProjectItems,
) -> Option<impl IntoElement + use<>> {
    let status = row.status(kind, rows);
    let needs_warning = row.repair
        || row.registry_unavailable
        || !row.defined
        || (kind == ResourceKind::McpServer && row.selection.enabled && row.targets.is_empty());
    if needs_warning {
        return Some(ui::pill_badge(
            status,
            ui::warning_badge_surface,
            ui::warning_foreground,
        ));
    }
    if row.selection.disabled {
        return Some(ui::pill_badge(
            "Override off".to_owned(),
            ui::muted_surface,
            ui::muted_foreground,
        ));
    }
    None
}

fn project_preset_status_card(
    row: &ProjectItem,
    rows: &ProjectItems,
    preset: Option<&PresetData>,
    status_text: String,
) -> impl IntoElement + use<> {
    let selection = if row.selection.enabled {
        "Selected in this project"
    } else {
        "Unselected in this project"
    };

    let members_summary = match preset {
        Some(data) if data.is_empty() => "No members".to_owned(),
        Some(data) => {
            let mut parts = Vec::new();
            if !data.skills.is_empty() {
                let active_skills = data
                    .skills
                    .iter()
                    .filter(|s| {
                        rows.get(&ResourceKind::Skill)
                            .and_then(|g| g.get(*s))
                            .is_some_and(|r| r.selection.enabled)
                    })
                    .count();
                parts.push(format!(
                    "{active_skills} of {} active",
                    ui::plural(data.skills.len(), "skill", "skills")
                ));
            }
            if !data.mcps.is_empty() {
                let active_mcps = data
                    .mcps
                    .iter()
                    .filter(|m| {
                        rows.get(&ResourceKind::McpServer)
                            .and_then(|g| g.get(*m))
                            .is_some_and(|r| r.selection.enabled)
                    })
                    .count();
                parts.push(format!(
                    "{active_mcps} of {} active",
                    ui::plural(data.mcps.len(), "MCP server", "MCP servers")
                ));
            }
            parts.join(" · ")
        }
        None => "Unavailable (missing from registry)".to_owned(),
    };

    ui::section_card("Project")
        .child(ui::kv_row("Status", PROJECT_META_LABEL_WIDTH, status_text))
        .child(ui::kv_row(
            "Selection",
            PROJECT_META_LABEL_WIDTH,
            selection.to_owned(),
        ))
        .child(ui::kv_row(
            "Members",
            PROJECT_META_LABEL_WIDTH,
            members_summary,
        ))
}

fn project_preset_skills_card(
    ui: &Ui,
    rows: &ProjectItems,
    preset: &PresetData,
) -> impl IntoElement + use<> {
    let skills = &preset.skills;
    let total = skills.len();
    let active = skills
        .iter()
        .filter(|name| {
            rows.get(&ResourceKind::Skill)
                .and_then(|g| g.get(*name))
                .is_some_and(|r| r.selection.enabled)
        })
        .count();

    let mut card = view()
        .rounded_lg()
        .border_1()
        .border_color(ui::border)
        .bg(ui::card_surface)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px_4()
                .py(px(14.0))
                .border_b_1()
                .border_color(ui::divider)
                .child(
                    text("Skills")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    format!("{active} of {total} active"),
                    ui::success_surface,
                    ui::success_foreground,
                ))
                .child(view().flex_1())
                .child(
                    text("Enabled")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if skills.is_empty() {
        return card.child(
            view().p_4().child(
                text("No skills in this preset.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            ),
        );
    }

    for (idx, skill_name) in skills.iter().enumerate() {
        let member = rows
            .get(&ResourceKind::Skill)
            .and_then(|g| g.get(skill_name));
        let enabled = member.is_some_and(|r| r.selection.enabled);
        let editable = member.is_some_and(|r| r.editable);
        let defined = member.is_some_and(|r| r.defined);
        let description = member
            .and_then(|r| r.description.as_deref())
            .filter(|d| !d.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if defined {
                    "No description".to_owned()
                } else {
                    "Missing from Skills Manager library".to_owned()
                }
            });

        let open_ui = ui.clone();
        let open_name = skill_name.clone();
        let info_button = button()
            .app_class(ui::PRESSABLE)
            .flex_1()
            .min_w_0()
            .flex_row()
            .items_center()
            .gap_3()
            .rounded_sm()
            .accessibility_label(format!("Details for {skill_name}"))
            .on_press(move || {
                open_ui.edit(|w| {
                    w.set_detail(Some(Detail::Item(ResourceKind::Skill, open_name.clone())))
                });
            })
            .child(ui::skill_tile(32.0, 16.0, enabled && defined))
            .child(
                view()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        text(format!(
                            "{skill_name}{}",
                            preset.change_label(ResourceKind::Skill, skill_name)
                        ))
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
                        text(description)
                            .text_size(px(11.5))
                            .text_color(move || {
                                if !defined {
                                    ui::warning_foreground()
                                } else {
                                    ui::muted_foreground()
                                }
                            })
                            .truncate(),
                    ),
            );

        let mut row = view()
            .flex_row()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .bg(move || {
                if enabled {
                    ui::row_enabled_surface()
                } else {
                    ui::card_surface()
                }
            })
            .when(idx + 1 < total, |r| {
                r.border_b_1().border_color(ui::divider)
            })
            .child(info_button);

        if let Some(m) = member
            && let Some(pill) = member_status_pill(ResourceKind::Skill, m, rows)
        {
            row = row.child(pill);
        }

        if editable {
            let toggle_ui = ui.clone();
            let target_skill = skill_name.clone();
            row = row.child(ui::enable_switch(
                &format!("project-preset-skill/{skill_name}"),
                format!("Enable skill {skill_name}"),
                enabled,
                move |value| {
                    toggle_ui.set_item_enabled(ResourceKind::Skill, target_skill.clone(), *value);
                },
            ));
        } else {
            row = row.child(
                text("—")
                    .w_14()
                    .flex_shrink_0()
                    .text_center()
                    .text_color(|| theme().muted_foreground),
            );
        }

        card = card.child(row);
    }

    card
}

fn project_preset_mcps_card(
    ui: &Ui,
    p: &Project,
    rows: &ProjectItems,
    preset: &PresetData,
) -> impl IntoElement + use<> {
    let mcps = &preset.mcps;
    let total = mcps.len();
    let active = mcps
        .iter()
        .filter(|id| {
            rows.get(&ResourceKind::McpServer)
                .and_then(|g| g.get(*id))
                .is_some_and(|r| r.selection.enabled)
        })
        .count();

    let mut card = view()
        .rounded_lg()
        .border_1()
        .border_color(ui::border)
        .bg(ui::card_surface)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px_4()
                .py(px(14.0))
                .border_b_1()
                .border_color(ui::divider)
                .child(
                    text("MCP Servers")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    format!("{active} of {total} active"),
                    ui::stdio_surface,
                    ui::stdio_foreground,
                ))
                .child(view().flex_1())
                .child(
                    text("Enabled")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if mcps.is_empty() {
        return card.child(
            view().p_4().child(
                text("No MCP servers in this preset.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            ),
        );
    }

    let mut sorted_ids: Vec<(&String, String)> = mcps
        .iter()
        .map(|id| (id, p.mcp_label(ResourceKind::McpServer, id).to_owned()))
        .collect();
    sorted_ids.sort_by(|(_, a), (_, b)| a.cmp(b));

    for (idx, (server_id, name)) in sorted_ids.into_iter().enumerate() {
        let member = rows
            .get(&ResourceKind::McpServer)
            .and_then(|g| g.get(server_id));
        let enabled = member.is_some_and(|r| r.selection.enabled);
        let editable = member.is_some_and(|r| r.editable);
        let server = p.definitions().and_then(|r| r.mcp_servers.get(server_id));
        let is_missing = server.is_none();
        let summary = server
            .map(server_summary)
            .unwrap_or_else(|| "Missing from registry".to_owned());

        let open_ui = ui.clone();
        let open_id = server_id.clone();
        let tile = match server {
            Some(srv) => {
                ui::transport_tile(srv.connection.transport(), 32.0, 16.0, enabled).into_element()
            }
            None => ui::library_kind_badge(ResourceKind::McpServer, false).into_element(),
        };
        let info_button = button()
            .app_class(ui::PRESSABLE)
            .flex_1()
            .min_w_0()
            .flex_row()
            .items_center()
            .gap_3()
            .rounded_sm()
            .accessibility_label(format!("Details for {name}"))
            .on_press(move || {
                open_ui.edit(|w| {
                    w.set_detail(Some(Detail::Item(ResourceKind::McpServer, open_id.clone())))
                });
            })
            .child(tile)
            .child(
                view()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        text(format!(
                            "{name}{}",
                            preset.change_label(ResourceKind::McpServer, server_id)
                        ))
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
                        text(summary)
                            .text_size(px(11.5))
                            .text_color(move || {
                                if is_missing {
                                    ui::warning_foreground()
                                } else {
                                    ui::muted_foreground()
                                }
                            })
                            .truncate(),
                    ),
            );

        let mut row = view()
            .flex_row()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .bg(move || {
                if enabled {
                    ui::row_enabled_surface()
                } else {
                    ui::card_surface()
                }
            })
            .when(idx + 1 < total, |r| {
                r.border_b_1().border_color(ui::divider)
            })
            .child(info_button);

        if let Some(srv) = server {
            row = row.child(ui::transport_badge(srv.connection.transport(), enabled));
        }
        if let Some(m) = member
            && let Some(pill) = member_status_pill(ResourceKind::McpServer, m, rows)
        {
            row = row.child(pill);
        }

        if editable {
            let toggle_ui = ui.clone();
            let target_id = server_id.clone();
            row = row.child(ui::enable_switch(
                &format!("project-preset-mcp/{server_id}"),
                format!("Enable {name}"),
                enabled,
                move |value| {
                    toggle_ui.set_item_enabled(ResourceKind::McpServer, target_id.clone(), *value);
                },
            ));
        } else {
            row = row.child(
                text("—")
                    .w_14()
                    .flex_shrink_0()
                    .text_center()
                    .text_color(|| theme().muted_foreground),
            );
        }

        card = card.child(row);
    }

    card
}

pub(crate) fn project_preset_page(
    ui: &Ui,
    p: &Project,
    rows: &ProjectItems,
    id: &str,
) -> impl IntoElement + use<> {
    let row = rows
        .get(&ResourceKind::Preset)
        .and_then(|group| group.get(id));
    let label = row.map_or(id, |r| r.label.as_str()).to_owned();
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

    let status_text = row.status(ResourceKind::Preset, rows);
    let (badge_bg, badge_fg): (ui::ThemeColor, ui::ThemeColor) =
        if row.repair || row.registry_unavailable || !row.defined {
            (ui::warning_badge_surface, ui::warning_foreground)
        } else if row.selection.enabled {
            (ui::success_surface, ui::success_foreground)
        } else {
            (ui::muted_surface, ui::muted_foreground)
        };

    let description = row
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or("No description")
        .to_owned();

    let mut trailing = view()
        .flex_row()
        .items_center()
        .gap_3()
        .flex_shrink_0()
        .child(ui::pill_badge(status_text.clone(), badge_bg, badge_fg));

    if let Some(reg_id) = row.preset.as_ref().and_then(|d| d.registry_id.clone()) {
        let edit_ui = ui.clone();
        trailing = trailing.child(ui::secondary_button("Edit preset", move || {
            edit_ui.edit(|w| w.request(Destination::Preset(reg_id.clone())));
        }));
    }

    if row.editable {
        let toggle_ui = ui.clone();
        let toggle_id = id.to_owned();
        trailing = trailing.child(ui::enable_switch(
            &format!("project-preset-detail/{id}"),
            format!("Enable {label}"),
            row.selection.enabled,
            move |value| {
                toggle_ui.set_item_enabled(ResourceKind::Preset, toggle_id.clone(), *value);
            },
        ));
    }

    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::preset_tile(40.0, 20.0, row.selection.enabled))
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

    body = body.child(header).child(project_preset_status_card(
        row,
        rows,
        row.preset.as_ref(),
        status_text,
    ));

    if let Some(preset) = row.preset.as_ref() {
        body = body
            .child(project_preset_skills_card(ui, rows, preset))
            .child(project_preset_mcps_card(ui, p, rows, preset));
    }

    scroll().flex_1().child(body)
}
