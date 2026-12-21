//! Shared confirmation and prompt dialogs for the desktop workspace.

use agent_env::ResourceKind;
use agent_env::blocker::ConfirmableBlocker;
use agent_env::project::mcp::plan::ActionKind;
use agent_env::project::{Confirmation, Manifest};
use nsh_base::{button, dialog, theme};
use nsh_core::prelude::*;

use crate::ui::{
    PRESSABLE, border, card_surface, destructive_button, destructive_secondary_button,
    library_disclosure, muted_foreground, plural, primary_button, secondary_button,
    workspace_surface,
};
use crate::{Destination, ProjectPrompt, RegistryPrompt, Ui, Workspace, registry};

/// Structured, safe presentation for a [`ProjectPrompt`] confirmation dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfirmationCopy {
    pub(crate) title: String,
    pub(crate) consequence: String,
    pub(crate) items: Vec<String>,
    pub(crate) primary_label: String,
    pub(crate) is_destructive: bool,
    pub(crate) details_lines: Vec<String>,
}

impl ConfirmationCopy {
    /// Returns the allowlisted clipboard text for the collapsible Details panel.
    pub(crate) fn details_clipboard_text(&self) -> String {
        self.details_lines.join("\n")
    }
}

/// Safe summary and recovery action for unexpected/unknown failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SafeFailure {
    pub(crate) summary: &'static str,
    pub(crate) recovery: &'static str,
}

/// Maps an unknown/raw error into a safe user-facing summary and recovery hint
/// without exposing raw engine errors or secret values.
pub(crate) fn safe_unknown_failure(_raw: &str) -> SafeFailure {
    SafeFailure {
        summary: "The operation could not be completed.",
        recovery: "Review the project state and try again.",
    }
}

/// Formats a pluralized count of affected projects (`0 projects`, `1 project`, `3 projects`).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by tests and downstream delete/warning copy")
)]
pub(crate) fn affected_projects_label(count: usize) -> String {
    plural(count, "project", "projects")
}

/// Formats matching trigger, title, consequence, and action labels for missing selections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MissingSelectionCopy {
    pub(crate) title: String,
    pub(crate) consequence: String,
    pub(crate) action_label: String,
}

pub(crate) fn missing_selection_copy(kind: ResourceKind, count: usize) -> MissingSelectionCopy {
    let noun = match kind {
        ResourceKind::Preset => plural(count, "preset", "presets"),
        ResourceKind::McpServer => plural(count, "server", "servers"),
        ResourceKind::Skill => plural(count, "skill", "skills"),
    };
    let action_label = format!("Disable {noun}");
    let title = format!("{action_label}?");
    let consequence = format!("Disable {noun} missing from the library in this project?");
    MissingSelectionCopy {
        title,
        consequence,
        action_label,
    }
}

/// Maps a [`ProjectPrompt::Initialize`] into standardized confirmation copy.
pub(crate) fn describe_initialize(root: &std::path::Path) -> ConfirmationCopy {
    let manifest_path = Manifest::path_in(root);
    ConfirmationCopy {
        title: "Initialize project?".to_owned(),
        consequence: "Create a project manifest in this folder with detected agents enabled."
            .to_owned(),
        items: Vec::new(),
        primary_label: "Initialize and open".to_owned(),
        is_destructive: false,
        details_lines: vec![format!("Manifest: {}", manifest_path.display())],
    }
}

/// Maps every [`ConfirmableBlocker`] variant in a [`Confirmation`] to safe desktop copy,
/// keeping the original [`Confirmation`] intact.
pub(crate) fn describe_confirmation(confirmation: &Confirmation) -> ConfirmationCopy {
    describe_blockers(&confirmation.blockers)
}

