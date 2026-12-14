//! Modal picker dialog for importing presets on-demand from Skills Manager.

use std::collections::BTreeSet;

use agent_env::mcp::registry::Registry;
use agent_env::mcp::registry::editor::ImportConflict;
use agent_env::skills_manager::{ImportedPreset, load_skills_manager_presets};
use nsh_base::{button, checkbox, dialog, theme};
use nsh_core::prelude::*;

use crate::{Ui, Workspace, ui};

const MAX_SKILL_PREVIEW: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImportLoad {
    Loading,
    Failed(String),
    Ready(Vec<ImportedPreset>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowStatus {
    New,
    ExistingSkip,
    ExistingMerge {
        new_skills: usize,
        fills_description: bool,
    },
    UpToDate,
}

impl RowStatus {
    fn actionable(self) -> bool {
        matches!(self, Self::New | Self::ExistingMerge { .. })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ImportSession {
    pub seq: u64,
    pub load: ImportLoad,
    pub selected: BTreeSet<String>,
    pub conflict: ImportConflict,
    pub error: Option<String>,
}

impl ImportSession {
    pub(crate) fn loading(seq: u64) -> Self {
        Self {
            seq,
            load: ImportLoad::Loading,
            selected: BTreeSet::new(),
            conflict: ImportConflict::Skip,
            error: None,
        }
    }

    pub(crate) fn finish_load(
        &mut self,
        result: Result<Vec<ImportedPreset>, String>,
        registry: Option<&Registry>,
    ) {
        self.error = None;
        match result {
            Ok(presets) => {
                self.selected.clear();
                for item in &presets {
                    let is_new = registry.is_none_or(|reg| reg.find_preset(&item.name).is_none());
                    if is_new {
                        self.selected.insert(item.name.clone());
                    }
                }
                self.load = ImportLoad::Ready(presets);
            }
            Err(err) => {
                self.load = ImportLoad::Failed(err);
            }
        }
    }

    pub(crate) fn classify(&self, item: &ImportedPreset, registry: &Registry) -> RowStatus {
        let Some((_, existing)) = registry.find_preset(&item.name) else {
            return RowStatus::New;
        };
        match self.conflict {
            ImportConflict::Skip => RowStatus::ExistingSkip,
            ImportConflict::MergeSkills => {
                let new_skills = item
                    .skills
                    .iter()
                    .filter(|skill| !existing.skills.contains(*skill))
                    .count();
                let fills_description = existing.description.is_none()
                    && item
                        .description
                        .as_deref()
                        .is_some_and(|d| !d.trim().is_empty());
                if new_skills > 0 || fills_description {
                    RowStatus::ExistingMerge {
                        new_skills,
                        fills_description,
                    }
                } else {
                    RowStatus::UpToDate
                }
            }
        }
    }

    pub(crate) fn set_conflict(&mut self, next: ImportConflict, registry: &Registry) {
        if self.conflict == next {
            return;
        }
        self.conflict = next;
        let ImportLoad::Ready(presets) = &self.load else {
            return;
        };
        let names: Vec<(String, RowStatus)> = presets
            .iter()
            .map(|item| (item.name.clone(), self.classify(item, registry)))
            .collect();
        for (name, status) in names {
            match status {
                RowStatus::ExistingSkip | RowStatus::UpToDate => {
                    self.selected.remove(&name);
                }
                RowStatus::ExistingMerge { .. } => {
                    self.selected.insert(name);
                }
                RowStatus::New => (),
            }
        }
    }

    pub(crate) fn toggle(&mut self, name: &str) {
        if !self.selected.remove(name) {
            self.selected.insert(name.to_owned());
        }
    }

    pub(crate) fn actionable_names(&self, registry: &Registry) -> Vec<String> {
        let ImportLoad::Ready(presets) = &self.load else {
            return Vec::new();
        };
        presets
            .iter()
            .filter(|item| self.classify(item, registry).actionable())
            .map(|item| item.name.clone())
            .collect()
    }

    pub(crate) fn selected_actionable(&self, registry: &Registry) -> Vec<ImportedPreset> {
        let ImportLoad::Ready(presets) = &self.load else {
            return Vec::new();
        };
        presets
            .iter()
            .filter(|item| {
                self.selected.contains(&item.name) && self.classify(item, registry).actionable()
            })
            .cloned()
            .collect()
    }

    pub(crate) fn select_all(&mut self, registry: &Registry) {
        let names = self.actionable_names(registry);
        self.selected.extend(names);
    }

    pub(crate) fn deselect_all(&mut self) {
        self.selected.clear();
    }
}

pub(crate) fn open(ui: &Ui) {
    let mut seq = 0;
    ui.edit(|w| {
        if w.prompt.is_some() || w.registry_prompt.is_some() {
            return;
        }
        w.preset_import_seq += 1;
        seq = w.preset_import_seq;
        w.preset_import_notice = None;
        w.preset_import = Some(ImportSession::loading(seq));
    });
    if seq == 0 {
        return;
    }
    ui.spawn_blocking(
        || load_skills_manager_presets(None).map_err(|e| format!("{e:#}")),
        move |w| w.preset_import.as_ref().is_some_and(|s| s.seq == seq),
        move |w, result| {
            let registry_snapshot = w.registry.registry().cloned();
            if let Some(session) = w.preset_import.as_mut()
                && session.seq == seq
            {
                session.finish_load(result, registry_snapshot.as_ref());
            }
        },
    );
}

fn close(ui: &Ui) {
    ui.edit(|w| w.preset_import = None);
}

fn skills_preview(item: &ImportedPreset) -> String {
    if item.skills.is_empty() {
        return "0 skills".to_owned();
    }
    let count = ui::plural(item.skills.len(), "skill", "skills");
    let preview: Vec<&str> = item
        .skills
        .iter()
        .take(MAX_SKILL_PREVIEW)
        .map(String::as_str)
        .collect();
    let overflow = item.skills.len().saturating_sub(MAX_SKILL_PREVIEW);
    if overflow > 0 {
        format!("{count} · {}, +{overflow}", preview.join(", "))
    } else {
        format!("{count} · {}", preview.join(", "))
    }
}

fn status_badge(status: RowStatus) -> impl IntoElement + use<> {
    let (label, bg, fg) = match status {
        RowStatus::New => (
            "New".to_owned(),
            ui::SUCCESS_SURFACE,
            ui::SUCCESS_FOREGROUND,
        ),
        RowStatus::ExistingSkip => (
            "Exists (skip)".to_owned(),
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ),
        RowStatus::ExistingMerge {
            new_skills,
            fills_description: _,
        } => {
            let label = if new_skills > 0 {
                format!("+{}", ui::plural(new_skills, "skill", "skills"))
            } else {
                "Add description".to_owned()
            };
            (label, ui::STDIO_SURFACE, ui::STDIO_FOREGROUND)
        }
        RowStatus::UpToDate => (
            "Up to date".to_owned(),
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ),
    };
    ui::pill_badge(label, bg, fg)
}

fn preset_row(
    ui: &Ui,
    item: &ImportedPreset,
    status: RowStatus,
    checked: bool,
    has_border: bool,
) -> impl IntoElement + use<> {
    let actionable = status.actionable();
    let toggle_ui = ui.clone();
    let toggle_name = item.name.clone();
    let preview = skills_preview(item);

    checkbox()
        .checked(checked && actionable)
        .disabled(!actionable)
        .accessibility_label(format!("Select preset {}", item.name))
        .accessibility_description(preview.clone())
        .app_class(ui::PRESSABLE)
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .py(px(10.0))
        .bg(if checked && actionable {
            ui::ROW_ENABLED_SURFACE
        } else {
            ui::LIBRARY_SURFACE
        })
        .when(!actionable, |row| row.opacity(0.65))
        .when(has_border, |row| {
            row.border_b_1().border_color(ui::CARD_DIVIDER)
        })
        .on_change(move |_: &bool| {
            toggle_ui.edit(|w| {
                if let Some(session) = w.preset_import.as_mut() {
                    session.toggle(&toggle_name);
                }
            });
        })
        .child(ui::selection_mark(checked && actionable))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(item.name.clone())
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    text(preview)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                        .truncate(),
                ),
        )
        .child(status_badge(status))
}

pub(crate) fn dialog_view(
    ui: &Ui,
    state: &Workspace,
    session: &ImportSession,
) -> impl IntoElement + use<> {
    let title = "Import presets from Skills Manager";
    let mut panel = view()
        .test_id("import-presets-dialog")
        .w(px(520.0))
        .max_h(px(580.0))
        .p_5()
        .gap(px(14.0))
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(|| theme().background)
        .shadow_md()
        .child(
            view()
                .gap_1()
                .child(
                    text(title)
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text("Copy presets into agent-env. Skills Manager is not modified.")
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    match &session.load {
        ImportLoad::Loading => {
            let cancel_ui = ui.clone();
            panel = panel
                .child(
                    view().py_6().items_center().child(
                        text("Loading presets from Skills Manager…")
                            .text_size(px(13.0))
                            .text_color(|| theme().muted_foreground),
                    ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .child(ui::secondary_button("Cancel", move || close(&cancel_ui))),
                );
        }
        ImportLoad::Failed(message) => {
            let retry_ui = ui.clone();
            let close_ui = ui.clone();
            panel = panel
                .child(ui::alert_banner(
                    ui::ERROR_SURFACE,
                    ui::ERROR_FOREGROUND,
                    message.clone(),
                ))
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(ui::secondary_button("Retry", move || open(&retry_ui)))
                        .child(ui::secondary_button("Close", move || close(&close_ui))),
                );
        }
        ImportLoad::Ready(presets) if presets.is_empty() => {
            let close_ui = ui.clone();
            panel = panel
                .child(
                    view()
                        .p_4()
                        .rounded_md()
                        .border_1()
                        .border_color(ui::WORKSPACE_BORDER)
                        .bg(ui::LIBRARY_SURFACE)
                        .child(
                            text("No presets found in Skills Manager.")
                                .text_size(px(13.0))
                                .text_color(|| theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .child(ui::secondary_button("Close", move || close(&close_ui))),
                );
        }
        ImportLoad::Ready(presets) => {
            let empty_registry = Registry::default();
            let registry = state.registry.registry().unwrap_or(&empty_registry);
            let has_conflicts = presets
                .iter()
                .any(|item| registry.find_preset(&item.name).is_some());

            if has_conflicts {
                let merge_enabled = session.conflict == ImportConflict::MergeSkills;
                let conflict_ui = ui.clone();
                panel = panel.child(
                    checkbox()
                        .test_id("import-merge-toggle")
                        .checked(merge_enabled)
                        .accessibility_label("Merge skills into existing presets")
                        .app_class(ui::PRESSABLE)
                        .flex_row()
                        .items_start()
                        .gap_2()
                        .p(px(10.0))
                        .rounded_md()
                        .border_1()
                        .border_color(ui::WORKSPACE_BORDER)
                        .bg(ui::LIBRARY_SURFACE)
                        .on_change(move |_: &bool| {
                            let next = if merge_enabled {
                                ImportConflict::Skip
                            } else {
                                ImportConflict::MergeSkills
                            };
                            conflict_ui.edit(|w| {
                                let reg = w.registry.registry().cloned().unwrap_or_default();
                                if let Some(session) = w.preset_import.as_mut() {
                                    session.set_conflict(next, &reg);
                                }
                            });
                        })
                        .child(view().pt(px(2.0)).child(ui::selection_mark(merge_enabled)))
                        .child(
                            view()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    text("Merge skills into existing presets")
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(
                                    text("Off: skip matching names · On: add missing skills while keeping existing MCP servers")
                                        .text_size(px(11.5))
                                        .text_color(|| theme().muted_foreground),
                                ),
                        ),
                );
            }

            let actionable_total = session.actionable_names(registry).len();
            let selected_count = session.selected_actionable(registry).len();
            let all_selected = actionable_total > 0 && selected_count == actionable_total;
            let select_toggle_ui = ui.clone();
            panel = panel.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        text(format!("{selected_count} of {actionable_total} selected"))
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        button()
                            .app_class(ui::PRESSABLE)
                            .disabled(actionable_total == 0)
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .on_press(move || {
                                select_toggle_ui.edit(|w| {
                                    let reg = w.registry.registry().cloned().unwrap_or_default();
                                    if let Some(session) = w.preset_import.as_mut() {
                                        if all_selected {
                                            session.deselect_all();
                                        } else {
                                            session.select_all(&reg);
                                        }
                                    }
                                });
                            })
                            .child(
                                text(if all_selected {
                                    "Deselect all"
                                } else {
                                    "Select all"
                                })
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ui::STDIO_FOREGROUND),
                            ),
                    ),
            );

            let mut list = view().min_w_0();
            let len = presets.len();
            for (idx, item) in presets.iter().enumerate() {
                let status = session.classify(item, registry);
                let checked = session.selected.contains(&item.name);
                list = list.child(preset_row(ui, item, status, checked, idx + 1 < len));
            }
            panel = panel.child(
                view()
                    .rounded_md()
                    .border_1()
                    .border_color(ui::WORKSPACE_BORDER)
                    .bg(ui::LIBRARY_SURFACE)
                    .overflow_hidden()
                    .child(scroll().max_h(px(280.0)).child(list)),
            );

            if let Some(error) = &session.error {
                panel = panel.child(ui::alert_banner(
                    ui::ERROR_SURFACE,
                    ui::ERROR_FOREGROUND,
                    error.clone(),
                ));
            }

            let cancel_ui = ui.clone();
            let confirm_ui = ui.clone();
            let import_label = if selected_count == 0 {
                "Import".to_owned()
            } else {
                format!("Import {}", ui::plural(selected_count, "preset", "presets"))
            };
            let import_button = button()
                .test_id("import-presets-confirm")
                .app_class(ui::PRESSABLE)
                .disabled(selected_count == 0)
                .h(px(34.0))
                .px(px(16.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(ui::SAVE_SURFACE)
                .text_color(ui::SAVE_FOREGROUND)
                .when(selected_count == 0, |b| b.opacity(0.5))
                .on_press(move || {
                    confirm_ui.edit(|w| {
                        let Some(session) = w.preset_import.as_ref() else {
                            return;
                        };
                        let conflict = session.conflict;
                        let selected = w
                            .registry
                            .registry()
                            .map(|reg| session.selected_actionable(reg))
                            .unwrap_or_default();
                        if selected.is_empty() {
                            return;
                        }
                        match w.registry.import_presets(&selected, conflict) {
                            Ok(summary) => {
                                w.preset_import = None;
                                w.preset_import_notice = Some(summary.message());
                                if w.skills.catalog().is_none() {
                                    w.skills.reload();
                                }
                            }
                            Err(err) => {
                                if let Some(session) = w.preset_import.as_mut() {
                                    session.error = Some(err);
                                }
                            }
                        }
                    });
                })
                .child(
                    text(import_label)
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                );

            panel = panel.child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(ui::secondary_button("Cancel", move || close(&cancel_ui)))
                    .child(import_button),
            );
        }
    }

    let dismiss_ui = ui.clone();
    dialog()
        .label(title)
        .on_cancel(move || close(&dismiss_ui))
        .child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .bg(move || theme().foreground.opacity(0.25))
                .child(panel),
        )
}

#[cfg(test)]
mod tests {
    use agent_env::mcp::registry::editor::ImportConflict;
    use agent_env::mcp::registry::{Preset, Registry};
    use agent_env::skills_manager::ImportedPreset;

    use super::*;

    fn imported(name: &str, skills: &[&str]) -> ImportedPreset {
        ImportedPreset {
            name: name.into(),
            description: None,
            skills: skills.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn import_session_defaults_to_skip_and_enables_mergeable_presets() {
        let mut reg = Registry::default();
        reg.presets.insert(
            "existing-rust".into(),
            Preset {
                name: "Rust".into(),
                description: Some("Local desc".into()),
                skills: ["rust-best"].into_iter().map(str::to_owned).collect(),
                mcps: ["local-mcp"].into_iter().map(str::to_owned).collect(),
            },
        );
        reg.presets.insert(
            "existing-same".into(),
            Preset {
                name: "Same".into(),
                description: Some("Already complete".into()),
                skills: ["alpha"].into_iter().map(str::to_owned).collect(),
                mcps: Default::default(),
            },
        );

        let discovered = vec![
            imported("Rust", &["rust-best", "rust-review"]),
            imported("Same", &["alpha"]),
            imported("Writing", &["de-slopify"]),
        ];

        let mut session = ImportSession::loading(1);
        session.finish_load(Ok(discovered), Some(&reg));

        // Default Skip selects only new presets.
        assert_eq!(session.conflict, ImportConflict::Skip);
        assert_eq!(
            session
                .selected_actionable(&reg)
                .into_iter()
                .map(|p| p.name)
                .collect::<Vec<_>>(),
            vec!["Writing"]
        );

        // Switching to MergeSkills auto-selects Rust (+1 skill) and leaves Same as UpToDate.
        session.set_conflict(ImportConflict::MergeSkills, &reg);
        assert_eq!(
            session
                .selected_actionable(&reg)
                .into_iter()
                .map(|p| p.name)
                .collect::<Vec<_>>(),
            vec!["Rust", "Writing"]
        );

        // Select/deselect all respects actionable rows only.
        session.deselect_all();
        assert!(session.selected_actionable(&reg).is_empty());
        session.select_all(&reg);
        assert_eq!(session.actionable_names(&reg), vec!["Rust", "Writing"]);
        assert_eq!(session.selected_actionable(&reg).len(), 2);

        // Switching back to Skip deselects existing presets.
        session.set_conflict(ImportConflict::Skip, &reg);
        assert_eq!(
            session
                .selected_actionable(&reg)
                .into_iter()
                .map(|p| p.name)
                .collect::<Vec<_>>(),
            vec!["Writing"]
        );
    }
}
