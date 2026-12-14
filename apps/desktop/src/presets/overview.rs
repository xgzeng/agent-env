//! Presets overview page: searchable, filterable 2-column card grid of unified presets.

use agent_env::mcp::registry::{Preset, Registry};
use agent_env::skills_manager::Catalog;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{CompositionFilter, Filter};
use crate::registry::{Delete, Editor};
use crate::{Destination, Ui, action, ui};

const MAX_PREVIEW_PILLS: usize = 6;

#[derive(Clone)]
struct MemberPill {
    label: String,
    is_skill: bool,
    missing: bool,
}

#[derive(Clone)]
struct PresetCardData {
    id: String,
    name: String,
    description: String,
    preset: Preset,
    skill_count: usize,
    mcp_count: usize,
    missing_count: usize,
    pills: Vec<MemberPill>,
    overflow_count: usize,
}

impl PresetCardData {
    fn from_preset(
        id: &str,
        preset: &Preset,
        registry: &Registry,
        catalog: Option<&Catalog>,
    ) -> Self {
        let name = preset.name.trim().to_owned();
        let description = preset
            .description
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .unwrap_or("No description")
            .to_owned();

        let mut all_pills = Vec::with_capacity(preset.skills.len() + preset.mcps.len());
        let mut missing_count = 0usize;

        for skill in &preset.skills {
            let missing = catalog.is_some_and(|cat| cat.find_skill(skill).is_none());
            if missing {
                missing_count += 1;
            }
            all_pills.push(MemberPill {
                label: skill.clone(),
                is_skill: true,
                missing,
            });
        }

        let mut mcp_entries: Vec<(String, bool)> = preset
            .mcps
            .iter()
            .map(|server_id| match registry.servers.get(server_id) {
                Some(server) => (server.display_name("Unnamed server").to_owned(), false),
                None => {
                    let label = if Registry::is_uuid_like(server_id) {
                        "Missing server".to_owned()
                    } else {
                        server_id.clone()
                    };
                    (label, true)
                }
            })
            .collect();
        mcp_entries.sort_by(|(a, _), (b, _)| a.cmp(b));
        for (label, missing) in mcp_entries {
            if missing {
                missing_count += 1;
            }
            all_pills.push(MemberPill {
                label,
                is_skill: false,
                missing,
            });
        }

        let overflow_count = all_pills.len().saturating_sub(MAX_PREVIEW_PILLS);
        all_pills.truncate(MAX_PREVIEW_PILLS);

        Self {
            id: id.to_owned(),
            name,
            description,
            skill_count: preset.skills.len(),
            mcp_count: preset.mcps.len(),
            preset: preset.clone(),
            missing_count,
            pills: all_pills,
            overflow_count,
        }
    }

    fn summary_text(&self) -> String {
        match (self.skill_count, self.mcp_count) {
            (0, 0) => "Empty preset".to_owned(),
            (s, 0) => ui::plural(s, "skill", "skills"),
            (0, m) => ui::plural(m, "MCP server", "MCP servers"),
            (s, m) => format!(
                "{} · {}",
                ui::plural(s, "skill", "skills"),
                ui::plural(m, "MCP server", "MCP servers")
            ),
        }
    }
}

fn member_chip(pill: &MemberPill) -> impl IntoElement + use<> {
    let (bg, fg) = if pill.missing {
        (ui::WARNING_BADGE_SURFACE, ui::WARNING_FOREGROUND)
    } else if pill.is_skill {
        (ui::SUCCESS_SURFACE, ui::SUCCESS_FOREGROUND)
    } else {
        (ui::STDIO_SURFACE, ui::STDIO_FOREGROUND)
    };
    view().px_2().py(px(2.0)).rounded_md().bg(bg).child(
        text(pill.label.clone())
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .truncate(),
    )
}

