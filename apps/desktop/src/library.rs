//! Browsing state and controls for project Resources.

use std::collections::{BTreeMap, BTreeSet};

use agent_env::ResourceKind;
use agent_env::mcp::McpTransportType;
use agent_env::mcp::health::{HealthEntry, HealthMonitor};
use agent_env::project::items::{ProjectItem, ProjectItems, StatusFilter};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::dialogs::missing_selection_copy;
use crate::presentation::{
    AllowedControls, ChipTone, IssueChip, ProjectPresentation, ProposedAction, RowIssueSummary,
    issue_chip,
};
use crate::ui::{
    PRESSABLE, ThemeColor, availability_badge, border, card_surface, danger_border,
    danger_foreground, divider, enable_switch, error_surface, library_disclosure,
    library_item_title, muted_foreground, plural, preset_disabled_surface, repair_button,
    resource_type_icon, row_enabled_surface, search_input, secondary_button, secondary_surface,
    transparent, warning_border, warning_foreground, warning_surface, workspace_surface,
};
use crate::{Detail, Project, RegistryPrompt, Ui, action, missing_kind};

const KINDS: [ResourceKind; 3] = [
    ResourceKind::Preset,
    ResourceKind::Skill,
    ResourceKind::McpServer,
];
const STATUSES: [StatusFilter; 4] = [
    StatusFilter::All,
    StatusFilter::Available,
    StatusFilter::ProjectEnabled,
    StatusFilter::DriftedOrNeedRepair,
];

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Preset(String),
    Others,
}

enum VisibleRow<'a> {
    Others,
    Item {
        kind: ResourceKind,
        id: &'a String,
        preset: Option<&'a String>,
    },
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Browse {
    query: String,
    kind: Option<ResourceKind>,
    status: Option<StatusFilter>,
    issues_only: bool,
    search_folded: BTreeSet<Group>,
    folded: BTreeSet<Group>,
}

impl Browse {
    fn collapsed(&self, group: &Group) -> bool {
        let set = if self.query.trim().is_empty() {
            &self.folded
        } else {
            &self.search_folded
        };
        set.contains(group)
    }

    fn toggle_group(&mut self, key: &Group) {
        let set = if self.query.trim().is_empty() {
            &mut self.folded
        } else {
            &mut self.search_folded
        };
        if !set.remove(key) {
            set.insert(key.clone());
        }
    }

    fn matches_status(
        status: Option<StatusFilter>,
        issues_only: bool,
        kind: ResourceKind,
        id: &str,
        row: &ProjectItem,
        presentation: Option<&ProjectPresentation>,
    ) -> bool {
        let wants_issues = issues_only || status == Some(StatusFilter::DriftedOrNeedRepair);
        if wants_issues {
            return presentation
                .and_then(|p| p.row(kind, id))
                .map_or(row.repair || !row.defined, RowIssueSummary::is_affected);
        }
        row.matches(status.unwrap_or(StatusFilter::All))
    }

    fn matches(
        &self,
        kind: ResourceKind,
        id: &str,
        row: &ProjectItem,
        presentation: Option<&ProjectPresentation>,
        query: &str,
    ) -> bool {
        self.kind.is_none_or(|selected| selected == kind)
            && Self::matches_status(self.status, self.issues_only, kind, id, row, presentation)
            && row.label.to_lowercase().contains(query)
    }

    /// Counts matching items per type after search and status filters, ignoring the current type filter.
    fn type_counts(
        &self,
        rows: &ProjectItems,
        presentation: Option<&ProjectPresentation>,
    ) -> BTreeMap<Option<ResourceKind>, usize> {
        let query = self.query.trim().to_lowercase();
        let mut counts = BTreeMap::new();
        let mut total = 0usize;
        for kind in KINDS {
            let count = rows
                .get(&kind)
                .into_iter()
                .flatten()
                .filter(|(id, row)| {
                    Self::matches_status(self.status, self.issues_only, kind, id, row, presentation)
                        && row.label.to_lowercase().contains(&query)
                })
                .count();
            counts.insert(Some(kind), count);
            total += count;
        }
        counts.insert(None, total);
        counts
    }

