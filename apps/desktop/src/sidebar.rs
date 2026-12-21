//! Desktop workspace sidebar: library links, unified presets, and recent projects.

use std::path::Path;

use nsh_base::button;
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use nsh_core::prelude::*;

use crate::ui::{
    CustomTheme, SIDEBAR_PRESSABLE, plural, sidebar_add_button, sidebar_border, sidebar_foreground,
    sidebar_hover, sidebar_indicator, sidebar_muted_foreground, sidebar_section_title,
    sidebar_selected, sidebar_surface, sidebar_toggle_button, sidebar_trash_button, theme_switcher,
};
use crate::{Destination, Ui, Workspace, folder_name, registry, skills};

pub(crate) fn view(ui: &Ui, state: &Workspace) -> impl IntoElement + use<> {
    let picker = ui.clone();
    let header = nsh_core::prelude::view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_between()
        .h_7()
        .pl(px(13.))
        .pr_1()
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
        let active = state.project().is_some_and(|p| p.root() == path);
        recent = recent.child(recent_project_row(ui, path, active));
    }

    let catalog = state.registry.registry();
    let skills_catalog = state.skills.catalog();
    let server_count = catalog.map(|c| c.mcp_servers.len());
    let skill_count = skills_catalog.map(|c| c.skills.len());
    let mut presets: Vec<(String, String)> = catalog
        .into_iter()
        .flat_map(|reg| &reg.presets)
        .map(|(id, preset)| (id.clone(), preset.name.trim().to_owned()))
        .collect();
    presets.sort_by(|(_, a), (_, b)| a.cmp(b));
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

    let mcp_active = state.is_registry();
    let mcp_row = sidebar_library_row(
        "MCP Servers",
        "MCP Servers",
        None,
        mcp_active,
        server_count,
        ("server", "servers"),
        {
            let ui = ui.clone();
            move || ui.edit(|w| w.request(Destination::Registry(registry::Page::Library)))
        },
    );

    let presets_overview_active = state.is_presets();
    let presets_header_button = button()
        .app_class(SIDEBAR_PRESSABLE)
        .test_id("sidebar-presets")
        .accessibility_label("Presets")
        .accessibility_description(plural(presets.len(), "preset", "presets"))
        .selected(presets_overview_active)
        .flex_1()
        .min_w_0()
        .h_7()
        .pl(px(4.))
        .pr_2()
        .rounded_md()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .bg(move || {
            if presets_overview_active {
                sidebar_selected()
            } else {
                sidebar_surface()
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if presets_overview_active {
                    sidebar_selected()
                } else {
                    sidebar_hover()
                }
            })
        })
        .on_press({
            let ui = ui.clone();
            move || ui.edit(|w| w.request(Destination::Presets))
        })
        .child(sidebar_indicator(presets_overview_active))
        .child(
            text("PRESETS")
                .flex_1()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if presets_overview_active {
                        sidebar_foreground()
                    } else {
                        sidebar_muted_foreground()
                    }
                }),
        )
        .child(
            text(presets.len().to_string())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(sidebar_muted_foreground),
        );

    let hide_ui = ui.clone();
    nsh_core::prelude::view()
        .w(px(205.))
        .px_3()
        .py(px(14.))
        .gap_3()
        .border_r_1()
        .border_color(sidebar_border)
        .bg(sidebar_surface)
        .text_color(sidebar_foreground)
        .child(
            nsh_core::prelude::view()
                .gap(px(2.))
                .child(
                    nsh_core::prelude::view()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .h_7()
                        .pl(px(13.))
                        .pr_1()
                        .mb_1()
                        .child(sidebar_section_title("Library"))
                        .child(sidebar_toggle_button(true, true, move || {
                            hide_ui.toggle_sidebar();
                        })),
                )
                .child(skills_row)
                .child(mcp_row),
        )
        .child(nsh_core::prelude::view().h(px(1.0)).bg(sidebar_border))
        .child(
            nsh_core::prelude::view()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_1()
                .pr_1()
                .child(presets_header_button)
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
                .child(preset_list(ui, &presets, state)),
        )
        .child(nsh_core::prelude::view().h(px(1.0)).bg(sidebar_border))
        .child(header)
        .child(
            scroll()
                .h(recent_height)
                .min_h_0()
                .flex_shrink(1.0)
                .child(recent),
        )
        .child(nsh_core::prelude::view().flex_1().min_h_0())
        .child(nsh_core::prelude::view().h(px(1.0)).bg(sidebar_border))
        .child({
            let preset_ui = ui.clone();
            let custom_ui = ui.clone();
            let load_ui = ui.clone();
            let appearance_ui = ui.clone();
            theme_switcher(
                ui.theme_pref,
                move |preset| preset_ui.select_theme_preset(preset),
                move || custom_ui.select_custom_theme(),
                move || {
                    let ui = load_ui.clone();
                    spawn(async move {
                        let dialog = OpenDialog::files()
                            .title("Load theme.json")
                            .button_label("Load Theme")
                            .filter(FileFilter::new("Theme JSON", ["json"]));
                        match pick_paths(dialog).await {
                            Ok(Some(paths)) => {
                                if let Some(path) = paths.into_iter().next() {
                                    match blocking(move || CustomTheme::load_file(&path)).await {
                                        Ok(Ok((custom, _))) => ui.install_custom_theme(custom),
                                        Ok(Err(err)) => ui.edit(|w| w.message = err),
                                        Err(err) => {
                                            ui.edit(|w| {
                                                w.message = format!("Theme load failed: {err}")
                                            });
                                        }
                                    }
                                }
                            }
                            Err(err) => ui.edit(|w| w.message = err),
                            Ok(None) => (),
                        }
                    });
                },
                move |appearance| appearance_ui.select_appearance(appearance),
            )
        })
}