/// Maps a slice of [`ConfirmableBlocker`] variants into safe desktop confirmation copy.
pub(crate) fn describe_blockers(blockers: &[ConfirmableBlocker]) -> ConfirmationCopy {
    let mut items = Vec::with_capacity(blockers.len());
    let mut details_lines = Vec::new();
    let mut has_create_manifest = false;
    let mut has_local_edit = false;
    let mut has_unmanaged_collision = false;
    let mut has_foreign_target = false;
    let mut has_embedded_git = false;
    let mut has_mcp_remove = false;
    let mut has_mcp_overwrite = false;

    for blocker in blockers {
        match blocker {
            ConfirmableBlocker::CreateManifest { path } => {
                has_create_manifest = true;
                items.push("Initialize this folder as an agent-env project.".to_owned());
                details_lines.push(format!("Manifest: {}", path.display()));
            }
            ConfirmableBlocker::LocalEditLoss {
                skill,
                path,
                live_hash,
            } => {
                has_local_edit = true;
                items.push(format!(
                    "Local edits to skill '{skill}' will be overwritten."
                ));
                details_lines.push(format!(
                    "Skill: {skill} | Path: {} | Fingerprint: {live_hash}",
                    path.display()
                ));
            }
            ConfirmableBlocker::UnmanagedCanonicalCollision {
                skill,
                path,
                live_hash,
            } => {
                has_unmanaged_collision = true;
                items.push(format!(
                    "Unmanaged local copy of skill '{skill}' will be replaced."
                ));
                details_lines.push(format!(
                    "Skill: {skill} | Path: {} | Fingerprint: {live_hash}",
                    path.display()
                ));
            }
            ConfirmableBlocker::ForeignSymlinkTarget {
                skill,
                path,
                entry_fingerprint,
            } => {
                has_foreign_target = true;
                items.push(format!(
                    "Foreign target blocking skill '{skill}' will be replaced."
                ));
                details_lines.push(format!(
                    "Skill: {skill} | Path: {} | Target: {entry_fingerprint}",
                    path.display()
                ));
            }
            ConfirmableBlocker::EmbeddedGitRepo {
                skill,
                path,
                git_path,
            } => {
                has_embedded_git = true;
                items.push(format!(
                    "Embedded Git metadata inside skill '{skill}' will be lost."
                ));
                details_lines.push(format!(
                    "Skill: {skill} | Path: {} | Git: {}",
                    path.display(),
                    git_path.display()
                ));
            }
            // Allowlist strictly server, agent display name, and action kind.
            // Never emit `write` (`PendingWrite`), secret values, or raw engine errors.
            ConfirmableBlocker::McpEdit {
                server,
                agent,
                action,
                write: _,
                fields: _,
            } => {
                let agent_name = agent_env::agent::display_name(agent);
                match action {
                    ActionKind::Remove => {
                        has_mcp_remove = true;
                        items.push(format!(
                            "Manual edits or extra settings for MCP server '{server}' in {agent_name} will be removed."
                        ));
                    }
                    ActionKind::Create
                    | ActionKind::Adopt
                    | ActionKind::Update
                    | ActionKind::Forget
                    | ActionKind::Recover => {
                        has_mcp_overwrite = true;
                        items.push(format!(
                            "Manual edits to MCP server '{server}' in {agent_name} will be overwritten."
                        ));
                    }
                }
                details_lines.push(format!(
                    "MCP Server: {server} | Agent: {agent_name} | Action: {action}"
                ));
            }
        }
    }

    let destructive_kinds = usize::from(has_local_edit)
        + usize::from(has_unmanaged_collision)
        + usize::from(has_foreign_target)
        + usize::from(has_embedded_git)
        + usize::from(has_mcp_remove)
        + usize::from(has_mcp_overwrite);
    let is_destructive = destructive_kinds > 0;

    let (title, consequence, primary_label) = if !is_destructive && has_create_manifest {
        (
            "Initialize project?".to_owned(),
            "Create a project manifest in this folder and apply your changes.".to_owned(),
            "Initialize and apply".to_owned(),
        )
    } else if destructive_kinds == 1 && !has_create_manifest {
        if has_local_edit {
            (
                "Overwrite local edits?".to_owned(),
                "Applying this change will overwrite local edits in this project.".to_owned(),
                "Overwrite local edits".to_owned(),
            )
        } else if has_unmanaged_collision {
            (
                "Replace unmanaged copy?".to_owned(),
                "Applying this change will replace an unmanaged local skill copy.".to_owned(),
                "Replace unmanaged copy".to_owned(),
            )
        } else if has_foreign_target {
            (
                "Replace foreign target?".to_owned(),
                "Applying this change will replace a foreign file or symlink at the target path."
                    .to_owned(),
                "Replace foreign target".to_owned(),
            )
        } else if has_embedded_git {
            (
                "Remove embedded Git repository?".to_owned(),
                "Applying this change will discard embedded Git metadata inside the skill."
                    .to_owned(),
                "Remove embedded Git".to_owned(),
            )
        } else if has_mcp_remove {
            (
                "Remove edited MCP entry?".to_owned(),
                "Applying this change will remove manual edits or extra MCP settings.".to_owned(),
                "Remove MCP entry".to_owned(),
            )
        } else {
            (
                "Overwrite MCP entry?".to_owned(),
                "Applying this change will overwrite manual edits in the native MCP config."
                    .to_owned(),
                "Overwrite MCP entry".to_owned(),
            )
        }
    } else if has_create_manifest {
        (
            "Initialize project and overwrite changes?".to_owned(),
            "This change will initialize the project and overwrite or replace existing files."
                .to_owned(),
            "Initialize and overwrite".to_owned(),
        )
    } else {
        (
            "Confirm destructive changes?".to_owned(),
            "This change will overwrite or remove existing local files or settings.".to_owned(),
            "Apply and overwrite".to_owned(),
        )
    };

    ConfirmationCopy {
        title,
        consequence,
        items,
        primary_label,
        is_destructive,
        details_lines,
    }
}