    /// Counts matching items per status after search and type filters, ignoring the current status filter.
    fn status_counts(
        &self,
        rows: &ProjectItems,
        presentation: Option<&ProjectPresentation>,
    ) -> [(StatusFilter, usize); 4] {
        let query = self.query.trim().to_lowercase();
        STATUSES.map(|status| {
            let mut count = 0usize;
            for kind in KINDS {
                if self.kind.is_some_and(|selected| selected != kind) {
                    continue;
                }
                count += rows
                    .get(&kind)
                    .into_iter()
                    .flatten()
                    .filter(|(id, row)| {
                        Self::matches_status(Some(status), false, kind, id, row, presentation)
                            && row.label.to_lowercase().contains(&query)
                    })
                    .count();
            }
            (status, count)
        })
    }

    fn matching_members<'a>(
        &self,
        rows: &'a ProjectItems,
        presentation: Option<&ProjectPresentation>,
        kind: ResourceKind,
        members: &'a BTreeSet<String>,
        query: &str,
    ) -> Vec<&'a String> {
        members
            .iter()
            .filter(|member| {
                rows.get(&kind)
                    .and_then(|items| items.get(*member))
                    .is_some_and(|child| self.matches(kind, member, child, presentation, query))
            })
            .collect()
    }

    fn visible<'a>(
        &self,
        rows: &'a ProjectItems,
        presentation: Option<&ProjectPresentation>,
    ) -> Vec<VisibleRow<'a>> {
        let query = self.query.trim().to_lowercase();
        let mut result = Vec::new();
        let mut grouped_skills = BTreeSet::new();
        let mut grouped_mcps = BTreeSet::new();

        for (id, row) in rows.get(&ResourceKind::Preset).into_iter().flatten() {
            let (skill_children, mcp_children) = if let Some(preset) = &row.preset {
                grouped_skills.extend(&preset.skills);
                grouped_mcps.extend(&preset.mcps);
                (
                    self.matching_members(
                        rows,
                        presentation,
                        ResourceKind::Skill,
                        &preset.skills,
                        &query,
                    ),
                    self.matching_members(
                        rows,
                        presentation,
                        ResourceKind::McpServer,
                        &preset.mcps,
                        &query,
                    ),
                )
            } else {
                (Vec::new(), Vec::new())
            };

            if self.matches(ResourceKind::Preset, id, row, presentation, &query)
                || !skill_children.is_empty()
                || !mcp_children.is_empty()
            {
                result.push(VisibleRow::Item {
                    kind: ResourceKind::Preset,
                    id,
                    preset: None,
                });
                if !self.collapsed(&Group::Preset(id.clone())) {
                    result.extend(skill_children.into_iter().map(|member| VisibleRow::Item {
                        kind: ResourceKind::Skill,
                        id: member,
                        preset: Some(id),
                    }));
                    result.extend(mcp_children.into_iter().map(|member| VisibleRow::Item {
                        kind: ResourceKind::McpServer,
                        id: member,
                        preset: Some(id),
                    }));
                }
            }
        }

        let mut standalone = Vec::new();
        for (child, grouped) in [
            (ResourceKind::Skill, &grouped_skills),
            (ResourceKind::McpServer, &grouped_mcps),
        ] {
            standalone.extend(
                rows.get(&child)
                    .into_iter()
                    .flatten()
                    .filter(|(id, row)| {
                        !grouped.contains(*id) && self.matches(child, id, row, presentation, &query)
                    })
                    .map(|(id, _)| VisibleRow::Item {
                        kind: child,
                        id,
                        preset: None,
                    }),
            );
        }

        if !standalone.is_empty() {
            result.push(VisibleRow::Others);
            if !self.collapsed(&Group::Others) {
                result.extend(standalone);
            }
        }
        result
    }
}

fn counted_chip(
    test_id: String,
    label: &str,
    count: usize,
    active: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let disabled = count == 0 && !active;
    button()
        .test_id(&test_id)
        .app_class(PRESSABLE)
        .disabled(disabled)
        .h_7()
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(move || {
            if active {
                crate::ui::primary()
            } else {
                border()
            }
        })
        .bg(move || {
            if active {
                crate::ui::primary()
            } else {
                card_surface()
            }
        })
        .text_color(move || {
            if active {
                crate::ui::primary_foreground()
            } else {
                muted_foreground()
            }
        })
        .when(disabled, |b| b.opacity(0.45))
        .on_press(on_press)
        .child(
            text(format!("{label} ({count})"))
                .text_size(px(12.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                }),
        )
}