fn sidebar_row_surface(active: bool) -> View {
    nsh_core::prelude::view()
        .group()
        .flex_row()
        .items_center()
        .h_8()
        .pr_1()
        .rounded_md()
        .bg(move || {
            if active {
                sidebar_selected()
            } else {
                sidebar_surface()
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if active {
                    sidebar_selected()
                } else {
                    sidebar_hover()
                }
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
            style.bg(move || {
                if active {
                    sidebar_selected()
                } else {
                    sidebar_hover()
                }
            })
        })
        .rounded_md()
        .pl(px(6.))
        .pr_2()
        .flex_row()
        .items_center()
        .gap_2()
        .text_color(sidebar_foreground)
        .accessibility_label(accessibility_label)
        .bg(move || {
            if active {
                sidebar_selected()
            } else {
                sidebar_surface()
            }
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
                    .text_color(sidebar_muted_foreground)
                    .text_right(),
            );
    }
    row
}

fn preset_list(
    ui: &Ui,
    entries: &[(String, String)],
    state: &Workspace,
) -> impl IntoElement + use<> {
    let skills_active = state.is_skills();
    let mut list = nsh_core::prelude::view().gap(px(2.));
    for (id, name) in entries {
        let selected = state.active_preset_id() == Some(id.as_str())
            || (skills_active
                && matches!(
                    &state.skills.page,
                    skills::Page::Skill {
                        origin: skills::Origin::Preset(active),
                        ..
                    } if active == id
                ));

        let open_ui = ui.clone();
        let target_id = id.clone();
        let edit = move || open_ui.edit(|w| w.request(Destination::Preset(target_id.clone())));
        let return_focus =
            (ui.preset_menu_origin.get_untracked().as_ref() == Some(id)).then_some(ui.preset_row);
        let row_button = button()
            .when_some(return_focus, |b, reference| b.element_ref(&reference))
            .test_id(&format!("sidebar-preset/{id}"))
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
            .text_color(sidebar_foreground)
            .selected(selected)
            .on_press(edit.clone())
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

        let remove = ui.clone();
        let id_to_remove = id.clone();
        let menu_open = signal(false);
        let stale = state.registry.stale;
        let row = sidebar_row_surface(selected)
            .on_context_menu(move |_: &ContextMenuEvent| {
                if !stale {
                    menu_open.set(true);
                }
            })
            .key(id.clone())
            .child(row_button)
            .child(crate::ui::preset_actions(
                name,
                stale,
                Some(menu_open),
                edit,
                move || {
                    remove.preset_menu_origin.set(Some(id_to_remove.clone()));
                    remove.edit(|w| {
                        w.confirm_registry_delete(registry::Delete::Preset(id_to_remove.clone()))
                    });
                },
            ));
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
                .text_color(sidebar_foreground)
                .test_id(&format!("recent-{}", path.display()))
                .accessibility_label(path.display().to_string())
                .accessibility_description("Press Delete to remove from recents.")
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
            format!("Remove from recents: {name}"),
            remove,
        ))
}