/// Shared full-window modal dialog shell modeled on `presets/import_dialog.rs`.
///
/// Mounts over the entire window (dimming the sidebar too), contains focus,
/// supports Escape dismissal, scrolls long content independently, and renders
/// equal-height right-aligned footer controls.
#[expect(
    clippy::too_many_arguments,
    reason = "shared shell accepts explicit dialog slots without boxing a config struct"
)]
pub(crate) fn modal_shell(
    test_id: &'static str,
    title: impl Into<String>,
    consequence: impl Into<String>,
    width: f32,
    destructive: bool,
    on_cancel: impl Fn() + 'static,
    body: Option<AnyElement>,
    footer: AnyElement,
) -> AnyElement {
    let title = title.into();
    let consequence = consequence.into();
    let role = if destructive {
        AccessibilityRole::AlertDialog
    } else {
        AccessibilityRole::Dialog
    };

    let mut panel = view()
        .test_id(test_id)
        .w(px(width))
        .max_w(percentage(0.92))
        .max_h(px(580.0))
        .p_5()
        .gap(px(14.0))
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(card_surface)
        .shadow_md()
        .child(
            view()
                .gap_1()
                .child(
                    text(title.clone())
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(consequence)
                        .text_size(px(12.5))
                        .text_color(muted_foreground),
                ),
        );

    if let Some(content) = body {
        panel = panel.child(content);
    }

    panel = panel.child(footer);

    dialog()
        .label(title)
        .role(role)
        .on_cancel(on_cancel)
        .child(
            view()
                .flex_1()
                .p_4()
                .items_center()
                .justify_center()
                .bg(move || theme().foreground.opacity(0.25))
                .child(panel),
        )
        .into_element()
}

fn details_disclosure(
    details_lines: Vec<String>,
    clipboard_text: String,
    paths: Vec<std::path::PathBuf>,
) -> impl IntoElement + use<> {
    let expanded = signal(false);
    let copy_label = signal("Copy details");

    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    button()
                        .test_id("dialog-details-toggle")
                        .app_class(PRESSABLE)
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .text_color(muted_foreground)
                        .on_press(move || expanded.update(|open| *open = !*open))
                        .child(dynamic(move || library_disclosure(expanded.get())))
                        .child(
                            text("Details")
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM),
                        ),
                )
                .child(dynamic(move || {
                    if !expanded.get() {
                        return view().into_element();
                    }
                    let text_to_copy = clipboard_text.clone();
                    button()
                        .test_id("dialog-details-copy")
                        .app_class(PRESSABLE)
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(border)
                        .bg(workspace_surface)
                        .on_press(move || {
                            let payload = text_to_copy.clone();
                            spawn(async move {
                                copy_label.set(match set_clipboard_text(payload).await {
                                    ClipboardWrite::Failed => "Copy failed. Retry",
                                    ClipboardWrite::Requested => "Copy requested",
                                    ClipboardWrite::Written => "Details copied",
                                });
                            });
                        })
                        .child(
                            text(copy_label.get())
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .into_element()
                })),
        )
        .child(dynamic(move || {
            if !expanded.get() {
                return view().into_element();
            }
            let mut list = view().p(px(10.0)).gap_1();
            for (index, path) in paths.iter().enumerate() {
                let context = if paths.len() == 1 {
                    "destination path".to_owned()
                } else {
                    format!("destination path {}", index + 1)
                };
                list = list.child(crate::paths::row(&context, path, None));
            }
            for line in &details_lines {
                list = list.child(
                    text(line.clone())
                        .text_size(px(11.5))
                        .text_color(muted_foreground),
                );
            }
            view()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(workspace_surface)
                .overflow_hidden()
                .child(scroll().max_h(px(150.0)).child(list))
                .into_element()
        }))
}