fn status_chip_label(status: StatusFilter) -> &'static str {
    match status {
        StatusFilter::All => "All",
        StatusFilter::ProjectEnabled => "Enabled",
        StatusFilter::Available => "Available",
        StatusFilter::DriftedOrNeedRepair => "Needs attention",
    }
}

fn type_chip_label(kind: Option<ResourceKind>) -> &'static str {
    match kind {
        None => "All",
        Some(ResourceKind::Preset) => "Presets",
        Some(ResourceKind::Skill) => "Skills",
        Some(ResourceKind::McpServer) => "MCP Servers",
    }
}

fn project_issues_banner(
    ui: &Ui,
    browse: Signal<Browse>,
    presentation: &ProjectPresentation,
    rows: &ProjectItems,
) -> Option<AnyElement> {
    if !presentation.has_banner() {
        return None;
    }
    let affected = presentation.affected_count();
    let is_danger = presentation.project_alert.is_some()
        || !presentation.non_row_blockers.is_empty()
        || presentation
            .rows
            .values()
            .any(|r| r.primary_chip.is_some_and(|c| c.tone == ChipTone::Danger));
    let (bg, border_col, fg): (ThemeColor, ThemeColor, ThemeColor) = if is_danger {
        (error_surface, danger_border, danger_foreground)
    } else {
        (warning_surface, warning_border, warning_foreground)
    };

    let mut banner = view()
        .test_id("project-issues-banner")
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(border_col)
        .bg(bg);

    if let Some(alert) = &presentation.project_alert {
        let reload = ui.clone();
        banner = banner.child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text(alert.message.clone())
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg),
                )
                .child(secondary_button("Reload", move || {
                    reload.edit(|w| {
                        if let Some(project) = w.project_mut() {
                            w.message = project.refresh().err().unwrap_or_default();
                        }
                    })
                })),
        );
    }

    if affected > 0 {
        let summary = format!(
            "{} need attention in this project.",
            plural(affected, "resource", "resources")
        );
        let eligible_count = presentation.eligible_repair_keys().len();
        let repair_all_btn = (eligible_count > 0).then(|| {
            let repair_ui = ui.clone();
            let pres_for_batch = presentation.clone();
            button()
                .test_id("project-repair-all")
                .app_class(PRESSABLE)
                .h(px(28.0))
                .px(px(10.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(warning_border)
                .bg(card_surface)
                .on_press(move || {
                    repair_ui.edit(|w| {
                        let req = w
                            .project()
                            .and_then(|p| pres_for_batch.repair_all_request(p));
                        if let Some(req) = req {
                            w.apply(req);
                        }
                    });
                })
                .child(
                    text(format!("Repair all ({eligible_count})"))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
        });
        banner = banner.child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text(summary)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(repair_all_btn)
                        .child(dynamic(move || {
                            let only = browse.get().issues_only;
                            button()
                                .test_id("project-show-only-issues")
                                .app_class(PRESSABLE)
                                .h(px(28.0))
                                .px(px(10.0))
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .border_1()
                                .border_color(border)
                                .bg(card_surface)
                                .on_press(move || {
                                    browse.update(|b| b.issues_only = !b.issues_only);
                                })
                                .child(
                                    text(if only {
                                        "Show all resources"
                                    } else {
                                        "Show only issues"
                                    })
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM),
                                )
                        })),
                ),
        );
    }

    for blocker in &presentation.non_row_blockers {
        banner = banner.child(
            text(blocker.message().to_owned())
                .text_size(px(12.5))
                .text_color(fg),
        );
    }

    for (kind, missing) in [
        (ResourceKind::McpServer, &presentation.missing_servers),
        (ResourceKind::Preset, &presentation.missing_presets),
    ] {
        let count = missing.len();
        if !missing.is_empty() {
            let copy = missing_selection_copy(kind, count);
            let confirm = ui.clone();
            let missing_ids = missing.clone();
            banner = banner.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        text(format!("{count} missing {}", missing_kind(kind)))
                            .text_size(px(12.5))
                            .text_color(fg),
                    )
                    .child(action(copy.action_label, move || {
                        confirm.edit(|w| {
                            if w.prompt.is_none() && w.registry_prompt.is_none() {
                                w.registry_prompt =
                                    Some(RegistryPrompt::Missing(kind, missing_ids.clone()));
                            }
                        })
                    })),
            );
        }
        if let Some(items) = rows.get(&kind) {
            let unresolved = items
                .values()
                .filter(|row| !row.defined && !row.registry_unavailable)
                .count();
            if presentation.project_alert.is_none() && unresolved > count {
                banner = banner.child(
                    text(format!(
                        "{} other unresolved {}",
                        unresolved - count,
                        missing_kind(kind)
                    ))
                    .text_size(px(12.0))
                    .text_color(muted_foreground),
                );
            }
        }
    }

    Some(banner.into_element())
}

