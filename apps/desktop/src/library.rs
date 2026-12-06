//! Browsing state and controls for the project Library.
use std::collections::BTreeSet;

use agent_env::library::{Kind, Row, Rows, StatusFilter};
use nsh_base::{SelectEntry, SelectItem, button, input, select, theme};
use nsh_core::prelude::*;

use super::ui::{
    LIBRARY_SURFACE, PENDING_SURFACE, PRESET_SURFACE, PRESSABLE, WORKSPACE_BORDER,
    WORKSPACE_SURFACE, enable_switch, library_disclosure, library_item_name, library_warning,
};
use super::{Project, Ui};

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
    },
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Browse {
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

    fn visible<'a>(&self, rows: &'a Rows) -> Vec<VisibleRow<'a>> {
        let query = self.query.trim().to_lowercase();
        let mut result = Vec::new();
        let mut standalone = Vec::new();
        for (parent, child) in [
            (Kind::SkillPreset, Kind::Skill),
            (Kind::McpPreset, Kind::McpServer),
        ] {
            let mut grouped = BTreeSet::new();
            for (id, row) in rows.get(&parent).into_iter().flatten() {
                grouped.extend(&row.members);
                let children: Vec<_> = row
                    .members
                    .iter()
                    .filter(|member| {
                        rows.get(&child)
                            .and_then(|r| r.get(*member))
                            .is_some_and(|r| self.matches(child, r, &query))
                    })
                    .collect();
                if self.matches(parent, row, &query) || !children.is_empty() {
                    result.push(VisibleRow::Item {
                        kind: parent,
                        id,
                        preset: None,
                    });
                    if !self.collapsed(&Group::Preset(parent, id.clone())) {
                        result.extend(children.into_iter().map(|id_member| VisibleRow::Item {
                            kind: child,
                            id: id_member,
                            preset: Some(id),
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
    select()
        .accessibility_label(label)
        .items(
            choices
                .into_iter()
                .map(|name| SelectItem::new(name, name))
                .collect::<Vec<_>>(),
        )
        .value(move || Some(SharedString::from(current())))
        .on_change(move |value: &Option<SharedString>| {
            if let Some(name) = value {
                change(name);
            }
        })
        .trigger(
            view()
                .px_3()
                .h_9()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .bg(WORKSPACE_SURFACE)
                .child(text(move || format!("{label} · {} ▾", current())).text_sm()),
        )
        .popup_style(|s| s.p_1().rounded_md().bg(|| theme().popover).shadow_md())
        .render_item(|entry: &SelectEntry| view().px_2().py_1().child(text(entry.title.clone())))
        .item_class("rounded-md focus:bg-accent selected:font-medium")
}

pub(super) fn panel(ui: &Ui, project: &Project) -> impl IntoElement + use<> {
    let browse = ui.browse;
    let mut rows = project.library();
    let mut mcp_status = view().gap_2();
    if let Some(issue) = project.registry_issue() {
        let reload = ui.clone();
        mcp_status = mcp_status
            .child(text(project.display_message(issue)))
            .child(super::action("Reload", move || {
                reload.edit(|w| {
                    if let Some(project) = &mut w.project {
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
                    .child(text(format!(
                        "{count} missing {}",
                        super::missing_kind(kind)
                    )))
                    .child(super::action(action_label, move || {
                        confirm.edit(|w| {
                            if w.prompt.is_none() && w.registry_prompt.is_none() {
                                w.registry_prompt =
                                    Some(super::RegistryPrompt::Missing(kind, missing.clone()));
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
                        super::missing_kind(kind)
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
    let toolbar = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            input()
                .flex_1()
                .h_9()
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .bg(WORKSPACE_SURFACE)
                .label("Search Library")
                .test_id("library-search")
                .placeholder("Search…")
                .value(move || browse.get().query)
                .on_change(move |query: &str| {
                    browse.update(|b| {
                        b.query = query.to_owned();
                        b.search_folded.clear();
                    })
                }),
        )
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
        ));
    let ui = ui.clone();
    view()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(WORKSPACE_BORDER)
        .bg(LIBRARY_SURFACE)
        .child(toolbar)
        .child(mcp_status)
        .child(dynamic(move || {
            let state = browse.get();
            let mut list = view().gap_1();
            let visible = state.visible(&rows);
            if visible.is_empty() {
                return list.child(text("No matching Library items.").p_2());
            }
            for entry in visible {
                let VisibleRow::Item {
                    kind,
                    id,
                    preset: parent,
                } = entry
                else {
                    let expanded = !state.collapsed(&Group::Others);
                    list = list.child(
                        button()
                            .key("others")
                            .test_id("others/expand")
                            .app_class(PRESSABLE)
                            .flex_row()
                            .items_center()
                            .px_2()
                            .min_h(px(32.))
                            .rounded_md()
                            .bg(WORKSPACE_SURFACE)
                            .expanded(expanded)
                            .accessibility_label("Others")
                            .on_press(move || browse.update(|b| b.toggle_group(&Group::Others)))
                            .child(
                                view()
                                    .w_7()
                                    .items_center()
                                    .child(library_disclosure(expanded)),
                            )
                            .child(text("Others").font_weight(FontWeight::SEMIBOLD)),
                    );
                    continue;
                };
                let row = &rows[&kind][id];
                let prefix = format!("{kind:?}/{}/{id}", parent.map(String::as_str).unwrap_or(""));
                let label = format!("{} · {}", row.label, kind.label());
                let pending = row.pending;
                let preset = kind.member_kind().is_some();
                let mut line = view()
                    .key(prefix.clone())
                    .test_id(&prefix)
                    .flex_row()
                    .items_center()
                    .px_2()
                    .min_h(px(32.))
                    .rounded_md()
                    .bg(if pending {
                        PENDING_SURFACE
                    } else if preset {
                        PRESET_SURFACE
                    } else {
                        AdaptiveColor::TRANSPARENT
                    });
                if kind.member_kind().is_some() && !row.members.is_empty() {
                    let key = Group::Preset(kind, id.clone());
                    let folded = state.collapsed(&key);
                    line = line.child(
                        button()
                            .app_class(PRESSABLE)
                            .w_7()
                            .h_7()
                            .rounded_sm()
                            .items_center()
                            .justify_center()
                            .expanded(!folded)
                            .test_id(&format!("{prefix}/expand"))
                            .accessibility_label(format!(
                                "{} {label}",
                                if folded { "Expand" } else { "Collapse" }
                            ))
                            .on_press(move || {
                                browse.update(|b| {
                                    b.toggle_group(&key);
                                })
                            })
                            .child(library_disclosure(!folded)),
                    );
                } else {
                    line = line.child(view().w(if preset { px(28.) } else { px(48.) }));
                }
                let needs_attention = row.repair
                    || row.registry_unavailable
                    || (kind == Kind::McpServer && row.draft.enabled && row.targets.is_empty());
                let warning = needs_attention.then(|| row.status(kind, &rows));
                let summary = row
                    .description
                    .iter()
                    .chain(&warning)
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(". ");
                let inspect = ui.clone();
                let item_id = id.clone();
                let control = if row.editable {
                    let workspace = ui.clone();
                    let id = id.clone();
                    let control_label = parent
                        .as_ref()
                        .map_or_else(|| label.clone(), |preset| format!("{label} in {preset}"));
                    enable_switch(
                        &format!("{prefix}/enabled"),
                        control_label,
                        row.draft.enabled,
                        move |value| workspace.set_item_enabled(kind, id.clone(), *value),
                    )
                    .into_element()
                } else {
                    text("—")
                        .w_14()
                        .flex_shrink_0()
                        .text_center()
                        .into_element()
                };
                list = list.child(
                    line.child(
                        button()
                            .app_class(PRESSABLE)
                            .flex_1()
                            .min_w_0()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .rounded_sm()
                            .px_1()
                            .py_1()
                            .test_id(&format!("{prefix}/details"))
                            .accessibility_label(format!("Details for {label}"))
                            .when(!summary.is_empty(), |item| {
                                item.accessibility_description(summary)
                            })
                            .on_press(move || {
                                inspect.edit(|w| {
                                    w.detail = Some(super::Detail::Item(kind, item_id.clone()))
                                })
                            })
                            .child(
                                view()
                                    .flex_1()
                                    .min_w_0()
                                    .child(library_item_name(
                                        row.label.clone(),
                                        kind,
                                        row.draft.enabled,
                                    ))
                                    .child(row.description.as_ref().map(|description| {
                                        text(description.clone())
                                            .px_1()
                                            .text_sm()
                                            .text_color(|| theme().muted_foreground)
                                            .truncate()
                                    })),
                            )
                            .child(warning.map(|status| {
                                library_warning(&format!("{prefix}/warning"), status)
                            })),
                    )
                    .child(control),
                );
            }
            list
        }))
}