pub(crate) fn apply_prompt(
    ui: &Ui,
    _state: &Workspace,
    prompt: &ProjectPrompt,
) -> impl IntoElement + use<> {
    let copy = match prompt {
        ProjectPrompt::Initialize(root) => describe_initialize(root),
        ProjectPrompt::Apply(confirmation) => describe_confirmation(confirmation),
    };

    // Keep typed filesystem destinations separate from the allowlisted diagnostic text.
    let mut paths = Vec::new();
    let mut folder = None;
    match prompt {
        ProjectPrompt::Initialize(root) => {
            folder = Some(root.as_path());
            paths.push(Manifest::path_in(root));
        }
        ProjectPrompt::Apply(confirmation) => {
            for blocker in &confirmation.blockers {
                if let Some(path) = blocker.path() {
                    paths.push(path.to_owned());
                }
                match blocker {
                    ConfirmableBlocker::CreateManifest { path } => folder = path.parent(),
                    ConfirmableBlocker::EmbeddedGitRepo { git_path, .. } => {
                        paths.push(git_path.clone())
                    }
                    _ => {}
                }
            }
        }
    }
    let mut content_col = view().gap_3();
    if let Some(folder) = folder {
        content_col = content_col.child(crate::paths::chosen_folder(folder));
    }
    let has_content = !copy.items.is_empty() || !copy.details_lines.is_empty();
    if !copy.items.is_empty() {
        let mut list = view().p_3().gap_2();
        for item in &copy.items {
            list = list.child(text(format!("• {item}")).text_size(px(12.5)));
        }
        content_col = content_col.child(
            view()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(workspace_surface)
                .overflow_hidden()
                .child(scroll().max_h(px(180.0)).child(list)),
        );
    }
    if !copy.details_lines.is_empty() {
        let clipboard_text = copy.details_clipboard_text();
        content_col = content_col.child(details_disclosure(
            copy.details_lines.clone(),
            clipboard_text,
            paths,
        ));
    }

    let confirm_ui = ui.clone();
    let cancel_btn_ui = ui.clone();
    let cancel_esc_ui = ui.clone();
    let confirm_button = if copy.is_destructive {
        destructive_button(copy.primary_label.clone(), false, move || {
            confirm_ui.edit(Workspace::confirm)
        })
        .into_element()
    } else {
        primary_button(copy.primary_label.clone(), false, move || {
            confirm_ui.edit(Workspace::confirm)
        })
        .into_element()
    };

    let footer = view()
        .flex_row()
        .items_center()
        .justify_end()
        .gap_2()
        .flex_shrink_0()
        .child(secondary_button("Cancel", move || {
            cancel_btn_ui.edit(Workspace::cancel)
        }))
        .child(confirm_button)
        .into_element();

    modal_shell(
        "apply-prompt",
        copy.title,
        copy.consequence,
        480.0,
        copy.is_destructive,
        move || cancel_esc_ui.edit(Workspace::cancel),
        has_content.then(|| content_col.into_element()),
        footer,
    )
}