fn library_toolbar(
    browse: Signal<Browse>,
    rows: &ProjectItems,
    presentation: &ProjectPresentation,
) -> impl IntoElement + use<> {
    let state = browse.get();
    let type_counts = state.type_counts(rows, Some(presentation));
    let status_counts = state.status_counts(rows, Some(presentation));
    let active_status = if state.issues_only {
        StatusFilter::DriftedOrNeedRepair
    } else {
        state.status.unwrap_or(StatusFilter::All)
    };

    let mut type_row = view().flex_row().flex_wrap().items_center().gap_1();
    for kind_opt in [
        None,
        Some(ResourceKind::Preset),
        Some(ResourceKind::Skill),
        Some(ResourceKind::McpServer),
    ] {
        let count = type_counts.get(&kind_opt).copied().unwrap_or(0);
        let active = state.kind == kind_opt;
        type_row = type_row.child(counted_chip(
            format!("filter-type-{}", type_chip_label(kind_opt)),
            type_chip_label(kind_opt),
            count,
            active,
            move || {
                browse.update(|b| {
                    b.kind = if b.kind == kind_opt { None } else { kind_opt };
                });
            },
        ));
    }

    let mut status_row = view().flex_row().flex_wrap().items_center().gap_1();
    for (status, count) in status_counts {
        let active = active_status == status;
        status_row = status_row.child(counted_chip(
            format!("filter-status-{}", status_chip_label(status)),
            status_chip_label(status),
            count,
            active,
            move || {
                browse.update(|b| {
                    if status == StatusFilter::All || (active && status != StatusFilter::All) {
                        b.status = None;
                        b.issues_only = false;
                    } else if status == StatusFilter::DriftedOrNeedRepair {
                        b.status = Some(status);
                        b.issues_only = true;
                    } else {
                        b.status = Some(status);
                        b.issues_only = false;
                    }
                });
            },
        ));
    }

    view().gap_2().child(
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(type_row)
            .child(status_row),
    )
}

