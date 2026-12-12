//! Browsing state and controls for the project Library.

use std::collections::{BTreeMap, BTreeSet};

use agent_env::library::{Kind, Row, Rows, StatusFilter};
use nsh_base::{SelectItem, button, theme};
use nsh_core::prelude::*;

use crate::ui::{
    CARD_DIVIDER, LIBRARY_SURFACE, PENDING_SURFACE, PRESET_DISABLED_SURFACE, PRESET_SURFACE,
    PRESSABLE, ROW_ENABLED_SURFACE, WARNING_BORDER, WARNING_FOREGROUND, WARNING_SURFACE,
    WORKSPACE_BORDER, WORKSPACE_SURFACE, enable_switch, filter_select, library_disclosure,
    library_item_title, library_kind_badge, library_warning, search_input,
};
use crate::{Detail, Project, RegistryPrompt, Ui, action, missing_kind};

const KINDS: [Kind; 4] = [
    Kind::Skill,
    Kind::SkillPreset,
    Kind::McpServer,
    Kind::McpPreset,
];
const STATUSES: [StatusFilter; 5] = [
    StatusFilter::All,
    StatusFilter::Available,
    StatusFilter::ProjectEnabled,
    StatusFilter::DriftedOrNeedRepair,
    StatusFilter::Global,
];

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Preset(Kind, String),
    Others,
}

