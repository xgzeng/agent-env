//! Browsing state and controls for the project Library.

use std::collections::{BTreeMap, BTreeSet};

use agent_env::ResourceKind;
use agent_env::mcp::health::{HealthEntry, HealthMonitor};
use agent_env::project::items::{ProjectItem, ProjectItems, StatusFilter};
use nsh_base::{SelectItem, button, theme};
use nsh_core::prelude::*;

use crate::ui::{
    CARD_DIVIDER, LIBRARY_SURFACE, PRESET_DISABLED_SURFACE, PRESET_SURFACE, PRESSABLE,
    ROW_ENABLED_SURFACE, WARNING_BORDER, WARNING_FOREGROUND, WARNING_SURFACE, WORKSPACE_BORDER,
    WORKSPACE_SURFACE, availability_badge, enable_switch, filter_select, library_disclosure,
    library_item_title, library_kind_badge, library_warning, repair_button, repair_button_label,
    search_input,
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

    fn matches(&self, kind: ResourceKind, row: &ProjectItem, query: &str) -> bool {
        self.kind.is_none_or(|selected| selected == kind)
            && row.matches(self.status.unwrap_or(StatusFilter::All))
            && row.label.to_lowercase().contains(query)
    }

    fn matching_members<'a>(
        &self,
        rows: &'a ProjectItems,
        kind: ResourceKind,
        members: &'a BTreeSet<String>,
        query: &str,
    ) -> Vec<&'a String> {
        members
            .iter()
            .filter(|member| {
                rows.get(&kind)
                    .and_then(|items| items.get(*member))
                    .is_some_and(|child| self.matches(kind, child, query))
            })
            .collect()
    }

    fn visible<'a>(&self, rows: &'a ProjectItems) -> Vec<VisibleRow<'a>> {
        let query = self.query.trim().to_lowercase();
        let mut result = Vec::new();
        let mut grouped_skills = BTreeSet::new();
        let mut grouped_mcps = BTreeSet::new();

        for (id, row) in rows.get(&ResourceKind::Preset).into_iter().flatten() {
            let (skill_children, mcp_children) = if let Some(preset) = &row.preset {
                grouped_skills.extend(&preset.skills);
                grouped_mcps.extend(&preset.mcps);
                (
                    self.matching_members(rows, ResourceKind::Skill, &preset.skills, &query),
                    self.matching_members(rows, ResourceKind::McpServer, &preset.mcps, &query),
                )
            } else {
                (Vec::new(), Vec::new())
            };

            if self.matches(ResourceKind::Preset, row, &query)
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
                    .filter(|(id, row)| !grouped.contains(*id) && self.matches(child, row, &query))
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

fn filter(
    label: &'static str,
    choices: Vec<&'static str>,
    current: impl Fn() -> &'static str + Copy + 'static,
    change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let items = choices
        .into_iter()
        .map(|name| SelectItem::new(name, name))
        .collect();
    filter_select(
        label,
        items,
        WORKSPACE_SURFACE,
        false,
        move || Some(SharedString::from(current())),
        move || format!("{label} · {} ▾", current()),
        change,
    )
}

fn mcp_status_banner(
    ui: &Ui,
    project: &Project,
    rows: &mut ProjectItems,
) -> impl IntoElement + use<> {
    let mut mcp_status = view().gap_2();
    if let Some(issue) = project.registry_issue() {
        let reload = ui.clone();
        mcp_status = mcp_status
            .child(text(project.display_message(issue)))
            .child(action("Reload", move || {
                reload.edit(|w| {
                    if let Some(project) = w.project_mut() {
                        w.message = project.refresh().err().unwrap_or_default();
                    }
                })
            }));
    }
    for (kind, action_label) in [
        (ResourceKind::McpServer, "Disable missing servers"),
        (ResourceKind::Preset, "Disable missing presets"),
    ] {
        let missing = project.missing_enabled(kind);
        let count = missing.len();
        if !missing.is_empty() {
            let confirm = ui.clone();
            mcp_status = mcp_status.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(text(format!("{count} missing {}", missing_kind(kind))))
                    .child(action(action_label, move || {
                        confirm.edit(|w| {
                            if w.prompt.is_none() && w.registry_prompt.is_none() {
                                w.registry_prompt =
                                    Some(RegistryPrompt::Missing(kind, missing.clone()));
                            }
                        })
                    })),
            );
        }
        if let Some(items) = rows.get_mut(&kind) {
            let unresolved = items.values().filter(|row| !row.defined).count();
            if project.registry_issue().is_none() && unresolved > count {
                mcp_status = mcp_status.child(
                    text(format!(
                        "{} other unresolved {}",
                        unresolved - count,
                        missing_kind(kind)
                    ))
                    .text_sm(),
                );
            }
            for (id, row) in items {
                row.label = project.mcp_label(kind, id).to_owned();
            }
        }
    }
    mcp_status
}

