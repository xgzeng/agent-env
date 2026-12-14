//! Skill Library grid view and filtering controls.

use agent_env::mcp::registry::Registry;
use agent_env::skills_manager::SkillInfo;
use nsh_base::{SelectItem, button, theme};
use nsh_core::prelude::*;

use super::{
    Filter, Origin, Page, ScopeFilter, Viewer, navigate, non_empty_description, refresh_button,
    skill_presets, unavailable_card,
};
use crate::{Ui, ui};

fn preset_filter_select(presets: Vec<String>, filter: Signal<Filter>) -> impl IntoElement + use<> {
    let mut choices = Vec::with_capacity(presets.len() + 1);
    choices.push(SelectItem::new("__all__", "All presets"));
    for name in &presets {
        choices.push(SelectItem::new(name.clone(), name.clone()));
    }
    ui::filter_select(
        "Filter by preset",
        choices,
        ui::LIBRARY_SURFACE,
        true,
        move || {
            Some(SharedString::from(
                filter.get().preset.unwrap_or_else(|| "__all__".to_owned()),
            ))
        },
        move || match filter.get().preset {
            Some(name) => format!("Preset · {name}"),
            None => "Preset · All".to_owned(),
        },
        move |selected| {
            let next = (selected != "__all__").then(|| selected.to_owned());
            filter.update(|f| f.preset = next);
        },
    )
}