fn preset_card(ui: &Ui, card: &PresetCardData, stale: bool) -> impl IntoElement + use<> {
    let open_ui = ui.clone();
    let open_id = card.id.clone();
    let edit_ui = ui.clone();
    let edit_id = card.id.clone();
    let delete_ui = ui.clone();
    let delete_id = card.id.clone();
    let is_empty = card.skill_count == 0 && card.mcp_count == 0;

    let top_row = view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(
            button()
                .app_class(ui::PRESSABLE)
                .flex_1()
                .min_w_0()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .rounded_md()
                .accessibility_label(format!("Open preset {}", card.name))
                .on_press(move || {
                    open_ui.edit(|w| w.request(Destination::Preset(open_id.clone())));
                })
                .child(ui::preset_tile(36.0, 18.0, !is_empty))
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(card.name.clone())
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(
                            text(card.description.clone())
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground)
                                .truncate(),
                        ),
                ),
        )
        .child(ui::preset_actions(
            &card.name,
            stale,
            move || {
                edit_ui.edit(|w| w.request(Destination::Preset(edit_id.clone())));
            },
            move || {
                delete_ui.edit(|w| w.confirm_registry_delete(Delete::Preset(delete_id.clone())));
            },
        ));

    let mut members_row = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    if card.pills.is_empty() {
        members_row = members_row.child(
            text("No skills or MCP servers yet")
                .text_size(px(12.0))
                .text_color(|| theme().muted_foreground),
        );
    } else {
        for pill in &card.pills {
            members_row = members_row.child(member_chip(pill));
        }
        if card.overflow_count > 0 {
            members_row = members_row.child(
                view()
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::WORKSPACE_SURFACE)
                    .child(
                        text(format!("+{} more", card.overflow_count))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
    }

    let mut footer = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(card.summary_text())
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(view().flex_1());
    if card.missing_count > 0 {
        footer = footer.child(ui::pill_badge(
            format!("{} missing", card.missing_count),
            ui::WARNING_BADGE_SURFACE,
            ui::WARNING_FOREGROUND,
        ));
    }

    view()
        .key(card.id.clone())
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(top_row)
        .child(members_row)
        .child(footer)
}

fn empty_state_card(ui: &Ui, disabled: bool) -> impl IntoElement + use<> {
    let add_ui = ui.clone();
    let import_ui = ui.clone();
    view()
        .p_6()
        .gap_3()
        .items_center()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(ui::preset_tile(44.0, 22.0, false))
        .child(
            view()
                .items_center()
                .gap_1()
                .child(
                    text("No presets yet")
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text("Group skills and MCP servers into reusable presets for any project.")
                        .text_size(px(13.0))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    button()
                        .app_class(ui::PRESSABLE)
                        .disabled(disabled)
                        .h(px(34.0))
                        .px(px(14.0))
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .rounded_md()
                        .border_1()
                        .border_color(ui::WORKSPACE_BORDER)
                        .bg(ui::WORKSPACE_SURFACE)
                        .on_press(move || super::open_import(&import_ui))
                        .child(ui::import_icon(14.0))
                        .child(
                            text("Import from Skills Manager…")
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM),
                        ),
                )
                .child(
                    button()
                        .app_class(ui::PRESSABLE)
                        .disabled(disabled)
                        .h(px(34.0))
                        .px(px(14.0))
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .border_1()
                        .border_color(ui::WORKSPACE_BORDER)
                        .bg(ui::WORKSPACE_SURFACE)
                        .on_press(move || add_ui.edit(|w| w.request(Destination::AddPreset)))
                        .child(
                            text("Add preset")
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM),
                        ),
                ),
        )
}

