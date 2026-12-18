//! Shared confirmation and prompt dialogs for the desktop workspace.

use nsh_base::{dialog, theme};
use nsh_core::prelude::*;

use crate::ProjectPrompt;
use crate::ui::{PRESSABLE, SAVE_FOREGROUND, SAVE_SURFACE};
use crate::{Destination, RegistryPrompt, Ui, Workspace, action, missing_kind, registry};
use agent_env::project::Manifest;

fn modal_dialog(
    title: &'static str,
    on_cancel: impl Fn() + 'static,
    content: impl IntoElement,
) -> impl IntoElement {
    dialog().label(title).on_cancel(on_cancel).child(
        view()
            .flex_1()
            .items_center()
            .justify_center()
            .bg(move || theme().foreground.opacity(0.25))
            .child(content),
    )
}

pub(crate) fn apply_prompt(
    ui: &Ui,
    state: &Workspace,
    prompt: &ProjectPrompt,
) -> impl IntoElement + use<> {
    let (title, label) = match prompt {
        ProjectPrompt::Initialize(_) => ("Initialize project?", "Initialize and open"),
        ProjectPrompt::Apply(confirmation) if confirmation.creates_manifest() => {
            ("Initialize project and apply changes?", "Apply")
        }
        ProjectPrompt::Apply(_) => ("Apply over local changes?", "Apply"),
    };
    let mut panel = view()
        .test_id("apply-prompt")
        .p_5()
        .gap_2()
        .child(text(title).font_weight(FontWeight::SEMIBOLD));
    match prompt {
        ProjectPrompt::Initialize(root) => {
            panel = panel.child(text(format!(
                "Create '{}' with all installed agents enabled?",
                Manifest::path_in(root).display()
            )));
        }
        ProjectPrompt::Apply(confirmation) => {
            for blocker in &confirmation.blockers {
                let message = blocker.to_string();
                panel =
                    panel.child(text(state.project().map_or(message.clone(), |project| {
                        project.display_message(&message)
                    })));
            }
        }
    }
    let confirm = ui.clone();
    let discard = ui.clone();
    let buttons = view()
        .flex_row()
        .gap_2()
        .child(action(label, move || confirm.edit(Workspace::confirm)))
        .child(action("Cancel", move || discard.edit(Workspace::cancel)));
    let cancel = ui.clone();
    modal_dialog(
        title,
        move || cancel.edit(Workspace::cancel),
        view()
            .w(px(460.))
            .max_h(px(400.))
            .bg(move || theme().background)
            .rounded_md()
            .child(scroll().child(panel.child(buttons))),
    )
}

pub(crate) fn registry_prompt(ui: &Ui, prompt: &RegistryPrompt) -> impl IntoElement + use<> {
    let is_discard = matches!(prompt, RegistryPrompt::Discard(_));
    let (title, message, label) = match prompt {
        RegistryPrompt::Discard(_) => (
            "Unsaved changes",
            "Save your changes before leaving, or discard them?".to_owned(),
            "Discard",
        ),
        RegistryPrompt::Delete(item, message) => (
            match item {
                registry::Delete::Preset(_) => "Delete preset?",
                registry::Delete::Server(_) => "Delete MCP server?",
            },
            message.clone(),
            "Delete",
        ),
        RegistryPrompt::Missing(kind, ids) => (
            "Disable missing selections?",
            format!(
                "Disable {} missing {} in this project?",
                ids.len(),
                missing_kind(*kind)
            ),
            "Disable selections",
        ),
    };

    let dismiss = ui.clone();
    let cancel = ui.clone();
    let confirm = ui.clone();
    let save_confirm = ui.clone();
    let add_preset = ui.add_preset;
    let mut actions = view()
        .flex_row()
        .justify_end()
        .gap_2()
        .child(action("Cancel", move || {
            cancel.edit(|w| w.registry_prompt = None)
        }))
        .child(action(label, move || {
            confirm.edit(|w| match w.registry_prompt.take() {
                Some(RegistryPrompt::Discard(destination)) => w.navigate(destination),
                Some(RegistryPrompt::Delete(item, _)) => {
                    let deleted_server_id = match &item {
                        registry::Delete::Server(id) => Some(id.clone()),
                        registry::Delete::Preset(_) => None,
                    };
                    let is_preset = deleted_server_id.is_none();
                    if w.registry.delete(item) {
                        if let Some(id) = deleted_server_id {
                            w.health.invalidate(&id);
                        }
                        if is_preset {
                            w.navigate(Destination::Presets);
                        } else {
                            w.navigate(Destination::Registry(registry::Page::Library));
                        }
                        add_preset.focus();
                    }
                    if !w.is_registry() && !w.is_presets() && !w.is_preset() {
                        w.message = w.registry.error().unwrap_or_default().to_owned();
                    }
                }
                Some(RegistryPrompt::Missing(kind, ids)) => {
                    if let Some(intent) = w.project().and_then(|p| p.disable_missing(kind, ids)) {
                        w.apply(intent);
                    }
                }
                None => (),
            })
        }));

    if is_discard {
        actions = actions.child(
            nsh_base::button()
                .app_class(PRESSABLE)
                .h(px(32.0))
                .px(px(14.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(SAVE_SURFACE)
                .text_color(SAVE_FOREGROUND)
                .on_press(move || {
                    save_confirm.edit(|w| {
                        if let Some(RegistryPrompt::Discard(destination)) = w.registry_prompt.take()
                        {
                            let saved = if w.is_preset() {
                                w.commit_preset_fields();
                                !w.registry.preset_dirty()
                            } else {
                                let ok = w.registry.save_server();
                                if ok {
                                    w.prune_health();
                                }
                                ok
                            };
                            if saved {
                                w.navigate(destination);
                            }
                        }
                    })
                })
                .child(
                    text("Save")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        );
    }

    modal_dialog(
        title,
        move || dismiss.edit(|w| w.registry_prompt = None),
        view()
            .max_w(px(460.0))
            .p_5()
            .gap_3()
            .rounded_md()
            .bg(|| theme().background)
            .child(text(title).font_weight(FontWeight::SEMIBOLD))
            .child(text(message))
            .child(actions),
    )
}
