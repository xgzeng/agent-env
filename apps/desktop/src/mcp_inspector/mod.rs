//! Live read-only MCP server capability inspector.

mod capabilities;
mod overview;
mod schema;

use std::collections::BTreeSet;
use std::path::PathBuf;

use agent_env::mcp::probe::{self, InspectionReport};
use agent_env::registry::{Connection, McpServer};
use nsh_base::{button, tab, tabs, theme};
use nsh_core::geometry::Axis;
use nsh_core::prelude::*;

use crate::{Ui, folder_name, ui};

/// Where the user opened the MCP inspector from, used for breadcrumb and Back navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    Library,
    Server,
    Project { root: PathBuf },
}

/// Active capability tab inside the MCP inspector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Tools,
    Resources,
    Prompts,
}

/// Live inspection session state owned by the desktop workspace.
pub(crate) struct Session {
    pub run_id: u64,
    pub origin: Origin,
    pub server_id: Option<String>,
    pub server_name: String,
    pub server: McpServer,
    pub running: bool,
    pub report: Option<InspectionReport>,
}

/// Opens the MCP inspector for a server and starts an asynchronous capability inspection.
pub(crate) fn open(
    ui: &Ui,
    origin: Origin,
    server_id: Option<String>,
    server_name: String,
    server: McpServer,
) {
    ui.inspector_tab.set(Tab::Overview);
    ui.inspector_query.set(String::new());
    ui.inspector_expanded.set(BTreeSet::new());
    start_inspection(ui, origin, server_id, server_name, server);
}

/// Re-runs the live inspection for the currently active inspector session.
pub(crate) fn reinspect(ui: &Ui) {
    let target = {
        let workspace = ui.workspace.borrow();
        workspace.mcp_inspector.as_ref().map(|session| {
            (
                session.origin.clone(),
                session.server_id.clone(),
                session.server_name.clone(),
                session.server.clone(),
            )
        })
    };
    if let Some((origin, server_id, server_name, server)) = target {
        start_inspection(ui, origin, server_id, server_name, server);
    }
}

fn start_inspection(
    ui: &Ui,
    origin: Origin,
    server_id: Option<String>,
    server_name: String,
    server: McpServer,
) {
    let mut run_id = 0;
    ui.edit(|w| {
        w.inspect_seq += 1;
        run_id = w.inspect_seq;
        w.mcp_inspector = Some(Session {
            run_id,
            origin,
            server_id: server_id.clone(),
            server_name,
            server: server.clone(),
            running: true,
            report: None,
        });
    });

    let connection = server.connection.clone();
    ui.spawn_blocking(
        move || probe::inspect_server(&server, probe::INSPECT_TIMEOUT),
        move |w| {
            w.mcp_inspector
                .as_ref()
                .is_some_and(|s| s.run_id == run_id && s.running)
        },
        move |w, report| {
            if let Some(id) = &server_id {
                w.health
                    .record_outcome(id, connection, report.to_probe_outcome());
            }
            if let Some(session) = &mut w.mcp_inspector
                && session.run_id == run_id
            {
                session.running = false;
                session.report = Some(report);
            }
        },
    );
}

fn connection_subtitle(server: &McpServer) -> String {
    match &server.connection {
        Connection::Stdio { .. } => format!(
            "$ {}",
            server
                .connection
                .summary()
                .strip_prefix("stdio: ")
                .unwrap_or_default()
        ),
        Connection::Http { url, .. } => url.clone(),
    }
}

fn status_banner(session: &Session) -> impl IntoElement + use<> {
    if session.running {
        return ui::alert_banner(
            ui::PENDING_SURFACE,
            ui::PENDING_FOREGROUND,
            format!("Connecting and inspecting {}…", session.server_name),
        )
        .into_element();
    }

    let Some(report) = &session.report else {
        return view().into_element();
    };

    if !report.ok {
        return ui::alert_banner(
            ui::ERROR_SURFACE,
            ui::ERROR_FOREGROUND,
            report.message.clone(),
        )
        .into_element();
    }

    let mut parts = vec![report.message.clone()];
    if let Some(proto) = &report.protocol_version {
        parts.push(format!("MCP {proto}"));
    }
    let res_count = report.resources.len() + report.resource_templates.len();
    parts.push(ui::plural(report.tools.len(), "tool", "tools"));
    parts.push(ui::plural(res_count, "resource", "resources"));
    parts.push(ui::plural(report.prompts.len(), "prompt", "prompts"));

    ui::alert_banner(
        ui::SUCCESS_SURFACE,
        ui::SUCCESS_FOREGROUND,
        parts.join(" · "),
    )
    .into_element()
}