pub(crate) fn registry_prompt(ui: &Ui, prompt: &RegistryPrompt) -> impl IntoElement + use<> {
    let dismiss_ui = ui.clone();
    let cancel_ui = ui.clone();

    match prompt {
        RegistryPrompt::Discard(_) => {
            let discard_ui = ui.clone();
            let save_ui = ui.clone();
            let footer = view()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .flex_shrink_0()
                .child(secondary_button("Cancel", move || {
                    cancel_ui.edit(|w| w.registry_prompt = None)
                }))
                .child(destructive_secondary_button("Discard", move || {
                    discard_ui.edit(|w| {
                        w.discard_and_continue();
                    })
                }))
                .child(primary_button("Save", false, move || {
                    save_ui.edit(|w| {
                        w.save_and_continue_discard();
                    })
                }))
                .into_element();

            modal_shell(
                "registry-prompt",
                "Unsaved changes",
                "Save your changes before leaving, or discard them.",
                460.0,
                true,
                move || dismiss_ui.edit(|w| w.registry_prompt = None),
                None,
                footer,
            )
            .into_element()
        }
        RegistryPrompt::Delete(item, preview) => {
            let (kind, action) = match item {
                registry::Delete::Preset(_) => ("preset", "Delete preset"),
                registry::Delete::Server(_) => ("MCP server", "Delete server"),
            };
            let blocked = !preview.references.is_empty();
            let consequence = if blocked {
                "Remove this server from the following presets before deleting it."
            } else {
                "Deployments may remain active. Disable missing selections in each affected project's Resources list."
            };
            let mut body = view().gap_2();
            if preview.discards_draft && !blocked {
                body = body.child(
                    text(format!(
                        "Unsaved edits to “{}” will be discarded.",
                        preview.name
                    ))
                    .text_sm()
                    .text_color(crate::ui::destructive),
                );
            }
            for (id, name) in &preview.references {
                let edit_ui = ui.clone();
                let id = id.clone();
                body = body.child(secondary_button(format!("Edit preset {name}"), move || {
                    edit_ui.edit(|w| {
                        w.registry_prompt = None;
                        w.request(Destination::Preset(id.clone()));
                    });
                }));
            }
            let usage = ui.usage.get();
            let (usage_kind, usage_id) = match item {
                registry::Delete::Preset(_) => (ResourceKind::Preset, preview.name.as_str()),
                registry::Delete::Server(id) => (ResourceKind::McpServer, id.as_str()),
            };
            let has_usage = usage.checked_projects > 0 || usage.has_unknown();
            if has_usage {
                let mut usage_box = view()
                    .p_3()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .bg(workspace_surface)
                    .child(
                        text(usage.label(usage_kind, usage_id))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        text(usage.advisory_note())
                            .text_size(px(11.5))
                            .text_color(muted_foreground),
                    );
                for proj in usage.projects_for(usage_kind, usage_id) {
                    usage_box = usage_box.child(
                        text(format!("• {}", proj.label))
                            .text_size(px(12.0))
                            .text_color(muted_foreground),
                    );
                }
                body = body.child(usage_box);
            }
            let confirm = ui.clone();
            let cancel = move || {
                cancel_ui.edit(|w| w.registry_prompt = None);
                let row = cancel_ui.preset_row;
                let origin = cancel_ui.preset_menu_origin;
                // The modal owner disappears on cancel. After the sidebar remounts,
                // move one Tab stop past the row to its menu button.
                cancel_ui.owner.run(|| {
                    request_animation_frame(move |_| {
                        if origin.get_untracked().is_some() {
                            row.focus_past(None, true);
                            origin.set(None);
                        }
                    })
                });
            };
            let footer = dialog_footer([
                secondary_button("Cancel", cancel.clone()).into_element(),
                destructive_button(action, blocked, move || {
                    confirm.preset_menu_origin.set(None);
                    confirm.edit(|w| {
                        if w.commit_registry_delete() {
                            confirm.add_preset.focus();
                        }
                    })
                })
                .into_element(),
            ]);
            modal_shell(
                "registry-prompt",
                format!("Delete {kind} “{}”?", preview.name),
                consequence,
                460.0,
                true,
                cancel,
                (blocked || preview.discards_draft || has_usage)
                    .then(|| scroll().max_h(px(260.)).child(body).into_element()),
                footer,
            )
            .into_element()
        }
        RegistryPrompt::Missing(kind, ids) => {
            let copy = missing_selection_copy(*kind, ids.len());
            let confirm_ui = ui.clone();
            let footer = view()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .flex_shrink_0()
                .child(secondary_button("Cancel", move || {
                    cancel_ui.edit(|w| w.registry_prompt = None)
                }))
                .child(destructive_button(copy.action_label, false, move || {
                    confirm_ui.edit(|w| {
                        if let Some(RegistryPrompt::Missing(kind, ids)) = w.registry_prompt.take()
                            && let Some(intent) =
                                w.project().and_then(|p| p.disable_missing(kind, ids))
                        {
                            w.apply(intent);
                        }
                    })
                }))
                .into_element();

            let body = (!ids.is_empty()).then(|| {
                let mut list = view().p_3().gap_1();
                for id in ids {
                    list = list.child(text(format!("• {id}")).text_size(px(12.5)));
                }
                view()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .bg(workspace_surface)
                    .overflow_hidden()
                    .child(scroll().max_h(px(160.0)).child(list))
                    .into_element()
            });

            modal_shell(
                "registry-prompt",
                copy.title,
                copy.consequence,
                460.0,
                true,
                move || dismiss_ui.edit(|w| w.registry_prompt = None),
                body,
                footer,
            )
            .into_element()
        }
    }
}