pub(crate) fn page(
    ui: &Ui,
    editor: &Editor,
    catalog: Option<&Catalog>,
    import_notice: Option<&str>,
) -> impl IntoElement + use<> {
    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(ui::breadcrumb_root(ui, "Presets"));

    if let Some(error) = editor.error() {
        body = body.child(text(error.to_owned()).role(AccessibilityRole::Alert));
    }
    if editor.stale || editor.registry().is_none() {
        let reload_ui = ui.clone();
        body = body.child(view().items_start().child(action("Reload", move || {
            reload_ui.edit(|w| w.registry.reload())
        })));
    }

    let Some(registry) = editor.registry() else {
        body = body.child(
            text("Presets")
                .text_size(px(24.0))
                .font_weight(FontWeight::SEMIBOLD),
        );
        return scroll().flex_1().child(body);
    };

    let total = registry.presets.len();
    let stale = editor.stale;
    let add_ui = ui.clone();
    let import_ui = ui.clone();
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
                    text("Presets")
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(format!(
                        "{} · shared by every project on this machine",
                        ui::plural(total, "preset", "presets"),
                    ))
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            button()
                .test_id("import-presets")
                .app_class(ui::PRESSABLE)
                .disabled(stale)
                .h(px(34.0))
                .px(px(14.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .on_press(move || super::open_import(&import_ui))
                .child(ui::import_icon(14.0))
                .child(
                    text("Import from Skills Manager…")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM),
                ),
        )
        .child(
            button()
                .app_class(ui::PRESSABLE)
                .disabled(stale)
                .h(px(34.0))
                .px(px(14.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .rounded_md()
                .bg(ui::SAVE_SURFACE)
                .text_color(ui::SAVE_FOREGROUND)
                .on_press(move || add_ui.edit(|w| w.request(Destination::AddPreset)))
                .child(ui::plus_icon(14.0))
                .child(
                    text("Add preset")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        );
    body = body.child(header);

    if let Some(notice) = import_notice {
        body = body.child(ui::alert_banner(
            ui::SUCCESS_SURFACE,
            ui::SUCCESS_FOREGROUND,
            notice.to_owned(),
        ));
    }

    if total == 0 {
        body = body.child(empty_state_card(ui, stale));
        return scroll().flex_1().child(body);
    }

    let mut cards: Vec<PresetCardData> = registry
        .presets
        .iter()
        .map(|(id, preset)| PresetCardData::from_preset(id, preset, registry, catalog))
        .collect();
    cards.sort_by(|a, b| a.name.cmp(&b.name));

    let combined_count = cards
        .iter()
        .filter(|c| c.skill_count > 0 && c.mcp_count > 0)
        .count();
    let skills_only_count = cards
        .iter()
        .filter(|c| c.skill_count > 0 && c.mcp_count == 0)
        .count();
    let mcps_only_count = cards
        .iter()
        .filter(|c| c.skill_count == 0 && c.mcp_count > 0)
        .count();
    let empty_count = cards
        .iter()
        .filter(|c| c.skill_count == 0 && c.mcp_count == 0)
        .count();

    let filter = ui.presets_filter;
    let search_box = ui::search_input(
        "Search presets",
        "Search presets, skills, or servers",
        Some("presets-search"),
        ui::LIBRARY_SURFACE,
        Some(280.0),
        move || filter.get().query,
        move |q| filter.update(|f| f.query = q.to_owned()),
    );

    let chips = dynamic(move || {
        let current = filter.get().composition;
        let mut row = view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(ui::filter_chip(
                format!("All · {total}"),
                current == CompositionFilter::All,
                move || filter.update(|f| f.composition = CompositionFilter::All),
            ))
            .child(ui::filter_chip(
                format!("Skills + MCP · {combined_count}"),
                current == CompositionFilter::Combined,
                move || filter.update(|f| f.composition = CompositionFilter::Combined),
            ))
            .child(ui::filter_chip(
                format!("Skills only · {skills_only_count}"),
                current == CompositionFilter::SkillsOnly,
                move || filter.update(|f| f.composition = CompositionFilter::SkillsOnly),
            ))
            .child(ui::filter_chip(
                format!("MCP only · {mcps_only_count}"),
                current == CompositionFilter::McpsOnly,
                move || filter.update(|f| f.composition = CompositionFilter::McpsOnly),
            ));
        if empty_count > 0 {
            row = row.child(ui::filter_chip(
                format!("Empty · {empty_count}"),
                current == CompositionFilter::Empty,
                move || filter.update(|f| f.composition = CompositionFilter::Empty),
            ));
        }
        row
    });

    body = body.child(
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(search_box)
            .child(chips),
    );

    let card_ui = ui.clone();
    let registry_snapshot = registry.clone();
    body = body.child(dynamic(move || {
        let current = filter.get();
        let matching: Vec<&PresetCardData> = cards
            .iter()
            .filter(|card| current.matches(&card.preset, &registry_snapshot))
            .collect();
        if matching.is_empty() {
            let mut empty = view().flex_row().items_center().gap_3().child(
                text("No matching presets.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            );
            if current.is_active() {
                empty = empty.child(ui::secondary_button("Clear filters", move || {
                    filter.set(Filter::default());
                }));
            }
            return empty.into_element();
        }
        ui::two_col_grid(&matching, |card| preset_card(&card_ui, card, stale)).into_element()
    }));

    scroll().flex_1().child(body)
}