fn library_toolbar(browse: Signal<Browse>) -> impl IntoElement + use<> {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(search_input(
            "Search Library",
            "Search…",
            Some("library-search"),
            WORKSPACE_SURFACE,
            None,
            move || browse.get().query,
            move |query| {
                browse.update(|b| {
                    b.query = query.to_owned();
                    b.search_folded.clear();
                })
            },
        ))
        .child(filter(
            "Type",
            std::iter::once("All")
                .chain(KINDS.iter().map(|k| k.label()))
                .collect(),
            move || browse.get().kind.map_or("All", ResourceKind::label),
            move |name| browse.update(|b| b.kind = KINDS.into_iter().find(|k| k.label() == name)),
        ))
        .child(filter(
            "Status",
            STATUSES.iter().map(|s| s.label()).collect(),
            move || browse.get().status.unwrap_or(StatusFilter::All).label(),
            move |name| {
                browse.update(|b| b.status = STATUSES.into_iter().find(|s| s.label() == name))
            },
        ))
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

struct RepairAction {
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
    description: Option<&'a String>,
    warning: Option<String>,
    repair: Option<RepairAction>,
}

impl<'a> RowViewModel<'a> {
    fn build(
        rows: &'a ProjectItems,
        repair_details: &BTreeMap<(ResourceKind, String), String>,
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
        let needs_attention = row.repair
            || row.registry_unavailable
            || (kind == ResourceKind::McpServer && row.selection.enabled && row.targets.is_empty());
        let can_repair = row.repair && row.can_sync();
        let (warning, repair) = if can_repair {
            let status = row.status(kind, rows);
            let detail = repair_details
                .get(&(kind, id.clone()))
                .cloned()
                .unwrap_or_else(|| status.clone());
            (
                None,
                Some(RepairAction {
                    label: if kind.is_preset() {
                        "Update preset".to_owned()
                    } else {
                        repair_button_label(&status)
                    },
                    detail,
                }),
            )
        } else {
            (needs_attention.then(|| row.status(kind, rows)), None)
        };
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
            description: row.description.as_ref(),
            warning,
            repair,
        }
    }

    fn needs_warning_surface(&self) -> bool {
        self.warning.is_some() || self.repair.is_some()
    }

    fn background(&self) -> AdaptiveColor {
        if self.needs_warning_surface() {
            WARNING_SURFACE
        } else if self.preset {
            if self.enabled {
                PRESET_SURFACE
            } else {
                PRESET_DISABLED_SURFACE
            }
        } else if self.enabled {
            ROW_ENABLED_SURFACE
        } else {
            AdaptiveColor::TRANSPARENT
        }
    }
}

fn item_row(
    ui: &Ui,
    browse: Signal<Browse>,
    state: &Browse,
    rows: &ProjectItems,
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
        .when(has_warning, |r| r.border_1().border_color(WARNING_BORDER));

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

    let summary = vm
        .description
        .map(String::as_str)
        .into_iter()
        .chain(vm.warning.as_deref())
        .chain(vm.repair.as_ref().map(|r| r.detail.as_str()))
        .collect::<Vec<_>>()
        .join(". ");
    let inspect = ui.clone();
    let item_id = vm.id.clone();
    let kind = vm.kind;

    let control = if vm.row.editable {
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

    let repair_control = vm.repair.map(|action| {
        let repair_ui = ui.clone();
        let repair_id = vm.id.clone();
        repair_button(
            &format!("{}/repair", vm.prefix),
            action.label,
            format!("Repair {}", vm.label),
            action.detail,
            true,
            move || repair_ui.repair_item(kind, repair_id.clone()),
        )
    });

    let row_el = line
        .child(library_kind_badge(kind, vm.enabled))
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
                            text(description.clone())
                                .text_size(px(12.0))
                                .text_color(move || {
                                    if has_warning {
                                        WARNING_FOREGROUND
                                    } else {
                                        theme().muted_foreground
                                    }
                                })
                                .truncate()
                        })),
                )
                .child(health.map(|entry| {
                    availability_badge(entry, Some(&format!("{}/availability", vm.prefix)))
                }))
                .child(
                    vm.warning
                        .map(|status| library_warning(&format!("{}/warning", vm.prefix), status)),
                ),
        )
        .child(repair_control)
        .child(control);

    if !vm.preset {
        view()
            .ml_5()
            .pl(px(14.0))
            .border_l_1()
            .border_color(CARD_DIVIDER)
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
    let mcp_status = mcp_status_banner(ui, project, &mut rows);
    let enabled_health: BTreeMap<String, HealthEntry> = project
        .enabled_mcp_servers()
        .into_iter()
        .filter_map(|(id, srv)| {
            health
                .get(id, &srv.connection)
                .map(|entry| (id.to_owned(), entry.clone()))
        })
        .collect();

    let mut repair_details = BTreeMap::new();
    for (&kind, map) in &rows {
        for id in map.keys() {
            if let Some(detail) = project.repair_detail(kind, id, &rows) {
                repair_details.insert((kind, id.clone()), detail);
            }
        }
    }

    let ui = ui.clone();
    view()
        .gap(px(10.0))
        .p(px(14.0))
        .rounded_lg()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .bg(LIBRARY_SURFACE)
        .child(library_toolbar(browse))
        .child(mcp_status)
        .child(dynamic(move || {
            let state = browse.get();
            let mut list = view().gap_1();
            let visible = state.visible(&rows);
            if visible.is_empty() {
                return list.child(text("No matching Library items.").p_2());
            }
            for entry in visible {
                match entry {
                    VisibleRow::Others => {
                        list = list.child(others_header(!state.collapsed(&Group::Others), browse));
                    }
                    VisibleRow::Item { kind, id, preset } => {
                        let vm = RowViewModel::build(&rows, &repair_details, kind, id, preset);
                        let row_health = (kind == ResourceKind::McpServer && vm.enabled)
                            .then(|| enabled_health.get(id))
                            .flatten();
                        list = list.child(item_row(&ui, browse, &state, &rows, row_health, vm));
                    }
                }
            }
            list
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
        let visible = browse.visible(&rows);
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
            browse.visible(&rows).as_slice(),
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
        assert_eq!(browse.visible(&rows).len(), 1);
    }
}