/// Helper to build a standardized right-aligned dialog footer (used by `import_dialog.rs`).
pub(crate) fn dialog_footer(buttons: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    view()
        .flex_row()
        .items_center()
        .justify_end()
        .gap_2()
        .flex_shrink_0()
        .children(buttons)
        .into_element()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use agent_env::ResourceKind;
    use agent_env::blocker::ConfirmableBlocker;
    use agent_env::project::mcp::journal::{EntryState, PendingWrite};
    use agent_env::project::mcp::plan::ActionKind;
    use agent_env::project::{ApplyOutcome, Manifest, Project, Request};
    use agent_env::registry::Registry;
    use agent_env::skill::Skill;

    use super::*;
    use crate::ActiveRoute;

    fn dummy_write() -> PendingWrite {
        PendingWrite {
            before: EntryState::Absent,
            after: EntryState::Absent,
        }
    }

    #[test]
    fn maps_every_confirmable_blocker_variant_with_specific_verbs_and_allowlisted_details() {
        let cases: Vec<(&str, ConfirmableBlocker, &str, bool, &str)> = vec![
            (
                "create_manifest",
                ConfirmableBlocker::CreateManifest {
                    path: PathBuf::from("/tmp/proj/.agent-env.toml"),
                },
                "Initialize and apply",
                false,
                "Manifest: /tmp/proj/.agent-env.toml",
            ),
            (
                "local_edit_loss",
                ConfirmableBlocker::LocalEditLoss {
                    skill: "rust-review".into(),
                    path: PathBuf::from(".agents/skills/rust-review"),
                    live_hash: "sha256:deadbeef".into(),
                },
                "Overwrite local edits",
                true,
                "Fingerprint: sha256:deadbeef",
            ),
            (
                "unmanaged_collision",
                ConfirmableBlocker::UnmanagedCanonicalCollision {
                    skill: "notes".into(),
                    path: PathBuf::from(".agents/skills/notes"),
                    live_hash: "sha256:cafebabe".into(),
                },
                "Replace unmanaged copy",
                true,
                "Fingerprint: sha256:cafebabe",
            ),
            (
                "foreign_symlink",
                ConfirmableBlocker::ForeignSymlinkTarget {
                    skill: "notes".into(),
                    path: PathBuf::from(".codex/skills/notes"),
                    entry_fingerprint: "symlink:../elsewhere".into(),
                },
                "Replace foreign target",
                true,
                "Target: symlink:../elsewhere",
            ),
            (
                "embedded_git",
                ConfirmableBlocker::EmbeddedGitRepo {
                    skill: "nested".into(),
                    path: PathBuf::from(".agents/skills/nested"),
                    git_path: PathBuf::from(".agents/skills/nested/.git"),
                },
                "Remove embedded Git",
                true,
                "Git: .agents/skills/nested/.git",
            ),
            (
                "mcp_remove",
                ConfirmableBlocker::McpEdit {
                    server: "github".into(),
                    agent: "codex",
                    action: ActionKind::Remove,
                    write: dummy_write(),
                    fields: " (secret_token=ghp_super_secret)".into(),
                },
                "Remove MCP entry",
                true,
                "MCP Server: github | Agent: Codex | Action: Remove",
            ),
            (
                "mcp_update",
                ConfirmableBlocker::McpEdit {
                    server: "linear".into(),
                    agent: "claude_code",
                    action: ActionKind::Update,
                    write: dummy_write(),
                    fields: " (api_key=sk_live_secret)".into(),
                },
                "Overwrite MCP entry",
                true,
                "MCP Server: linear | Agent: Claude Code | Action: Update",
            ),
        ];

        for (name, blocker, expected_verb, expected_destructive, expected_detail) in cases {
            let blockers = vec![blocker.clone()];
            let copy = describe_blockers(&blockers);
            assert_eq!(copy.primary_label, expected_verb, "variant {name}");
            assert_eq!(copy.is_destructive, expected_destructive, "variant {name}");
            assert_eq!(copy.items.len(), 1, "variant {name}");
            let clip = copy.details_clipboard_text();
            assert!(
                clip.contains(expected_detail),
                "variant {name}: expected '{expected_detail}' in '{clip}'"
            );
            // Raw hashes/paths stay inside Details, not the headline consequence.
            assert!(
                !copy.consequence.contains("sha256:"),
                "variant {name}: hash leaked into consequence"
            );
            // Secret values and PendingWrite must never reach text or clipboard.
            assert!(!clip.contains("ghp_super_secret"), "secret leaked");
            assert!(!clip.contains("sk_live_secret"), "secret leaked");
            assert!(!clip.contains("PendingWrite"), "write struct leaked");
            assert!(
                !copy.items[0].contains("ghp_super_secret"),
                "secret leaked into item"
            );
            assert_eq!(blockers, vec![blocker]);
        }
    }

    #[test]
    fn mixed_blockers_list_all_consequences_including_initialization() {
        let blockers = vec![
            ConfirmableBlocker::CreateManifest {
                path: PathBuf::from("/tmp/p/.agent-env.toml"),
            },
            ConfirmableBlocker::LocalEditLoss {
                skill: "alpha".into(),
                path: PathBuf::from(".agents/skills/alpha"),
                live_hash: "sha256:1111".into(),
            },
            ConfirmableBlocker::EmbeddedGitRepo {
                skill: "beta".into(),
                path: PathBuf::from(".agents/skills/beta"),
                git_path: PathBuf::from(".agents/skills/beta/.git"),
            },
        ];

        let copy = describe_blockers(&blockers);
        assert!(copy.is_destructive);
        assert_eq!(copy.primary_label, "Initialize and overwrite");
        assert_eq!(copy.items.len(), 3);
        assert!(copy.items[0].contains("Initialize"));
        assert!(copy.items[1].contains("alpha"));
        assert!(copy.items[2].contains("beta"));
        assert_eq!(copy.details_lines.len(), 3);
    }

    #[test]
    fn long_names_and_unknown_failures_stay_safe() {
        let long_name = "very-long-skill-name-".repeat(12);
        let blockers = vec![ConfirmableBlocker::LocalEditLoss {
            skill: long_name.clone(),
            path: PathBuf::from(format!(".agents/skills/{long_name}")),
            live_hash: "sha256:abcd".into(),
        }];
        let copy = describe_blockers(&blockers);
        assert!(copy.items[0].contains(&long_name));
        assert!(copy.details_clipboard_text().contains(&long_name));

        let safe = safe_unknown_failure("raw sqlite error: token=secret123 at /private/var");
        assert!(!safe.summary.contains("secret123"));
        assert!(!safe.recovery.contains("sqlite"));
    }

    #[test]
    fn pluralization_matches_0_1_many_for_servers_presets_and_projects() {
        let s0 = missing_selection_copy(ResourceKind::McpServer, 0);
        assert_eq!(s0.action_label, "Disable 0 servers");
        assert_eq!(s0.title, "Disable 0 servers?");

        let s1 = missing_selection_copy(ResourceKind::McpServer, 1);
        assert_eq!(s1.action_label, "Disable 1 server");
        assert_eq!(s1.title, "Disable 1 server?");

        let s3 = missing_selection_copy(ResourceKind::McpServer, 3);
        assert_eq!(s3.action_label, "Disable 3 servers");
        assert_eq!(s3.title, "Disable 3 servers?");

        let p1 = missing_selection_copy(ResourceKind::Preset, 1);
        assert_eq!(p1.action_label, "Disable 1 preset");
        assert_eq!(p1.title, "Disable 1 preset?");

        let p2 = missing_selection_copy(ResourceKind::Preset, 2);
        assert_eq!(p2.action_label, "Disable 2 presets");

        assert_eq!(affected_projects_label(0), "0 projects");
        assert_eq!(affected_projects_label(1), "1 project");
        assert_eq!(affected_projects_label(4), "4 projects");
    }

    #[test]
    fn cancellation_performs_no_writes_and_stale_confirmation_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("proj");
        let skill_src = temp.path().join("src-skill");
        let reg_dir = temp.path().join("reg");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&skill_src).unwrap();
        std::fs::write(skill_src.join("SKILL.md"), "Original").unwrap();

        // 1. Cancel initialization without writing manifest.
        let mut ws = Workspace::default();
        ws.navigate(Destination::Project(root.clone()));
        assert!(matches!(ws.prompt, Some(ProjectPrompt::Initialize(_))));
        ws.cancel();
        assert!(ws.prompt.is_none());
        assert!(!Manifest::path_in(&root).exists());

        // 2. Initialize project with one skill, edit it locally, then test cancel + stale confirm.
        let catalog = Registry {
            skills: Registry::index_skills([Skill {
                name: "demo".into(),
                path: skill_src,
                description: None,
                tags: vec![],
                source_type: None,
                source_ref: None,
            }]),
            ..Registry::default()
        };
        let mut project = Project::with_registry(&root, catalog, reg_dir).unwrap();
        let req = Request::batch([
            Request::disable_agents(["codex", "claude_code", "antigravity"]),
            project.item_request(ResourceKind::Skill, "demo".into(), true),
        ]);
        let ApplyOutcome::Confirm(init_confirm) = project.apply(req).unwrap() else {
            panic!("expected init confirmation");
        };
        assert!(matches!(
            project.confirm(init_confirm).unwrap(),
            ApplyOutcome::Applied
        ));

        let local_file = root.join(".agents/skills/demo/SKILL.md");
        std::fs::write(&local_file, "Edited v1").unwrap();
        project.refresh().unwrap();

        let repair = project.repair_item_request(ResourceKind::Skill, "demo".into());
        let ApplyOutcome::Confirm(confirm_v1) = project.apply(repair).unwrap() else {
            panic!("expected local edit loss confirmation");
        };
        let copy = describe_confirmation(&confirm_v1);
        assert_eq!(copy.primary_label, "Overwrite local edits");
        assert!(copy.is_destructive);

        // Cancel leaves local edit intact.
        let mut ws2 = Workspace {
            route: ActiveRoute::Project {
                project: Box::new(project),
                detail: None,
            },
            prompt: Some(ProjectPrompt::Apply(confirm_v1)),
            ..Workspace::default()
        };
        ws2.cancel();
        assert!(ws2.prompt.is_none());
        assert_eq!(std::fs::read_to_string(&local_file).unwrap(), "Edited v1");

        // Stale confirmation: obtain a confirmation for v1, then edit to v2 before confirming.
        let repair_again = ws2
            .project()
            .unwrap()
            .repair_item_request(ResourceKind::Skill, "demo".into());
        ws2.apply(repair_again);
        assert!(matches!(ws2.prompt, Some(ProjectPrompt::Apply(_))));
        std::fs::write(&local_file, "Edited v2").unwrap();
        ws2.confirm();
        // Must NOT overwrite Edited v2; instead re-prompts with fresh confirmation.
        assert_eq!(std::fs::read_to_string(&local_file).unwrap(), "Edited v2");
        assert!(matches!(ws2.prompt, Some(ProjectPrompt::Apply(_))));
    }

    #[test]
    fn discard_prompt_failed_save_retains_draft_and_valid_save_navigates_once() {
        let temp = tempfile::tempdir().unwrap();
        let reg_dir = temp.path().join("reg");
        std::fs::create_dir_all(&reg_dir).unwrap();

        let mut ws = Workspace {
            registry: registry::Editor::with_path(Ok(reg_dir)),
            ..Workspace::default()
        };
        let preset_id = ws.registry.add_preset().expect("should create preset");
        ws.route = ActiveRoute::Preset(preset_id);

        // Set an invalid (blank) preset name so Save fails validation.
        ws.registry.preset_draft.as_mut().unwrap().1.name = "   ".into();
        assert!(ws.registry.dirty());

        // Trigger Discard prompt manually as when navigating away with dirty preset.
        ws.registry_prompt = Some(RegistryPrompt::Discard(Destination::Presets));

        // Failed Save retains draft and stays on Preset route.
        assert!(!ws.save_and_continue_discard());
        assert!(ws.is_preset());
        assert!(ws.registry.preset_dirty());
        assert!(ws.registry_prompt.is_none());

        // Fix name, trigger Discard prompt again, Save succeeds and navigates once.
        ws.registry.preset_draft.as_mut().unwrap().1.name = "Valid Preset".into();
        ws.registry_prompt = Some(RegistryPrompt::Discard(Destination::Presets));
        assert!(ws.save_and_continue_discard());
        assert!(ws.is_presets());
        assert!(ws.registry_prompt.is_none());
        // Calling a second time is a no-op (navigated exactly once).
        assert!(!ws.save_and_continue_discard());
    }
}
