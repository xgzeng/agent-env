//! Explicit one-shot inspection of the current editor draft.
use agent_env::mcp::{McpServer, valid_id};
use nsh_core::prelude::*;

use super::editor::{Editor, Page};
use crate::{Ui, mcp_inspector, ui};

pub(super) enum ProbeState {
    Running(u64),
    Failed(String),
    Connected(String),
}

fn validated(editor: &Editor) -> Result<McpServer, String> {
    let server = editor
        .draft
        .as_ref()
        .ok_or("Open a server first.")?
        .server()?;
    if !valid_id(&server.name) {
        return Err("Enter a server name using letters, digits, hyphens or underscores.".into());
    }
    if let Some(reason) = server.connection.validation_error() {
        return Err(format!("Invalid server. {reason}."));
    }
    Ok(server)
}

fn active(editor: &Editor, run: u64) -> bool {
    matches!(editor.probe, Some(ProbeState::Running(id)) if id == run)
}

pub(super) fn start_probe(ui: &Ui) {
    let parsed = validated(&ui.workspace.borrow().registry);
    let server = match parsed {
        Ok(server) => server,
        Err(error) => {
            ui.edit(|w| w.registry.probe = Some(ProbeState::Failed(error)));
            return;
        }
    };
    let mut run = 0;
    ui.edit(|w| {
        w.registry.probe_seq += 1;
        run = w.registry.probe_seq;
        w.registry.probe = Some(ProbeState::Running(run));
    });
    let draft = server.clone();
    ui.spawn_blocking(
        move || mcp_inspector::inspect(&draft),
        move |w| w.is_registry() && active(&w.registry, run),
        move |w, report| {
            // A completion can race the polling callback even after a route change.
            if !w.is_registry()
                || !active(&w.registry, run)
                || validated(&w.registry).as_ref() != Ok(&server)
            {
                return;
            }
            if let Page::Server(id) = &w.registry.page
                && w.registry.registry().and_then(|r| r.mcp_servers.get(id)) == Some(&server)
            {
                w.health
                    .record_outcome(id, server.connection, report.to_probe_outcome());
            }
            w.registry.probe = Some(if report.ok {
                ProbeState::Connected(format!(
                    "Connected · {} tools · {} resources · {} prompts",
                    report.tools.len(),
                    report.resources.len() + report.resource_templates.len(),
                    report.prompts.len()
                ))
            } else {
                ProbeState::Failed(report.message)
            });
        },
    );
}

pub(super) fn probe_banner(state: &ProbeState) -> impl IntoElement + use<> {
    let (bg, fg, message): (ui::ThemeColor, ui::ThemeColor, String) = match state {
        ProbeState::Running(_) => (
            ui::info_surface,
            ui::info_foreground,
            "Testing connection…".into(),
        ),
        ProbeState::Connected(message) => {
            (ui::success_surface, ui::success_foreground, message.clone())
        }
        ProbeState::Failed(message) => (ui::error_surface, ui::danger_foreground, message.clone()),
    };
    ui::alert_banner(bg, fg, message)
}
