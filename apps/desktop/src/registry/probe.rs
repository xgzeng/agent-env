//! Live MCP server connectivity checks and status banners for the registry views.

use agent_env::mcp::McpServer;
use agent_env::mcp::probe;
use nsh_core::prelude::*;

use crate::Ui;
use crate::ui;

#[derive(Clone)]
pub(super) struct ProbeState {
    pub(super) run_id: u64,
    pub(super) server_name: String,
    pub(super) running: bool,
    pub(super) outcome: Option<probe::ProbeOutcome>,
}

pub(super) fn start_probe(
    ui: &Ui,
    server_id: Option<String>,
    server_name: String,
    server: McpServer,
) {
    let mut run_id = 0;
    ui.edit(|w| {
        w.registry.probe_seq += 1;
        run_id = w.registry.probe_seq;
        w.registry.probe = Some(ProbeState {
            run_id,
            server_name: server_name.clone(),
            running: true,
            outcome: None,
        });
    });
    let connection = server.connection.clone();
    ui.spawn_blocking(
        move || probe::check_server(&server, probe::DEFAULT_TIMEOUT),
        move |w| {
            w.registry
                .probe
                .as_ref()
                .is_some_and(|s| s.run_id == run_id && s.running)
        },
        move |w, outcome| {
            if let Some(id) = &server_id {
                w.health.record_outcome(id, connection, outcome.clone());
            }
            if let Some(state) = &mut w.registry.probe
                && state.run_id == run_id
            {
                state.running = false;
                state.outcome = Some(outcome);
            }
        },
    );
}

pub(super) fn record_probe_error(ui: &Ui, server_name: String, err: String) {
    ui.edit(|w| {
        w.registry.probe_seq += 1;
        w.registry.probe = Some(ProbeState {
            run_id: w.registry.probe_seq,
            server_name,
            running: false,
            outcome: Some(probe::ProbeOutcome::failed(err, std::time::Duration::ZERO)),
        });
    });
}

pub(super) fn probe_banner(
    state: &ProbeState,
    current_name: Option<&str>,
    apply_name_ui: Option<Ui>,
) -> impl IntoElement + use<> {
    let entry_name = current_name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| state.server_name.trim());

    if !state.running
        && let Some(outcome) = &state.outcome
        && outcome.ok
    {
        let reported = outcome
            .server_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        let matches_entry = reported.is_some_and(|r| !entry_name.is_empty() && r == entry_name);
        let version = outcome
            .server_version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let tools_part = outcome
            .tool_count
            .map(|n| format!(" · {}", ui::plural(n, "tool", "tools")))
            .unwrap_or_default();

        if matches_entry {
            let version_part = version.map(|v| format!(" · {v}")).unwrap_or_default();
            let label = format!(
                "{entry_name} · Connected{version_part}{tools_part} ({} ms)",
                outcome.elapsed.as_millis()
            );
            return ui::alert_banner(ui::success_surface, ui::success_foreground, label)
                .into_element();
        }

        if let Some(reported) = reported
            && let Some(ui) = apply_name_ui
        {
            let prefix = if entry_name.is_empty() {
                "Connected · ".to_owned()
            } else {
                format!("{entry_name} · Connected · ")
            };
            let version_part = version.map(|v| format!(" {v}")).unwrap_or_default();
            let suffix = format!(
                "{version_part}{tools_part} ({} ms)",
                outcome.elapsed.as_millis()
            );
            let reported_owned = reported.to_owned();
            let reported_for_click = reported_owned.clone();
            return view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(ui::success_surface)
                .role(AccessibilityRole::Alert)
                .child(
                    text(prefix)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ui::success_foreground),
                )
                .child(
                    nsh_base::button()
                        .app_class(ui::PRESSABLE)
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded_sm()
                        .border_b_1()
                        .border_color(ui::success_foreground)
                        .tooltip(ui::styled_tooltip("Use as server name"))
                        .accessibility_label(format!("Use {reported_owned} as server name"))
                        .on_press(move || {
                            let name = reported_for_click.clone();
                            ui.edit(move |w| {
                                if let Some(draft) = &mut w.registry.draft {
                                    draft.name = name.clone();
                                }
                                if let Some(probe_state) = &mut w.registry.probe {
                                    probe_state.server_name = name;
                                }
                            });
                        })
                        .child(
                            text(reported_owned)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ui::success_foreground),
                        ),
                )
                .child(
                    text(suffix)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ui::success_foreground),
                )
                .into_element();
        }
    }

    let (bg, fg, label): (ui::ThemeColor, ui::ThemeColor, String) = if state.running {
        (
            ui::info_surface,
            ui::info_foreground,
            format!("Checking {}…", state.server_name),
        )
    } else if let Some(outcome) = &state.outcome {
        let prefix = if entry_name.is_empty() {
            String::new()
        } else {
            format!("{entry_name} · ")
        };
        if outcome.ok {
            (
                ui::success_surface,
                ui::success_foreground,
                format!("{prefix}{}", outcome.message),
            )
        } else {
            (
                ui::error_surface,
                ui::destructive,
                format!("{prefix}{}", outcome.message),
            )
        }
    } else {
        (ui::info_surface, ui::info_foreground, String::new())
    };
    ui::alert_banner(bg, fg, label).into_element()
}