fn others_header(expanded: bool, browse: Signal<Browse>) -> impl IntoElement + use<> {
    button()
        .key("others")
        .test_id("others/expand")
        .app_class(PRESSABLE)
        .flex_row()
        .items_center()
        .px(px(10.0))
        .py(px(5.0))
        .rounded_lg()
        .bg(AdaptiveColor::TRANSPARENT)
        .expanded(expanded)
        .accessibility_label("Others")
        .on_press(move || browse.update(|b| b.toggle_group(&Group::Others)))
        .gap(px(6.0))
        .text_color(|| theme().muted_foreground)
        .child(library_disclosure(expanded))
        .child(
            text("OTHERS")
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

struct RowAction {
    kind: ProposedAction,
    label: String,
    detail: String,
}

struct RowViewModel<'a> {
    kind: ResourceKind,
    id: &'a String,
    parent: Option<&'a String>,
    row: &'a ProjectItem,
    prefix: String,
    label: String,
    title: String,
    preset: bool,
    enabled: bool,
    description: Option<String>,
    chip: Option<IssueChip>,
    reason: Option<String>,
    action: Option<RowAction>,
    controls: AllowedControls,
}

impl<'a> RowViewModel<'a> {
    fn build(
        rows: &'a ProjectItems,
        presentation: &'a ProjectPresentation,
        kind: ResourceKind,
        id: &'a String,
        parent: Option<&'a String>,
    ) -> Self {
        let row = &rows[&kind][id];
        let prefix = format!("{kind:?}/{}/{id}", parent.map(String::as_str).unwrap_or(""));
        let change = parent
            .and_then(|key| rows[&ResourceKind::Preset][key].preset.as_ref())
            .map_or("", |data| data.change_label(kind, id));
        let title = format!("{}{change}", row.label);
        let label = format!("{title} · {}", kind.label());
        let preset = kind.is_preset();
        let enabled = row.selection.enabled;
        let summary = presentation.row(kind, id);
        let chip = summary.and_then(|s| s.primary_chip);
        let reason = summary.and_then(RowIssueSummary::combined_reasons);
        let controls = summary.map(|s| s.controls).unwrap_or(AllowedControls {
            can_toggle: row.editable,
            ..AllowedControls::default()
        });
        let action = summary.and_then(|s| {
            let proposed = s.proposed_action?;
            match proposed {
                ProposedAction::Repair
                | ProposedAction::UpdatePreset
                | ProposedAction::Review
                | ProposedAction::Disable => Some(RowAction {
                    kind: proposed,
                    label: proposed.label().to_owned(),
                    detail: s
                        .combined_reasons()
                        .unwrap_or_else(|| proposed.label().to_owned()),
                }),
                ProposedAction::Recheck => None,
            }
        });
        let description = row.description.clone().or_else(|| {
            (kind == ResourceKind::McpServer && !row.defined && !row.registry_unavailable)
                .then(|| "Not found in MCP Library".to_owned())
        });
        Self {
            kind,
            id,
            parent,
            row,
            prefix,
            title,
            label,
            preset,
            enabled,
            description,
            chip,
            reason,
            action,
            controls,
        }
    }

    fn needs_warning_surface(&self) -> bool {
        self.chip.is_some()
    }

    fn background(&self) -> ThemeColor {
        if self.needs_warning_surface() {
            warning_surface
        } else if self.preset {
            if self.enabled {
                secondary_surface
            } else {
                preset_disabled_surface
            }
        } else if self.enabled {
            row_enabled_surface
        } else {
            transparent
        }
    }
}

fn item_row(
    ui: &Ui,
    browse: Signal<Browse>,
    state: &Browse,
    rows: &ProjectItems,
    transport: Option<McpTransportType>,
    health: Option<&HealthEntry>,
    vm: RowViewModel<'_>,
) -> impl IntoElement + use<> {
    let has_warning = vm.needs_warning_surface();
    let mut line = view()
        .key(vm.prefix.clone())
        .test_id(&vm.prefix)
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(10.0))
        .py(px(6.0))
        .rounded_lg()
        .bg(vm.background())
        .when(has_warning, |r| r.border_1().border_color(warning_border));

    if vm.preset
        && vm
            .row
            .preset
            .as_ref()
            .is_some_and(|preset| !preset.is_empty())
    {
        let key = Group::Preset(vm.id.clone());
        let folded = state.collapsed(&key);
        line = line.child(
            button()
                .app_class(PRESSABLE)
                .w_6()
                .h_6()
                .rounded_md()
                .items_center()
                .justify_center()
                .text_color(|| theme().muted_foreground)
                .expanded(!folded)
                .test_id(&format!("{}/expand", vm.prefix))
                .accessibility_label(format!(
                    "{} {}",
                    if folded { "Expand" } else { "Collapse" },
                    vm.label
                ))
                .on_press(move || browse.update(|b| b.toggle_group(&key)))
                .child(library_disclosure(!folded)),
        );
    } else if vm.preset {
        line = line.child(view().w_6().flex_shrink_0());
    }

    let selection_note = (!vm.preset).then(|| {
        crate::presentation::describe_selection_source(vm.kind, vm.id, vm.row, rows).summary
    });
    let summary = vm
        .description
        .as_deref()
        .into_iter()
        .chain(selection_note.as_deref())
        .chain(vm.chip.map(|c| c.label))
        .chain(vm.reason.as_deref())
        .collect::<Vec<_>>()
        .join(". ");
    let inspect = ui.clone();
    let item_id = vm.id.clone();
    let kind = vm.kind;

    let control = if vm.controls.can_toggle {
        let workspace = ui.clone();
        let id = vm.id.clone();
        let parent_label = vm.parent.and_then(|parent_id| {
            rows.get(&ResourceKind::Preset)?
                .get(parent_id)
                .map(|parent| parent.label.as_str())
        });
        let control_label = parent_label.map_or_else(
            || vm.label.clone(),
            |preset| format!("{} in {preset}", vm.label),
        );
        enable_switch(
            &format!("{}/enabled", vm.prefix),
            control_label,
            vm.enabled,
            move |value| {
                workspace.set_item_enabled(kind, id.clone(), *value);
            },
        )
        .into_element()
    } else {
        text("—")
            .w_14()
            .flex_shrink_0()
            .text_center()
            .into_element()
    };

    let repair_control = vm.action.map(|action| {
        let action_ui = ui.clone();
        let action_id = vm.id.clone();
        let action_kind = action.kind;
        let a11y_label = format!("{} {}", action.label, vm.label);
        repair_button(
            &format!("{}/repair", vm.prefix),
            action.label,
            a11y_label,
            action.detail,
            true,
            move || match action_kind {
                ProposedAction::Disable => {
                    action_ui.set_item_enabled(kind, action_id.clone(), false);
                }
                ProposedAction::Review => {
                    action_ui.edit(|w| w.set_detail(Some(Detail::Item(kind, action_id.clone()))));
                }
                ProposedAction::Repair | ProposedAction::UpdatePreset | ProposedAction::Recheck => {
                    action_ui.repair_item(kind, action_id.clone());
                }
            },
        )
    });

    let show_availability =
        health.filter(|_| vm.chip.is_none_or(|chip| chip.label != "Unavailable"));

    let chip_el = vm.chip.map(|chip| {
        let chip_id = format!("{}/warning", vm.prefix);
        let tooltip = vm.reason.clone().unwrap_or_else(|| chip.label.to_owned());
        issue_chip(Some(&chip_id), chip, tooltip)
    });

    let row_el = line
        .child(resource_type_icon(kind, transport, vm.enabled))
        .child(
            button()
                .app_class(PRESSABLE)
                .flex_1()
                .min_w_0()
                .flex_row()
                .items_center()
                .gap_2()
                .rounded_sm()
                .test_id(&format!("{}/details", vm.prefix))
                .accessibility_label(format!("Details for {}", vm.label))
                .when(!summary.is_empty(), |item| {
                    item.accessibility_description(summary)
                })
                .on_press(move || {
                    inspect.edit(|w| w.set_detail(Some(Detail::Item(kind, item_id.clone()))));
                })
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.0))
                        .child(library_item_title(vm.title, vm.preset, vm.enabled))
                        .child(vm.description.map(|description| {
                            text(description)
                                .text_size(px(12.0))
                                .text_color(muted_foreground)
                                .truncate()
                        })),
                )
                .child(show_availability.map(|entry| {
                    availability_badge(entry, Some(&format!("{}/availability", vm.prefix)))
                }))
                .child(chip_el),
        )
        .child(repair_control)
        .child(control);

    if !vm.preset {
        view()
            .ml_5()
            .pl(px(14.0))
            .border_l_1()
            .border_color(divider)
            .child(row_el)
            .into_element()
    } else {
        row_el.into_element()
    }
}

