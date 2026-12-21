//! Shared Skill Detail page used from Skill Library, Presets, and project Resources.

use agent_env::ResourceKind;
use agent_env::project::items::{ProjectItem, ProjectItems};
use agent_env::registry::Registry;
use agent_env::skill::{Skill, SkillDoc, parse_skill_md};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{
    Origin, Page, Viewer, navigate, non_empty_description, skill_presets, unavailable_card,
};
use crate::{Destination, Project, Ui, folder_name, ui};

const META_LABEL_WIDTH: f32 = 136.0;

fn skill_header(
    title: String,
    description: Option<&str>,
    active: bool,
    trailing: impl IntoElement,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::skill_tile(40.0, 20.0, active))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(title)
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    text(non_empty_description(description))
                        .text_size(px(13.0))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(trailing)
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

fn skill_metadata_card(
    ui: &Ui,
    skill: Option<&Skill>,
    skill_name: &str,
    doc: &SkillDoc,
    registry: Option<&Registry>,
) -> Option<impl IntoElement + use<>> {
    let presets = skill_presets(registry, skill_name);
    let extra_frontmatter: Vec<(&str, &str)> = doc
        .frontmatter
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "name" | "description"))
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    if skill.is_none() && presets.is_empty() && extra_frontmatter.is_empty() {
        return None;
    }

    let mut meta_card = ui::section_card("Metadata");
    if let Some(skill) = skill {
        meta_card = meta_card.child(ui::kv_custom_row(
            "Central path",
            META_LABEL_WIDTH,
            false,
            crate::paths::row("central path", &skill.path, None),
        ));

        if let Some(src) = skill
            .source_type
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let value = match skill.source_ref.as_deref().filter(|r| !r.trim().is_empty()) {
                Some(reference) => format!("{src} ({reference})"),
                None => src.to_owned(),
            };
            meta_card = meta_card.child(ui::kv_row("Source", META_LABEL_WIDTH, value));
        }
    }

    if !presets.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for (preset_id, preset_name) in presets {
            pills = pills.child(preset_pill(ui, Some(preset_id), preset_name));
        }
        meta_card = meta_card.child(ui::kv_custom_row("Presets", META_LABEL_WIDTH, false, pills));
    }

    if let Some(skill) = skill
        && !skill.tags.is_empty()
    {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for tag in &skill.tags {
            pills = pills.child(
                view()
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::workspace_surface)
                    .child(
                        text(format!("#{tag}"))
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        meta_card = meta_card.child(ui::kv_custom_row("Tags", META_LABEL_WIDTH, false, pills));
    }

    for (field, value) in extra_frontmatter {
        meta_card = meta_card.child(ui::kv_row(field, META_LABEL_WIDTH, value.to_owned()));
    }

    Some(meta_card)
}

fn skill_doc_card(doc: SkillDoc, local_copy: bool) -> impl IntoElement + use<> {
    let mut header = view().flex_row().items_center().gap_2().child(
        text("SKILL.MD")
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground),
    );
    if local_copy {
        header = header.child(ui::pill_badge(
            "LOCAL PROJECT COPY",
            ui::muted_surface,
            ui::muted_foreground,
        ));
    }

    let card = view()
        .p_4()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(ui::border)
        .bg(ui::card_surface)
        .child(header);

    if doc.exists {
        if doc.body.trim().is_empty() {
            card.child(
                text("SKILL.md has no markdown body.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            )
        } else {
            card.child(ui::markdown_view(doc.body))
        }
    } else {
        card.child(
            text("SKILL.md unavailable on disk.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        )
    }
}

fn project_status_card(
    ui: &Ui,
    p: &Project,
    rows: &ProjectItems,
    id: &str,
    row: &ProjectItem,
    status_text: String,
    local_dir: Option<&std::path::Path>,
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
                    .is_some_and(|preset| preset.saved_member(ResourceKind::Skill, id))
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

    if let Some(local) = local_dir {
        card = card.child(ui::kv_custom_row(
            "Project copy",
            META_LABEL_WIDTH,
            false,
            crate::paths::row("project copy path", local, Some(p.root())),
        ));
    }

    if let Some(evaluated) = p.state().skills.get(id) {
        for (label, links) in [
            ("Missing links", &evaluated.missing_links),
            ("Foreign links", &evaluated.foreign_links),
            ("Obsolete links", &evaluated.obsolete_links),
        ] {
            if !links.is_empty() {
                card = card.child(ui::kv_custom_row(
                    label,
                    META_LABEL_WIDTH,
                    true,
                    text(links.join(", "))
                        .text_size(px(12.5))
                        .text_color(ui::warning_foreground),
                ));
            }
        }
    }

    card
}

pub(crate) fn project_skill_page(
    ui: &Ui,
    p: &Project,
    rows: &ProjectItems,
    id: &str,
) -> impl IntoElement + use<> {
    let row = rows
        .get(&ResourceKind::Skill)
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

    let presentation = crate::presentation::ProjectPresentation::from_project(
        p,
        rows,
        &agent_env::mcp::health::HealthMonitor::default(),
    );
    let summary = presentation.row(ResourceKind::Skill, id);
    let status_text = summary
        .map(|s| s.status_label(row, rows))
        .unwrap_or_else(|| row.status(ResourceKind::Skill, rows));
    let review_open = signal(false);
    let proposed = summary.and_then(|s| s.proposed_action);

    let mut trailing = view().flex_row().items_center().gap_2().flex_shrink_0();
    if let Some(chip) = summary.and_then(|s| s.primary_chip) {
        let tooltip = summary
            .and_then(crate::presentation::RowIssueSummary::combined_reasons)
            .unwrap_or_else(|| chip.label.to_owned());
        trailing = trailing.child(crate::presentation::issue_chip(
            Some(&format!("project-skill-detail/{id}/warning")),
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
        Some(crate::presentation::ProposedAction::Review) => {
            let detail = summary
                .and_then(crate::presentation::RowIssueSummary::combined_reasons)
                .unwrap_or_else(|| status_text.clone());
            trailing = trailing.child(ui::repair_button(
                &format!("project-skill-detail/{id}/review"),
                crate::presentation::ProposedAction::Review
                    .label()
                    .to_owned(),
                format!("Review {label}"),
                detail,
                false,
                move || review_open.update(|open| *open = !*open),
            ));
        }
        Some(crate::presentation::ProposedAction::Repair) => {
            let detail = summary
                .and_then(crate::presentation::RowIssueSummary::combined_reasons)
                .unwrap_or_else(|| status_text.clone());
            let repair_ui = ui.clone();
            let repair_id = id.to_owned();
            trailing = trailing.child(ui::repair_button(
                &format!("project-skill-detail/{id}/repair"),
                crate::presentation::ProposedAction::Repair
                    .label()
                    .to_owned(),
                format!("Repair {label}"),
                detail,
                false,
                move || repair_ui.repair_item(ResourceKind::Skill, repair_id.clone()),
            ));
        }
        Some(crate::presentation::ProposedAction::Disable) => {
            let detail = summary
                .and_then(crate::presentation::RowIssueSummary::combined_reasons)
                .unwrap_or_else(|| status_text.clone());
            let disable_ui = ui.clone();
            let disable_id = id.to_owned();
            trailing = trailing.child(ui::repair_button(
                &format!("project-skill-detail/{id}/repair"),
                crate::presentation::ProposedAction::Disable
                    .label()
                    .to_owned(),
                format!("Disable {label}"),
                detail,
                false,
                move || disable_ui.set_item_enabled(ResourceKind::Skill, disable_id.clone(), false),
            ));
        }
        _ => {}
    }
    if row.editable {
        let toggle_ui = ui.clone();
        let toggle_id = id.to_owned();
        trailing = trailing.child(ui::enable_switch(
            &format!("project-skill-detail/{id}"),
            format!("Enable {label}"),
            row.selection.enabled,
            move |value| {
                toggle_ui.set_item_enabled(ResourceKind::Skill, toggle_id.clone(), *value);
            },
        ));
    }

    let evaluated = p.state().skills.get(id);
    let catalog_entry = evaluated.and_then(|s| s.catalog_entry.as_ref());
    let local_dir = p.root().join(".agents/skills").join(id);
    let has_local_dir = local_dir.is_dir();
    let has_local_doc = local_dir.join("SKILL.md").is_file();
    let doc = if has_local_doc {
        parse_skill_md(&local_dir)
    } else if let Some(entry) = catalog_entry {
        parse_skill_md(&entry.path)
    } else {
        SkillDoc {
            exists: false,
            frontmatter: Vec::new(),
            body: String::new(),
        }
    };

    body = body.child(skill_header(
        label,
        row.description.as_deref(),
        row.selection.enabled,
        trailing,
    ));
    if proposed == Some(crate::presentation::ProposedAction::Review) {
        let overwrite_ui = ui.clone();
        let overwrite_id = id.to_owned();
        let skill_diff = catalog_entry
            .map(|entry| crate::review_diff::compare_skill_dirs(&entry.path, &local_dir));
        body = body.child(dynamic(move || {
            if !review_open.get() {
                return view().into_element();
            }
            let overwrite_ui = overwrite_ui.clone();
            let overwrite_id = overwrite_id.clone();
            let mut panel = view()
                .test_id("project-skill-review-bar")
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
                            text("Local edits detected. Overwrite them from the library or keep your local changes.")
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
                                        overwrite_ui
                                            .repair_item(ResourceKind::Skill, overwrite_id.clone());
                                    },
                                )),
                        ),
                );
            if let Some(diff) = &skill_diff {
                panel = panel.child(crate::review_diff::render_skill_diff(diff));
            }
            panel.into_element()
        }));
    }
    body = body.child(project_status_card(
        ui,
        p,
        rows,
        id,
        row,
        status_text,
        has_local_dir.then_some(local_dir.as_path()),
    ));

    if let Some(meta_card) = skill_metadata_card(ui, catalog_entry, id, &doc, p.definitions()) {
        body = body.child(meta_card);
    }

    body = body.child(skill_doc_card(doc, has_local_doc));
    scroll().flex_1().child(body)
}

pub(super) fn detail_page(
    ui: &Ui,
    viewer: &Viewer,
    registry: Option<&Registry>,
    name: &str,
    origin: &Origin,
) -> impl IntoElement + use<> {
    let breadcrumb = match origin {
        Origin::Library => ui::breadcrumb_subpage(
            ui,
            "Library",
            "Skills",
            "Back to Skill Library",
            navigate(ui, Page::Library),
            name.to_owned(),
        )
        .into_element(),
        Origin::Preset(preset_id) => {
            let preset_label = registry
                .and_then(|r| r.presets.get(preset_id))
                .map_or("Preset", |p| p.name.trim())
                .to_owned();
            let back_ui = ui.clone();
            let target_id = preset_id.clone();
            ui::breadcrumb_subpage(
                ui,
                "Presets",
                preset_label,
                "Back to preset",
                move || back_ui.edit(|w| w.request(Destination::Preset(target_id.clone()))),
                name.to_owned(),
            )
            .into_element()
        }
    };

    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(breadcrumb);

    let Some(catalog) = viewer.catalog() else {
        body = body.child(unavailable_card(
            ui,
            viewer
                .error()
                .unwrap_or("Skills Manager catalog is unavailable."),
        ));
        return scroll().flex_1().child(body);
    };

    let Some(skill) = catalog.find_skill(name) else {
        body = body
            .child(
                text(name.to_owned())
                    .text_size(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text("This skill is no longer in the Skills Manager catalog.")
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
            );
        return scroll().flex_1().child(body);
    };

    let doc = parse_skill_md(&skill.path);
    body = body.child(skill_header(
        skill.name.clone(),
        skill.description.as_deref(),
        true,
        ui::pill_badge(
            "READ-ONLY · SKILLS MANAGER",
            ui::muted_surface,
            ui::muted_foreground,
        ),
    ));
    if let Some(meta_card) = skill_metadata_card(ui, Some(skill), &skill.name, &doc, registry) {
        body = body.child(meta_card);
    }
    body = body.child(skill_doc_card(doc, false));

    scroll().flex_1().child(body)
}
