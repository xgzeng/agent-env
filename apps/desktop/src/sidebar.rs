//! Desktop workspace sidebar: library links, unified presets, and recent projects.

use std::collections::BTreeSet;
use std::path::Path;

use agent_env::mcp::registry::Registry;
use agent_env::skills_manager::Catalog;
use nsh_base::button;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;

use crate::ui::{
    SELECTED_PROJECT, SIDEBAR_FOREGROUND, SIDEBAR_HOVER, SIDEBAR_PRESSABLE, SIDEBAR_SECONDARY,
    SIDEBAR_SURFACE, plural, sidebar_add_button, sidebar_indicator, sidebar_section_title,
    sidebar_toggle_button, sidebar_trash_button,
};
use crate::{Destination, Ui, Workspace, folder_name, registry, skills};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SidebarPreset {
    Combined { name: String, mcp_id: String },
    SkillOnly { name: String },
    McpOnly { name: String, mcp_id: String },
}

impl SidebarPreset {
    pub(crate) fn display_name(&self) -> &str {
        match self {
            Self::Combined { name, .. } | Self::SkillOnly { name } | Self::McpOnly { name, .. } => {
                name
            }
        }
    }
}

pub(crate) fn unified_presets(
    catalog: Option<&Catalog>,
    registry: Option<&Registry>,
) -> Vec<SidebarPreset> {
    let mut matched_skill_presets = BTreeSet::new();
    let mut entries = Vec::new();
    if let Some(registry) = registry {
        for (id, preset) in &registry.presets {
            let name = preset.display_name("Unnamed preset").to_owned();
            let has_skill_pair = preset
                .name
                .as_deref()
                .is_some_and(|exact| catalog.is_some_and(|cat| cat.find_preset(exact).is_some()));
            if has_skill_pair && matched_skill_presets.insert(name.clone()) {
                entries.push(SidebarPreset::Combined {
                    name,
                    mcp_id: id.clone(),
                });
            } else {
                entries.push(SidebarPreset::McpOnly {
                    name,
                    mcp_id: id.clone(),
                });
            }
        }
    }
    if let Some(catalog) = catalog {
        for preset in &catalog.presets {
            if !matched_skill_presets.contains(&preset.name) {
                entries.push(SidebarPreset::SkillOnly {
                    name: preset.name.clone(),
                });
            }
        }
    }
    entries.sort_by(|a, b| a.display_name().cmp(b.display_name()));
    entries
}