pub(crate) fn panel(
    ui: &Ui,
    project: &Project,
    health: &HealthMonitor,
) -> impl IntoElement + use<> {
    let browse = ui.browse;
    let mut rows = project.items();
    for kind in [ResourceKind::McpServer, ResourceKind::Preset] {
        if let Some(items) = rows.get_mut(&kind) {
            for (id, row) in items {
                row.label = project.mcp_label(kind, id).to_owned();
            }
        }
    }
    let presentation = ProjectPresentation::from_project(project, &rows, health);
    let issues_banner = project_issues_banner(ui, browse, &presentation, &rows);
    let enabled_health: BTreeMap<String, HealthEntry> = project
        .enabled_mcp_servers()
        .into_iter()
        .filter_map(|(id, srv)| {
            health
                .get(id, &srv.connection)
                .map(|entry| (id.to_owned(), entry.clone()))
        })
        .collect();
    let server_transports: BTreeMap<String, McpTransportType> = project
        .definitions()
        .map(|reg| {
            reg.mcp_servers
                .iter()
                .map(|(id, srv)| (id.clone(), srv.connection.transport()))
                .collect()
        })
        .unwrap_or_default();

    let ui = ui.clone();
    view()
        .gap(px(10.0))
        .p(px(14.0))
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(card_surface)
        .child(issues_banner)
        // Keep the input mounted while counts and results change.
        .child(search_input(
            "Search Resources",
            "Search…",
            Some("resources-search"),
            workspace_surface,
            None,
            move || browse.get().query,
            move |query| {
                browse.update(|b| {
                    b.query = query.to_owned();
                    b.search_folded.clear();
                })
            },
        ))
        .child(dynamic(move || {
            let state = browse.get();
            let toolbar = library_toolbar(browse, &rows, &presentation);
            let mut list = view().gap_1();
            let visible = state.visible(&rows, Some(&presentation));
            if visible.is_empty() {
                return view()
                    .gap(px(10.0))
                    .child(toolbar)
                    .child(list.child(text("No matching resources.").p_2()));
            }
            for entry in visible {
                match entry {
                    VisibleRow::Others => {
                        list = list.child(others_header(!state.collapsed(&Group::Others), browse));
                    }
                    VisibleRow::Item { kind, id, preset } => {
                        let vm = RowViewModel::build(&rows, &presentation, kind, id, preset);
                        let transport = (kind == ResourceKind::McpServer)
                            .then(|| server_transports.get(id).copied())
                            .flatten();
                        let row_health = (kind == ResourceKind::McpServer && vm.enabled)
                            .then(|| enabled_health.get(id))
                            .flatten();
                        list = list.child(item_row(
                            &ui, browse, &state, &rows, transport, row_health, vm,
                        ));
                    }
                }
            }
            view().gap(px(10.0)).child(toolbar).child(list)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_env::project::items::PresetData;

    fn row(label: &str, preset: Option<PresetData>) -> ProjectItem {
        ProjectItem {
            label: label.into(),
            description: None,
            selection: Default::default(),
            defined: true,
            registry_unavailable: false,
            editable: true,
            repair: false,
            targets: Default::default(),
            skill_status: None,
            preset,
        }
    }

    #[test]
    fn unified_preset_groups_both_member_types_and_obeys_filters() {
        let rows: ProjectItems = [
            (
                ResourceKind::Preset,
                [(
                    "Research".into(),
                    row(
                        "Research",
                        Some(PresetData {
                            registry_id: Some("research".into()),
                            skills: ["notes".into()].into(),
                            mcps: ["lookup".into()].into(),
                            ..Default::default()
                        }),
                    ),
                )]
                .into(),
            ),
            (
                ResourceKind::Skill,
                [("notes".into(), row("notes", None))].into(),
            ),
            (
                ResourceKind::McpServer,
                [("lookup".into(), row("lookup", None))].into(),
            ),
        ]
        .into();
        let mut browse = Browse::default();
        let visible = browse.visible(&rows, None);
        assert!(matches!(
            visible.as_slice(),
            [
                VisibleRow::Item {
                    kind: ResourceKind::Preset,
                    ..
                },
                VisibleRow::Item {
                    kind: ResourceKind::Skill,
                    preset: Some(_),
                    ..
                },
                VisibleRow::Item {
                    kind: ResourceKind::McpServer,
                    preset: Some(_),
                    ..
                },
            ]
        ));
        browse.kind = Some(ResourceKind::McpServer);
        assert!(matches!(
            browse.visible(&rows, None).as_slice(),
            [
                VisibleRow::Item {
                    kind: ResourceKind::Preset,
                    ..
                },
                VisibleRow::Item {
                    kind: ResourceKind::McpServer,
                    preset: Some(_),
                    ..
                },
            ]
        ));
        browse.toggle_group(&Group::Preset("Research".into()));
        assert_eq!(browse.visible(&rows, None).len(), 1);
    }

    #[test]
    fn show_only_issues_filters_to_affected_rows_while_banner_keeps_project_total() {
        let mut rows: ProjectItems = [
            (
                ResourceKind::Skill,
                [
                    ("healthy".into(), row("healthy", None)),
                    (
                        "modified".into(),
                        ProjectItem {
                            repair: true,
                            skill_status: Some(agent_env::project::SkillStatus::EnabledModified),
                            ..row("modified", None)
                        },
                    ),
                ]
                .into(),
            ),
            (
                ResourceKind::McpServer,
                [(
                    "missing-srv".into(),
                    ProjectItem {
                        defined: false,
                        ..row("missing-srv", None)
                    },
                )]
                .into(),
            ),
        ]
        .into();
        rows.get_mut(&ResourceKind::Skill)
            .unwrap()
            .get_mut("modified")
            .unwrap()
            .selection
            .enabled = true;
        rows.get_mut(&ResourceKind::McpServer)
            .unwrap()
            .get_mut("missing-srv")
            .unwrap()
            .selection
            .enabled = true;

        let status = agent_env::project::ProjectStatus {
            warnings: Vec::new(),
            hard_blockers: Vec::new(),
            mcp: None,
        };
        let pres = ProjectPresentation::from_inputs(crate::presentation::PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&agent_env::registry::RegistryLoad::Loaded(
                std::sync::Arc::default(),
            )),
            registry_alert_message: None,
            missing_servers: ["missing-srv".into()].into(),
            missing_presets: Default::default(),
            server_connections: &Default::default(),
            server_entry_keys: &Default::default(),
            repair_details: &Default::default(),
            health_entries: &Default::default(),
        });

        // Banner reflects whole project (2 affected) even when search narrows visible rows.
        assert_eq!(pres.affected_count(), 2);
        let mut browse = Browse {
            query: "healthy".into(),
            ..Browse::default()
        };
        assert_eq!(browse.visible(&rows, Some(&pres)).len(), 2); // Others + healthy
        assert_eq!(pres.affected_count(), 2);

        // Show only issues hides healthy rows and reveals both affected rows.
        browse.query.clear();
        browse.issues_only = true;
        let only_issues = browse.visible(&rows, Some(&pres));
        assert_eq!(only_issues.len(), 3); // Others + modified + missing-srv

        // Missing MCP server uses "Not found in MCP Library" and Modified uses "Review…".
        let modified_id = "modified".to_owned();
        let modified_vm =
            RowViewModel::build(&rows, &pres, ResourceKind::Skill, &modified_id, None);
        assert_eq!(
            modified_vm.action.as_ref().map(|a| a.label.as_str()),
            Some("Review…")
        );
        let missing_id = "missing-srv".to_owned();
        let missing_vm =
            RowViewModel::build(&rows, &pres, ResourceKind::McpServer, &missing_id, None);
        assert_eq!(
            missing_vm.description.as_deref(),
            Some("Not found in MCP Library")
        );

        // Counted filter groups compute counts after search and other groups, ignoring current group.
        let filtered = Browse {
            kind: Some(ResourceKind::Skill),
            status: Some(StatusFilter::DriftedOrNeedRepair),
            issues_only: true,
            ..Browse::default()
        };
        let type_counts = filtered.type_counts(&rows, Some(&pres));
        assert_eq!(type_counts[&Some(ResourceKind::Skill)], 1);
        assert_eq!(type_counts[&Some(ResourceKind::McpServer)], 1);
        assert_eq!(type_counts[&Some(ResourceKind::Preset)], 0);
        assert_eq!(type_counts[&None], 2);

        let status_counts = filtered.status_counts(&rows, Some(&pres));
        assert_eq!(
            status_counts
                .iter()
                .find(|(s, _)| *s == StatusFilter::All)
                .map(|(_, c)| *c),
            Some(2)
        );
        assert_eq!(
            status_counts
                .iter()
                .find(|(s, _)| *s == StatusFilter::DriftedOrNeedRepair)
                .map(|(_, c)| *c),
            Some(1)
        );
    }
}