fn tab_button(
    label: String,
    this_tab: Tab,
    active_tab: Signal<Tab>,
    query: Signal<String>,
) -> impl IntoElement + use<> {
    tab()
        .selected(move || active_tab.get() == this_tab)
        .on_press(move || {
            if active_tab.get_untracked() != this_tab {
                query.set(String::new());
                active_tab.set(this_tab);
            }
        })
        .px_3()
        .py_2()
        .rounded_sm()
        .app_class(ui::PRESSABLE)
        .child(
            text(label)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .style_when(
                    move || active_tab.get() == this_tab,
                    |s| s.font_weight(FontWeight::SEMIBOLD),
                )
                .text_color(move || {
                    if active_tab.get() == this_tab {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

pub(crate) fn page(ui: &Ui, session: &Session) -> impl IntoElement + use<> {
    let back_ui = ui.clone();
    let (section, parent, parent_a11y, current) = match &session.origin {
        Origin::Library => (
            "Library",
            "MCP".to_owned(),
            "Back to MCP Library",
            format!("{} · Inspect", session.server_name),
        ),
        Origin::Server => (
            "Library",
            session.server_name.clone(),
            "Back to server configuration",
            "Inspect".to_owned(),
        ),
        Origin::Project { root } => (
            "Projects",
            folder_name(root),
            "Back to project server details",
            format!("{} · Inspect", session.server_name),
        ),
    };
    let breadcrumb = ui::breadcrumb_subpage(
        ui,
        section,
        parent,
        parent_a11y,
        move || back_ui.edit(|w| w.mcp_inspector = None),
        current,
    );

    let transport = session.server.connection.transport();
    let reinspect_ui = ui.clone();
    let running = session.running;
    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::transport_tile(transport, 40.0, 20.0, true))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(session.server_name.clone())
                        .truncate()
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(connection_subtitle(&session.server))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(ui::transport_badge(transport, true))
        .child(
            button()
                .app_class(ui::PRESSABLE)
                .disabled(running)
                .h(px(34.0))
                .px(px(14.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .text_color(ui::STDIO_FOREGROUND)
                .on_press(move || reinspect(&reinspect_ui))
                .child(ui::inspect_icon(14.0))
                .child(
                    text(if running {
                        "Inspecting…"
                    } else {
                        "Re-inspect"
                    })
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD),
                ),
        );

    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(breadcrumb)
        .child(header)
        .child(status_banner(session));

    if let Some(report) = &session.report
        && report.ok
    {
        let active_tab = ui.inspector_tab;
        let query = ui.inspector_query;
        let expanded_set = ui.inspector_expanded;
        let tool_count = report.tools.len();
        let res_count = report.resources.len() + report.resource_templates.len();
        let prompt_count = report.prompts.len();

        let tab_bar = tabs()
            .orientation(Some(Axis::Horizontal))
            .accessibility_label("MCP inspection sections")
            .indicator_class(Some(SharedString::from(
                "bottom-0 h-[2px] rounded-full bg-primary",
            )))
            .flex_row()
            .items_center()
            .gap_1()
            .border_b_1()
            .border_color(ui::WORKSPACE_BORDER)
            .child(tab_button(
                "Overview".to_owned(),
                Tab::Overview,
                active_tab,
                query,
            ))
            .child(tab_button(
                format!("Tools ({tool_count})"),
                Tab::Tools,
                active_tab,
                query,
            ))
            .child(tab_button(
                format!("Resources ({res_count})"),
                Tab::Resources,
                active_tab,
                query,
            ))
            .child(tab_button(
                format!("Prompts ({prompt_count})"),
                Tab::Prompts,
                active_tab,
                query,
            ));

        let server_clone = session.server.clone();
        let report_clone = report.clone();
        let panel = dynamic(move || match active_tab.get() {
            Tab::Overview => overview::overview_tab(&server_clone, &report_clone).into_element(),
            Tab::Tools => {
                capabilities::tools_tab(&report_clone, query, expanded_set).into_element()
            }
            Tab::Resources => capabilities::resources_tab(&report_clone, query).into_element(),
            Tab::Prompts => capabilities::prompts_tab(&report_clone, query).into_element(),
        });

        body = body.child(tab_bar).child(panel);
    }

    scroll().flex_1().child(body)
}