pub(crate) fn view(ui: &Ui, state: &Workspace) -> impl IntoElement + use<> {
    let picker = ui.clone();
    let header = nsh_core::prelude::view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_between()
        .px_1()
        .child(sidebar_section_title("Projects"))
        .child(sidebar_add_button("Open Project…", None, move || {
            let ui = picker.clone();
            spawn(async move {
                match pick_paths(OpenDialog::folders().button_label("Open Project")).await {
                    Ok(Some(paths)) => {
                        if let Some(path) = paths.into_iter().next() {
                            ui.edit(|w| w.request(Destination::Project(path)));
                        }
                    }
                    Err(e) => ui.edit(|w| w.message = e),
                    Ok(None) => (),
                }
            });
        }));

    let mut recent = nsh_core::prelude::view().gap(px(2.));
    for path in &state.recent {
        let active = state.project().is_some_and(|p| &p.root == path);
        recent = recent.child(recent_project_row(ui, path, active));
    }

    let catalog = state.registry.registry();
    let skills_catalog = state.skills.catalog();
    let server_count = catalog.map(|c| c.servers.len());
    let skill_count = skills_catalog.map(|c| c.skills.len());
    let presets = unified_presets(skills_catalog, catalog);
    let preset_height = px(34.0 * presets.len() as f32);
    let recent_height = px(34.0 * state.recent.len() as f32);

    let skills_active = state.is_skills()
        && matches!(
            state.skills.page,
            skills::Page::Library
                | skills::Page::Skill {
                    origin: skills::Origin::Library,
                    ..
                }
        );
    let skills_row = sidebar_library_row(
        "Skills",
        "Skill Library",
        Some("sidebar-skill-library"),
        skills_active,
        skill_count,
        ("skill", "skills"),
        {
            let ui = ui.clone();
            move || ui.edit(|w| w.request(Destination::Skills(skills::Page::Library)))
        },
    );

    let mcp_active =
        state.is_registry() && !matches!(state.registry.page, registry::Page::Preset(_));
    let mcp_row = sidebar_library_row(
        "MCP",
        "MCP Library",
        None,
        mcp_active,
        server_count,
        ("server", "servers"),
        {
            let ui = ui.clone();
            move || ui.edit(|w| w.request(Destination::Registry(registry::Page::Library)))
        },
    );

    let hide_ui = ui.clone();
    nsh_core::prelude::view()
        .w(px(205.))
        .px_3()
        .py(px(14.))
        .gap_3()
        .bg(SIDEBAR_SURFACE)
        .text_color(SIDEBAR_FOREGROUND)
        .child(
            nsh_core::prelude::view()
                .gap(px(2.))
                .child(
                    nsh_core::prelude::view()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .min_h_6()
                        .px_1()
                        .mb_1()
                        .child(sidebar_section_title("Library"))
                        .child(sidebar_toggle_button(true, true, move || {
                            hide_ui.toggle_sidebar();
                        })),
                )
                .child(skills_row)
                .child(mcp_row),
        )
        .child(nsh_core::prelude::view().h(px(1.0)).bg(SIDEBAR_HOVER))
        .child(
            nsh_core::prelude::view()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .px_1()
                .child(sidebar_section_title("Presets"))
                .child(sidebar_add_button("Add preset", Some(ui.add_preset), {
                    let ui = ui.clone();
                    move || ui.edit(|w| w.request(Destination::AddPreset))
                })),
        )
        .child(
            scroll()
                .h(preset_height)
                .min_h_0()
                .flex_shrink(1.0)
                .child(preset_list(ui, &presets, state, skills_catalog.is_some())),
        )
        .child(nsh_core::prelude::view().h(px(1.0)).bg(SIDEBAR_HOVER))
        .child(header)
        .child(
            scroll()
                .h(recent_height)
                .min_h_0()
                .flex_shrink(1.0)
                .child(recent),
        )
}

fn sidebar_row_surface(active: bool) -> View {
    nsh_core::prelude::view()
        .group()
        .flex_row()
        .items_center()
        .h_8()
        .pr_1()
        .rounded_md()
        .bg(if active {
            SELECTED_PROJECT
        } else {
            SIDEBAR_SURFACE
        })
        .hover(move |s| {
            s.bg(if active {
                SELECTED_PROJECT
            } else {
                SIDEBAR_HOVER
            })
        })
}

fn sidebar_library_row(
    title: &'static str,
    accessibility_label: &'static str,
    test_id: Option<&'static str>,
    active: bool,
    count: Option<usize>,
    nouns: (&'static str, &'static str),
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut row = button()
        .app_class(SIDEBAR_PRESSABLE)
        .selected(active)
        .h_8()
        .hover(move |style| {
            style.bg(if active {
                SELECTED_PROJECT
            } else {
                SIDEBAR_HOVER
            })
        })
        .rounded_md()
        .pl(px(6.))
        .pr_2()
        .flex_row()
        .items_center()
        .gap_2()
        .text_color(SIDEBAR_FOREGROUND)
        .accessibility_label(accessibility_label)
        .bg(if active {
            SELECTED_PROJECT
        } else {
            SIDEBAR_SURFACE
        })
        .on_press(on_press)
        .child(sidebar_indicator(active))
        .child(
            text(title)
                .flex_1()
                .truncate()
                .text_size(px(13.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                }),
        );
    if let Some(id) = test_id {
        row = row.test_id(id);
    }
    if let Some(count) = count {
        row = row
            .accessibility_description(plural(count, nouns.0, nouns.1))
            .child(
                text(count.to_string())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(SIDEBAR_SECONDARY)
                    .text_right(),
            );
    }
    row
}