fn skill_card(ui: &Ui, skill: &SkillInfo, presets: &[String]) -> impl IntoElement + use<> {
    let name = skill.name.clone();
    let description = non_empty_description(skill.description.as_deref());
    let is_global = !skill.deployed_to.is_empty();
    let global_count = skill.deployed_to.len();
    let source = skill.source_type.clone();
    let presets = presets.to_vec();
    let tags = skill.tags.clone();
    let card_nav = navigate(
        ui,
        Page::Skill {
            name: name.clone(),
            origin: Origin::Library,
        },
    );

    let mut badges = view().flex_row().items_center().gap(px(6.0));
    if is_global {
        badges = badges.child(ui::pill_badge(
            "GLOBAL",
            ui::SUCCESS_SURFACE,
            ui::SUCCESS_FOREGROUND,
        ));
    }
    if let Some(src) = source.as_deref().filter(|s| !s.trim().is_empty()) {
        badges = badges.child(ui::pill_badge(
            src.to_uppercase(),
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));
    }

    let top_row = button()
        .app_class(ui::PRESSABLE)
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .rounded_md()
        .accessibility_label(format!("Inspect skill {name}"))
        .on_press(card_nav)
        .child(ui::skill_tile(36.0, 18.0, true))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(name.clone())
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    text(description)
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground)
                        .truncate(),
                ),
        )
        .child(badges);

    let mut footer = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    if presets.is_empty() {
        footer = footer.child(
            text("Not in any preset")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    } else {
        footer = footer.child(
            text("In presets")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
        for preset_name in presets {
            let filter = ui.skills_filter;
            let target = preset_name.clone();
            footer = footer.child(
                button()
                    .app_class(ui::PRESSABLE)
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::PRESET_SURFACE)
                    .accessibility_label(format!("Filter by preset {preset_name}"))
                    .on_press(move || filter.update(|f| f.preset = Some(target.clone())))
                    .child(
                        text(preset_name)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ui::STDIO_FOREGROUND),
                    ),
            );
        }
    }
    for tag in tags {
        let filter = ui.skills_filter;
        let target = tag.clone();
        footer = footer.child(
            button()
                .app_class(ui::PRESSABLE)
                .px_2()
                .py(px(2.0))
                .rounded_md()
                .bg(ui::WORKSPACE_SURFACE)
                .accessibility_label(format!("Filter by tag {tag}"))
                .on_press(move || filter.update(|f| f.tag = Some(target.clone())))
                .child(
                    text(format!("#{tag}"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    footer = footer.child(view().flex_1());
    if is_global {
        footer = footer.child(
            text(ui::plural(global_count, "global agent", "global agents"))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    }

    view()
        .key(name)
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(top_row)
        .child(footer)
}

pub(super) fn library_page(
    ui: &Ui,
    viewer: &Viewer,
    registry: Option<&Registry>,
) -> impl IntoElement + use<> {
    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(ui::breadcrumb(ui, "Library", "Skills"));

    let Some(catalog) = viewer.catalog() else {
        body = body
            .child(
                text("Skill Library")
                    .text_size(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(unavailable_card(
                ui,
                viewer
                    .error()
                    .unwrap_or("Initialize Skills Manager at https://skillsmanager.dev."),
            ));
        return scroll().flex_1().child(body);
    };

    let mut skills: Vec<(SkillInfo, Vec<String>)> = catalog
        .skills
        .iter()
        .map(|skill| {
            let presets = skill_presets(registry, &skill.name)
                .into_iter()
                .map(|(_, name)| name)
                .collect();
            (skill.clone(), presets)
        })
        .collect();
    skills.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));

    let total = skills.len();
    let preset_count = registry.map_or(0, |r| r.presets.len());
    let global_count = skills
        .iter()
        .filter(|(s, _)| !s.deployed_to.is_empty())
        .count();
    let in_presets_count = skills.iter().filter(|(_, p)| !p.is_empty()).count();
    let standalone_count = total - in_presets_count;

    let header = view()
        .flex_row()
        .items_start()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    text("Skill Library")
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(format!(
                        "{} · {} · {global_count} deployed globally · browse-only from Skills Manager",
                        ui::plural(total, "skill", "skills"),
                        ui::plural(preset_count, "preset", "presets"),
                    ))
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(refresh_button(ui));
    body = body.child(header);

    let filter = ui.skills_filter;
    let search_box = ui::search_input(
        "Search skills",
        "Search skills, tags, or presets",
        Some("skill-library-search"),
        ui::LIBRARY_SURFACE,
        Some(280.0),
        move || filter.get().query,
        move |q| filter.update(|f| f.query = q.to_owned()),
    );

    let chips = dynamic(move || {
        let current = filter.get();
        let mut row = view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(ui::filter_chip(
                format!("All · {total}"),
                current.scope == ScopeFilter::All,
                move || filter.update(|f| f.scope = ScopeFilter::All),
            ))
            .child(ui::filter_chip(
                format!("Global · {global_count}"),
                current.scope == ScopeFilter::Global,
                move || filter.update(|f| f.scope = ScopeFilter::Global),
            ))
            .child(ui::filter_chip(
                format!("In presets · {in_presets_count}"),
                current.scope == ScopeFilter::InPresets,
                move || filter.update(|f| f.scope = ScopeFilter::InPresets),
            ))
            .child(ui::filter_chip(
                format!("Standalone · {standalone_count}"),
                current.scope == ScopeFilter::Standalone,
                move || filter.update(|f| f.scope = ScopeFilter::Standalone),
            ));
        if let Some(tag) = current.tag {
            row = row.child(ui::filter_chip(
                format!("Tag: #{tag} ×"),
                true,
                move || filter.update(|f| f.tag = None),
            ));
        }
        row
    });

    let mut preset_names: Vec<String> = registry
        .into_iter()
        .flat_map(|r| r.presets.values())
        .map(|p| p.name.trim().to_owned())
        .collect();
    preset_names.sort();

    let mut toolbar = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(search_box);
    if !preset_names.is_empty() {
        toolbar = toolbar.child(preset_filter_select(preset_names, filter));
    }
    toolbar = toolbar.child(chips);
    body = body.child(toolbar);

    let card_ui = ui.clone();

    body = body.child(dynamic(move || {
        let current = filter.get();
        let matching: Vec<_> = skills
            .iter()
            .filter(|(s, presets)| current.matches(s, presets))
            .collect();
        if skills.is_empty() {
            return text("No skills installed in Skills Manager yet.")
                .text_sm()
                .text_color(|| theme().muted_foreground)
                .into_element();
        }
        if matching.is_empty() {
            return text("No matching skills.")
                .text_sm()
                .text_color(|| theme().muted_foreground)
                .into_element();
        }
        ui::two_col_grid(&matching, |(skill, presets)| {
            skill_card(&card_ui, skill, presets)
        })
        .into_element()
    }));

    scroll().flex_1().child(body)
}