enum VisibleRow<'a> {
    Others,
    Item {
        kind: Kind,
        id: &'a String,
        preset: Option<&'a String>,
        mcp_pair: Option<&'a String>,
    },
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Browse {
    query: String,
    kind: Option<Kind>,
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

    fn matches(&self, kind: Kind, row: &Row, query: &str) -> bool {
        self.kind.is_none_or(|selected| selected == kind)
            && row.matches(self.status.unwrap_or(StatusFilter::All))
            && row.label.to_lowercase().contains(query)
    }

    fn children<'a>(
        &self,
        rows: &'a Rows,
        kind: Kind,
        row: &'a Row,
        query: &str,
    ) -> Vec<&'a String> {
        row.members
            .iter()
            .filter(|member| {
                rows.get(&kind)
                    .and_then(|items| items.get(*member))
                    .is_some_and(|child| self.matches(kind, child, query))
            })
            .collect()
    }

    fn visible<'a>(
        &self,
        rows: &'a Rows,
        pairs: &'a BTreeMap<String, String>,
    ) -> Vec<VisibleRow<'a>> {
        let query = self.query.trim().to_lowercase();
        let mut result = Vec::new();
        let mut standalone = Vec::new();
        let paired_mcp: BTreeSet<_> = pairs.values().collect();
        for (parent, child) in [
            (Kind::SkillPreset, Kind::Skill),
            (Kind::McpPreset, Kind::McpServer),
        ] {
            let mut grouped = BTreeSet::new();
            for (id, row) in rows.get(&parent).into_iter().flatten() {
                grouped.extend(&row.members);
                if parent == Kind::McpPreset && paired_mcp.contains(id) {
                    continue;
                }

                let mcp_pair = (parent == Kind::SkillPreset)
                    .then(|| pairs.get(id))
                    .flatten();
                let mcp = mcp_pair.and_then(|id| rows.get(&Kind::McpPreset)?.get(id));
                let children = self.children(rows, child, row, &query);
                let mcp_children = mcp.map_or_else(Vec::new, |row| {
                    self.children(rows, Kind::McpServer, row, &query)
                });
                if self.matches(parent, row, &query)
                    || !children.is_empty()
                    || !mcp_children.is_empty()
                    || mcp.is_some_and(|row| self.matches(Kind::McpPreset, row, &query))
                {
                    result.push(VisibleRow::Item {
                        kind: parent,
                        id,
                        preset: None,
                        mcp_pair,
                    });
                    if !self.collapsed(&Group::Preset(parent, id.clone())) {
                        result.extend(children.into_iter().map(|member| VisibleRow::Item {
                            kind: child,
                            id: member,
                            preset: Some(id),
                            mcp_pair: None,
                        }));
                        result.extend(mcp_children.into_iter().map(|member| VisibleRow::Item {
                            kind: Kind::McpServer,
                            id: member,
                            preset: Some(id),
                            mcp_pair: None,
                        }));
                    }
                }
            }
            standalone.extend(
                rows.get(&child)
                    .into_iter()
                    .flatten()
                    .filter(|(id, row)| !grouped.contains(*id) && self.matches(child, row, &query))
                    .map(|(id, _)| VisibleRow::Item {
                        kind: child,
                        id,
                        preset: None,
                        mcp_pair: None,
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

fn mcp_status_banner(ui: &Ui, project: &Project, rows: &mut Rows) -> impl IntoElement + use<> {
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
        (Kind::McpServer, "Disable missing servers"),
        (Kind::McpPreset, "Disable missing presets"),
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
            items.retain(|id, row| {
                row.label = project.mcp_label(kind, id).to_owned();
                row.defined
            });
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
            move || browse.get().kind.map_or("All", Kind::label),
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

struct RowViewModel<'a> {
    kind: Kind,
    id: &'a String,
    parent: Option<&'a String>,
    mcp_pair: Option<&'a String>,
    row: &'a Row,
    mcp: Option<&'a Row>,
    prefix: String,
    label: String,
    preset: bool,
    enabled: bool,
    partial: bool,
    active: bool,
    pending: bool,
    description: Option<&'a String>,
    warning: Option<String>,
}

impl<'a> RowViewModel<'a> {
    fn build(
        rows: &'a Rows,
        kind: Kind,
        id: &'a String,
        parent: Option<&'a String>,
        mcp_pair: Option<&'a String>,
    ) -> Self {
        let row = &rows[&kind][id];
        let prefix = format!("{kind:?}/{}/{id}", parent.map(String::as_str).unwrap_or(""));
        let mcp = mcp_pair.and_then(|pair_id| rows.get(&Kind::McpPreset)?.get(pair_id));
        let label = format!(
            "{} · {}",
            row.label,
            if mcp.is_some() {
                "Skill and MCP preset"
            } else {
                kind.label()
            }
        );
        let pending = row.pending || mcp.is_some_and(|other| other.pending);
        let preset = kind.member_kind().is_some();
        let enabled = row.draft.enabled && mcp.is_none_or(|other| other.draft.enabled);
        let partial = mcp.is_some_and(|other| row.draft.enabled != other.draft.enabled);
        let description = row
            .description
            .as_ref()
            .or_else(|| mcp.and_then(|other| other.description.as_ref()));
        let needs_attention = row.repair
            || row.registry_unavailable
            || (kind == Kind::McpServer && row.draft.enabled && row.targets.is_empty());
        let warning = if needs_attention {
            Some(row.status(kind, rows))
        } else {
            mcp.filter(|other| other.repair || other.registry_unavailable)
                .map(|other| other.status(Kind::McpPreset, rows))
        };
        let active = enabled || partial;
        Self {
            kind,
            id,
            parent,
            mcp_pair,
            row,
            mcp,
            prefix,
            label,
            preset,
            enabled,
            partial,
            active,
            pending,
            description,
            warning,
        }
    }

    fn background(&self) -> AdaptiveColor {
        if self.warning.is_some() {
            WARNING_SURFACE
        } else if self.pending {
            PENDING_SURFACE
        } else if self.preset {
            if self.active {
                PRESET_SURFACE
            } else {
                PRESET_DISABLED_SURFACE
            }
        } else if self.active {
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
    rows: &Rows,
    pairs: &BTreeMap<String, String>,
    vm: RowViewModel<'_>,
) -> impl IntoElement + use<> {
    let has_warning = vm.warning.is_some();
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
        && (!vm.row.members.is_empty() || vm.mcp.is_some_and(|other| !other.members.is_empty()))
    {
        let key = Group::Preset(vm.kind, vm.id.clone());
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
        .into_iter()
        .chain(&vm.warning)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(". ");
    let inspect = ui.clone();
    let item_id = vm.id.clone();
    let other_id = vm.mcp_pair.cloned();
    let detail_pair = other_id.clone();
    let kind = vm.kind;

    let control = if vm.row.editable && vm.mcp.is_none_or(|other| other.editable) {
        let workspace = ui.clone();
        let id = vm.id.clone();
        let parent_label = vm.parent.and_then(|parent_id| {
            let parent_kind = if kind == Kind::McpServer && !pairs.contains_key(parent_id) {
                Kind::McpPreset
            } else {
                Kind::SkillPreset
            };
            rows.get(&parent_kind)?
                .get(parent_id)
                .map(|parent| parent.label.as_str())
        });
        let mut control_label = parent_label.map_or_else(
            || vm.label.clone(),
            |preset| format!("{} in {preset}", vm.label),
        );
        if vm.partial {
            control_label.push_str(", partially enabled");
        }
        enable_switch(
            &format!("{}/enabled", vm.prefix),
            control_label,
            vm.enabled,
            move |value| {
                if let Some(mcp_id) = &other_id {
                    workspace.edit(|w| {
                        if let Some(intent) = w
                            .project()
                            .map(|p| p.preset_pair_intent(id.clone(), mcp_id.clone(), *value))
                        {
                            w.apply(intent);
                        }
                    });
                } else {
                    workspace.set_item_enabled(kind, id.clone(), *value);
                }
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

    let row_el = line
        .child(library_kind_badge(kind, vm.active))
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
                    inspect.edit(|w| {
                        w.set_detail(Some(match &detail_pair {
                            Some(mcp) => Detail::PresetPair(item_id.clone(), mcp.clone()),
                            None => Detail::Item(kind, item_id.clone()),
                        }));
                    })
                })
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.0))
                        .child(library_item_title(
                            vm.row.label.clone(),
                            vm.preset,
                            vm.active,
                        ))
                        .child(vm.partial.then(|| {
                            text("Partially enabled")
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground)
                        }))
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
                .child(
                    vm.warning
                        .map(|status| library_warning(&format!("{}/warning", vm.prefix), status)),
                ),
        )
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

pub(crate) fn panel(ui: &Ui, project: &Project) -> impl IntoElement + use<> {
    let browse = ui.browse;
    let mut rows = project.library();
    let mcp_status = mcp_status_banner(ui, project, &mut rows);
    let pairs: BTreeMap<_, _> = project
        .registry()
        .into_iter()
        .flat_map(|registry| &registry.presets)
        .filter_map(|(id, preset)| {
            let name = preset.name.as_ref()?;
            rows.get(&Kind::SkillPreset)?
                .get(name)?
                .defined
                .then(|| (name.clone(), id.clone()))
        })
        .collect();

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
            let visible = state.visible(&rows, &pairs);
            if visible.is_empty() {
                return list.child(text("No matching Library items.").p_2());
            }
            for entry in visible {
                match entry {
                    VisibleRow::Others => {
                        list = list.child(others_header(!state.collapsed(&Group::Others), browse));
                    }
                    VisibleRow::Item {
                        kind,
                        id,
                        preset,
                        mcp_pair,
                    } => {
                        let vm = RowViewModel::build(&rows, kind, id, preset, mcp_pair);
                        list = list.child(item_row(&ui, browse, &state, &rows, &pairs, vm));
                    }
                }
            }
            list
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(label: &str, members: &[&str]) -> Row {
        Row {
            label: label.into(),
            description: None,
            saved: Default::default(),
            draft: Default::default(),
            defined: true,
            registry_unavailable: false,
            editable: true,
            global: false,
            repair: false,
            pending: false,
            links_changed: false,
            targets: Default::default(),
            saved_skill_status: None,
            members: members.iter().map(|member| (*member).to_owned()).collect(),
        }
    }

    #[test]
    fn paired_preset_groups_both_member_types_and_obeys_filters() {
        let rows: Rows = [
            (
                Kind::SkillPreset,
                [("Research".into(), row("Research", &["notes"]))].into(),
            ),
            (
                Kind::McpPreset,
                [("connection".into(), row("Research", &["lookup"]))].into(),
            ),
            (Kind::Skill, [("notes".into(), row("notes", &[]))].into()),
            (
                Kind::McpServer,
                [("lookup".into(), row("lookup", &[]))].into(),
            ),
        ]
        .into();
        let pairs = [("Research".into(), "connection".into())].into();
        let mut browse = Browse::default();
        let visible = browse.visible(&rows, &pairs);
        assert!(matches!(
            visible.as_slice(),
            [
                VisibleRow::Item {
                    kind: Kind::SkillPreset,
                    mcp_pair: Some(_),
                    ..
                },
                VisibleRow::Item {
                    kind: Kind::Skill,
                    preset: Some(_),
                    ..
                },
                VisibleRow::Item {
                    kind: Kind::McpServer,
                    preset: Some(_),
                    ..
                },
            ]
        ));
        browse.kind = Some(Kind::McpServer);
        assert!(matches!(
            browse.visible(&rows, &pairs).as_slice(),
            [
                VisibleRow::Item {
                    kind: Kind::SkillPreset,
                    mcp_pair: Some(_),
                    ..
                },
                VisibleRow::Item {
                    kind: Kind::McpServer,
                    preset: Some(_),
                    ..
                },
            ]
        ));
        browse.toggle_group(&Group::Preset(Kind::SkillPreset, "Research".into()));
        assert_eq!(browse.visible(&rows, &pairs).len(), 1);
    }
}