fn preset_list(
    ui: &Ui,
    entries: &[SidebarPreset],
    state: &Workspace,
    has_skills_catalog: bool,
) -> impl IntoElement + use<> {
    let registry_active = state.is_registry();
    let skills_active = state.is_skills();
    let mut list = nsh_core::prelude::view().gap(px(2.));
    for entry in entries {
        let name = entry.display_name().to_owned();
        let (selected, badge, destination, delete_id) = match entry {
            SidebarPreset::Combined { mcp_id, .. } => {
                let active = (registry_active
                    && matches!(&state.registry.page, registry::Page::Preset(active) if active == mcp_id))
                    || (skills_active
                        && matches!(
                            &state.skills.page,
                            skills::Page::Skill {
                                origin: skills::Origin::McpPreset(active),
                                ..
                            } if active == mcp_id
                        ));
                (
                    active,
                    Some("S+M"),
                    Destination::Registry(registry::Page::Preset(mcp_id.clone())),
                    Some(mcp_id.clone()),
                )
            }
            SidebarPreset::SkillOnly { name } => {
                let active = skills_active
                    && matches!(
                        &state.skills.page,
                        skills::Page::Preset(active)
                            | skills::Page::Skill {
                                origin: skills::Origin::SkillPreset(active),
                                ..
                            } if active == name
                    );
                (
                    active,
                    Some("S"),
                    Destination::Skills(skills::Page::Preset(name.clone())),
                    None,
                )
            }
            SidebarPreset::McpOnly { mcp_id, .. } => {
                let active = registry_active
                    && matches!(&state.registry.page, registry::Page::Preset(active) if active == mcp_id);
                (
                    active,
                    has_skills_catalog.then_some("M"),
                    Destination::Registry(registry::Page::Preset(mcp_id.clone())),
                    Some(mcp_id.clone()),
                )
            }
        };

        let open_ui = ui.clone();
        let mut row_button = button()
            .app_class(SIDEBAR_PRESSABLE)
            .flex_1()
            .min_w_0()
            .h_8()
            .flex_row()
            .items_center()
            .gap_2()
            .pl(px(6.))
            .pr_1()
            .rounded_md()
            .text_color(SIDEBAR_FOREGROUND)
            .selected(selected)
            .on_press(move || open_ui.edit(|w| w.request(destination.clone())))
            .child(sidebar_indicator(selected))
            .child(
                text(name.clone())
                    .flex_1()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    }),
            );
        if let Some(tag) = badge {
            row_button = row_button.child(
                text(tag)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(SIDEBAR_SECONDARY),
            );
        }

        let mut row = sidebar_row_surface(selected).child(row_button);
        if let Some(id_to_remove) = delete_id {
            let remove = ui.clone();
            row = row.child(sidebar_trash_button(
                format!("Delete preset {name}"),
                true,
                move || {
                    remove.edit(|w| {
                        w.confirm_registry_delete(registry::Delete::Preset(id_to_remove.clone()))
                    });
                },
            ));
        }
        list = list.child(row);
    }
    list
}

fn recent_project_row(ui: &Ui, path: &Path, active: bool) -> impl IntoElement + use<> {
    let open_ui = ui.clone();
    let open_path = path.to_owned();
    let remove_ui = ui.clone();
    let remove_path = path.to_owned();
    let remove = move || remove_ui.edit(|workspace| workspace.remove_recent(&remove_path));
    let remove_with_key = remove.clone();
    let name = folder_name(path);

    sidebar_row_surface(active)
        .on_key_down(move |event: &KeyEvent| {
            if event.key.as_str() == "Delete"
                && !event.repeat
                && event.modifiers == Default::default()
            {
                remove_with_key();
            }
        })
        .child(
            button()
                .app_class(SIDEBAR_PRESSABLE)
                .selected(active)
                .flex_1()
                .min_w_0()
                .h_8()
                .flex_row()
                .items_center()
                .gap_2()
                .pl(px(6.))
                .pr_1()
                .rounded_md()
                .text_color(SIDEBAR_FOREGROUND)
                .test_id(&format!("recent-{}", path.display()))
                .accessibility_label(path.display().to_string())
                .accessibility_description("Press Delete to remove from Projects.")
                .on_press(move || {
                    open_ui.edit(|w| w.request(Destination::Project(open_path.clone())))
                })
                .child(sidebar_indicator(active))
                .child(
                    text(name.clone())
                        .flex_1()
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        }),
                ),
        )
        .child(sidebar_trash_button(
            format!("Remove {name} from Projects"),
            false,
            remove,
        ))
}
