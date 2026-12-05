//! Browsing state and controls for the project Library.
use std::collections::BTreeSet;

use agent_env::library::{Kind, Row, Rows, StatusFilter};
use nsh_base::{SelectEntry, SelectItem, button, checkbox, input, select, theme};
use nsh_core::prelude::*;

use super::ui::{
    LIBRARY_SURFACE, PENDING_FOREGROUND, PENDING_SURFACE, PRESET_SURFACE, PRESSABLE,
    WORKSPACE_BORDER, WORKSPACE_SURFACE, library_mark, selection_mark,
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

#[derive(Clone, Default, PartialEq)]
pub(super) struct Browse {
    query: String,
    kind: Option<Kind>,
    status: Option<StatusFilter>,
    search_folded: BTreeSet<(Kind, String)>,
    folded: BTreeSet<(Kind, String)>,
}

impl Browse {
    fn collapsed(&self, kind: Kind, id: &str) -> bool {
        let set = if self.query.trim().is_empty() {
            &self.folded
        } else {
            &self.search_folded
        };
        set.contains(&(kind, id.to_owned()))
    }

    fn toggle_group(&mut self, key: &(Kind, String)) {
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

    fn visible<'a>(&self, rows: &'a Rows) -> Vec<(Kind, &'a String, Option<&'a String>)> {
        let query = self.query.trim().to_lowercase();
        let mut result = Vec::new();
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
                    result.push((parent, id, None));
                    if !self.collapsed(parent, id) {
                        result.extend(children.into_iter().map(|member| (child, member, Some(id))));
                    }
                }
            }
            result.extend(
                rows.get(&child)
                    .into_iter()
                    .flatten()
                    .filter(|(id, row)| !grouped.contains(*id) && self.matches(child, row, &query))
                    .map(|(id, _)| (child, id, None)),
            );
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
    let rows = project.library();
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
        .child(text("Library").text_xl().font_weight(FontWeight::SEMIBOLD))
        .child(toolbar)
        .child(
            view()
                .flex_row()
                .items_center()
                .border_b_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .text_color(|| theme().muted_foreground)
                .child(text("Use").text_sm().w(px(36.)).text_center())
                .child(text("Item").text_sm().pl_8().flex_1())
                .child(text("Status").text_sm().w(px(188.))),
        )
        .child(dynamic(move || {
            let state = browse.get();
            let mut list = view().gap_1();
            let visible = state.visible(&rows);
            if visible.is_empty() {
                return list.child(text("No matching Library items.").p_2());
            }
            for (kind, id, parent) in visible {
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
                if row.editable {
                    let ui = ui.clone();
                    let id = id.clone();
                    let checked = row.draft.enabled;
                    let control_label = parent
                        .map_or_else(|| format!("Use {label}"), |p| format!("Use {label} in {p}"));
                    line = line.child(
                        checkbox()
                            .app_class(PRESSABLE)
                            .w(px(36.))
                            .h_7()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .test_id(&format!("{prefix}/use"))
                            .checked(checked)
                            .accessibility_label(control_label)
                            .on_change(move |value: &bool| {
                                ui.apply_item(kind, id.clone(), Some(*value));
                            })
                            .child(selection_mark(checked)),
                    );
                } else {
                    line = line.child(text("—").w(px(36.)).text_center());
                }
                if kind.member_kind().is_some() && !row.members.is_empty() {
                    let key = (kind, id.clone());
                    let folded = state.collapsed(kind, id);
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
                            .child(text(if folded { "▸" } else { "▾" })),
                    );
                } else {
                    line = line.child(view().w(if parent.is_some() { px(48.) } else { px(28.) }));
                }
                let status = row.status(kind, &rows);
                let attention = pending || row.repair || status == "Conflict";
                let conflict = status == "Conflict";
                let inspect = ui.clone();
                let item_id = id.clone();
                let sync_ui = ui.clone();
                let sync_id = id.clone();
                let mut sync = view().w(px(58.)).items_center();
                if row.can_sync() {
                    sync = sync.child(
                        button()
                            .app_class(PRESSABLE)
                            .rounded_sm()
                            .px_2()
                            .py_1()
                            .test_id(&format!("{prefix}/sync"))
                            .accessibility_label(format!("Sync {label}"))
                            .on_press(move || sync_ui.apply_item(kind, sync_id.clone(), None))
                            .child(text("Sync").text_sm()),
                    );
                }
                list = list.child(
                    line.child(
                        button()
                            .app_class(PRESSABLE)
                            .flex_1()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .rounded_sm()
                            .px_1()
                            .py_1()
                            .test_id(&format!("{prefix}/details"))
                            .accessibility_label(format!("Details for {label}"))
                            .on_press(move || {
                                inspect.edit(|w| {
                                    w.detail = Some(super::Detail::Item(kind, item_id.clone()))
                                })
                            })
                            .child(library_mark(kind))
                            .child(text(row.label.clone()).truncate().font_weight(if preset {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            }))
                            .child(
                                text(kind.label())
                                    .text_sm()
                                    .text_color(|| theme().muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .child(
                        text(status)
                            .test_id(&format!("{prefix}/status"))
                            .w(px(130.))
                            .text_sm()
                            .font_weight(if attention {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(move || {
                                if conflict {
                                    theme().destructive
                                } else if pending {
                                    PENDING_FOREGROUND
                                } else if attention {
                                    theme().foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
                    .child(sync),
                );
            }
            list
        }))
}
