//! Read-only skill detail page, skill preset view, and shared preset skills card.

use agent_env::hash::{SkillDoc, parse_skill_md};
use agent_env::mcp::registry::Registry;
use agent_env::skills_manager::{Catalog, SkillInfo};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{
    Origin, Page, Viewer, navigate, non_empty_description, readonly_page_header, unavailable_card,
};
use crate::{Destination, Ui, registry, ui};

const META_LABEL_WIDTH: f32 = 136.0;

fn skill_metadata_card(
    ui: &Ui,
    skill: &SkillInfo,
    doc: &SkillDoc,
    registry: Option<&Registry>,
) -> impl IntoElement + use<> {
    let mut meta_card = ui::section_card("Metadata").child(ui::kv_row(
        "Central path",
        META_LABEL_WIDTH,
        skill.path.display().to_string(),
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

    if !skill.presets.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for preset_name in &skill.presets {
            let open_ui = ui.clone();
            let target_name = preset_name.clone();
            let mcp_match = registry.and_then(|r| {
                r.presets.iter().find_map(|(id, p)| {
                    (p.name.as_deref() == Some(target_name.as_str())).then(|| id.clone())
                })
            });
            pills = pills.child(
                button()
                    .app_class(ui::PRESSABLE)
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::PRESET_SURFACE)
                    .accessibility_label(format!("Open preset {preset_name}"))
                    .on_press(move || {
                        let destination = match &mcp_match {
                            Some(id) => Destination::Registry(registry::Page::Preset(id.clone())),
                            None => Destination::Skills(Page::Preset(target_name.clone())),
                        };
                        open_ui.edit(|w| w.request(destination));
                    })
                    .child(
                        text(preset_name.clone())
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ui::STDIO_FOREGROUND),
                    ),
            );
        }
        meta_card = meta_card.child(ui::kv_custom_row("Presets", META_LABEL_WIDTH, false, pills));
    }

    if !skill.tags.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for tag in &skill.tags {
            pills = pills.child(
                view()
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::WORKSPACE_SURFACE)
                    .child(
                        text(format!("#{tag}"))
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        meta_card = meta_card.child(ui::kv_custom_row("Tags", META_LABEL_WIDTH, false, pills));
    }

    if skill.deployed_to.is_empty() {
        meta_card = meta_card.child(ui::kv_row(
            "Global deployments",
            META_LABEL_WIDTH,
            "None".into(),
        ));
    } else {
        let mut agents_row = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for agent_key in &skill.deployed_to {
            let display_name = agent_env::agent::display_name(agent_key);
            agents_row = agents_row.child(ui::agent_badge(agent_key, display_name));
        }
        meta_card = meta_card.child(ui::kv_custom_row(
            "Global deployments",
            META_LABEL_WIDTH,
            false,
            agents_row,
        ));
    }

    for (field, value) in doc
        .frontmatter
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "name" | "description"))
    {
        meta_card = meta_card.child(ui::kv_row(field, META_LABEL_WIDTH, value.clone()));
    }

    meta_card
}

fn skill_doc_card(doc: SkillDoc) -> impl IntoElement + use<> {
    let doc_card = ui::section_card("SKILL.md");
    if doc.exists {
        if doc.body.trim().is_empty() {
            doc_card.child(
                text("SKILL.md has no markdown body.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            )
        } else {
            doc_card.child(ui::markdown_view(doc.body))
        }
    } else {
        doc_card.child(
            text("SKILL.md unavailable on disk.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        )
    }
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
        Origin::SkillPreset(preset_name) => ui::breadcrumb_subpage(
            ui,
            "Presets",
            preset_name.clone(),
            "Back to preset",
            navigate(ui, Page::Preset(preset_name.clone())),
            name.to_owned(),
        )
        .into_element(),
        Origin::McpPreset(mcp_id) => {
            let preset_label = registry
                .and_then(|r| r.presets.get(mcp_id))
                .map(|p| p.display_name("Unnamed preset"))
                .unwrap_or("Unnamed preset")
                .to_owned();
            let back_ui = ui.clone();
            let target_id = mcp_id.clone();
            ui::breadcrumb_subpage(
                ui,
                "Presets",
                preset_label,
                "Back to preset",
                move || {
                    back_ui.edit(|w| {
                        w.request(Destination::Registry(registry::Page::Preset(
                            target_id.clone(),
                        )))
                    })
                },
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
    body = body
        .child(readonly_page_header(
            ui::skill_tile(40.0, 20.0, true),
            skill.name.clone(),
            skill.description.as_deref(),
        ))
        .child(skill_metadata_card(ui, skill, &doc, registry))
        .child(skill_doc_card(doc));

    scroll().flex_1().child(body)
}

pub(crate) fn read_only_skills_card(
    ui: &Ui,
    catalog: &Catalog,
    preset_name: &str,
    origin: Origin,
) -> impl IntoElement + use<> {
    let mut members: Vec<&SkillInfo> = catalog
        .skills
        .iter()
        .filter(|s| s.presets.iter().any(|p| p == preset_name))
        .collect();
    members.sort_by(|a, b| a.name.cmp(&b.name));

    let mut card = view()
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
                    text("Skills")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    ui::plural(members.len(), "skill", "skills"),
                    ui::SUCCESS_SURFACE,
                    ui::SUCCESS_FOREGROUND,
                ))
                .child(view().flex_1())
                .child(
                    text("Managed in Skills Manager")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if members.is_empty() {
        card = card.child(
            view().p_4().child(
                text("No skills in this Skills Manager preset.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            ),
        );
    } else {
        let len = members.len();
        for (idx, skill) in members.into_iter().enumerate() {
            let skill_name = skill.name.clone();
            let description = non_empty_description(skill.description.as_deref());
            let is_global = !skill.deployed_to.is_empty();
            let row_nav = navigate(
                ui,
                Page::Skill {
                    name: skill_name.clone(),
                    origin: origin.clone(),
                },
            );
            card = card.child(
                button()
                    .app_class(ui::PRESSABLE)
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .accessibility_label(format!("Inspect skill {skill_name}"))
                    .when(idx + 1 < len, |r| {
                        r.border_b_1().border_color(ui::CARD_DIVIDER)
                    })
                    .on_press(row_nav)
                    .child(ui::skill_tile(32.0, 16.0, true))
                    .child(
                        view()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                text(skill_name)
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(
                                text(description)
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .child(is_global.then(|| {
                        ui::pill_badge("GLOBAL", ui::SUCCESS_SURFACE, ui::SUCCESS_FOREGROUND)
                    })),
            );
        }
    }
    card
}

pub(super) fn preset_page(ui: &Ui, viewer: &Viewer, preset_name: &str) -> impl IntoElement + use<> {
    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(ui::breadcrumb(ui, "Presets", preset_name.to_owned()));

    let Some(catalog) = viewer.catalog() else {
        body = body.child(unavailable_card(
            ui,
            viewer
                .error()
                .unwrap_or("Skills Manager catalog is unavailable."),
        ));
        return scroll().flex_1().child(body);
    };

    let Some(preset) = catalog.find_preset(preset_name) else {
        body = body
            .child(
                text(preset_name.to_owned())
                    .text_size(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text("This preset is no longer in the Skills Manager catalog.")
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
            );
        return scroll().flex_1().child(body);
    };

    body = body
        .child(readonly_page_header(
            ui::preset_header_tile(),
            preset.name.clone(),
            preset.description.as_deref(),
        ))
        .child(read_only_skills_card(
            ui,
            catalog,
            &preset.name,
            Origin::SkillPreset(preset.name.clone()),
        ));

    scroll().flex_1().child(body)
}
