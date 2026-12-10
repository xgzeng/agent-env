//! Live read-only MCP server capability inspector.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_env::mcp::probe::{
    self, InspectedCapabilities, InspectedPrompt, InspectedResource, InspectedResourceTemplate,
    InspectedTool, InspectionReport,
};
use agent_env::mcp::registry::{Connection, Server};
use nsh_base::{button, collapsible, input, tab, tabs, theme};
use nsh_core::geometry::Axis;
use nsh_core::prelude::*;

use super::{Ui, folder_name, ui};

/// Where the user opened the MCP inspector from, used for breadcrumb and Back navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Library,
    Server(String),
    Project { root: PathBuf, server_id: String },
}

/// Active capability tab inside the MCP inspector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Overview,
    Tools,
    Resources,
    Prompts,
}

/// Live inspection session state owned by the desktop workspace.
pub(super) struct Session {
    pub run_id: u64,
    pub origin: Origin,
    pub server_id: String,
    pub server_name: String,
    pub server: Server,
    pub running: bool,
    pub report: Option<InspectionReport>,
}

/// Opens the MCP inspector for a server and starts an asynchronous capability inspection.
pub(super) fn open(
    ui: &Ui,
    origin: Origin,
    server_id: String,
    server_name: String,
    server: Server,
) {
    ui.inspector_tab.set(Tab::Overview);
    ui.inspector_query.set(String::new());
    ui.inspector_expanded.set(BTreeSet::new());
    start_inspection(ui, origin, server_id, server_name, server);
}

/// Re-runs the live inspection for the currently active inspector session.
pub(super) fn reinspect(ui: &Ui) {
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
    server_id: String,
    server_name: String,
    server: Server,
) {
    let mut run_id = 0;
    ui.edit(|w| {
        w.inspect_seq += 1;
        run_id = w.inspect_seq;
        w.mcp_inspector = Some(Session {
            run_id,
            origin,
            server_id,
            server_name,
            server: server.clone(),
            running: true,
            report: None,
        });
    });

    let slot: Arc<Mutex<Option<InspectionReport>>> = Arc::new(Mutex::new(None));
    let worker_slot = Arc::clone(&slot);
    std::thread::spawn(move || {
        let report = probe::inspect_server(&server, probe::INSPECT_TIMEOUT);
        if let Ok(mut guard) = worker_slot.lock() {
            *guard = Some(report);
        }
    });
    poll_inspection(ui.clone(), run_id, slot);
}

fn poll_inspection(ui: Ui, run_id: u64, slot: Arc<Mutex<Option<InspectionReport>>>) {
    let poll_ui = ui.clone();
    ui.set_timeout(std::time::Duration::from_millis(50), move || {
        let done = slot.lock().ok().and_then(|mut guard| guard.take());
        if let Some(report) = done {
            poll_ui.edit(|w| {
                if let Some(session) = &mut w.mcp_inspector
                    && session.run_id == run_id
                {
                    session.running = false;
                    session.report = Some(report);
                }
            });
        } else {
            let still_active = poll_ui
                .workspace
                .borrow()
                .mcp_inspector
                .as_ref()
                .is_some_and(|s| s.run_id == run_id && s.running);
            if still_active {
                poll_inspection(poll_ui, run_id, slot);
            }
        }
    });
}

fn connection_summary(server: &Server) -> String {
    match &server.connection {
        Connection::Stdio { command, args, .. } => {
            let line = shell_words::join(
                std::iter::once(command.as_str()).chain(args.iter().map(String::as_str)),
            );
            format!("$ {line}")
        }
        Connection::Http { url, .. } => url.clone(),
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

struct SchemaParam {
    name: String,
    ty: String,
    required: bool,
    description: Option<String>,
}

fn extract_schema_params(schema: &serde_json::Value) -> Vec<SchemaParam> {
    let Some(properties) = schema.get("properties").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let required_set: BTreeSet<&str> = schema
        .get("required")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .collect();

    let mut params: Vec<SchemaParam> = properties
        .iter()
        .map(|(name, spec)| {
            let ty = spec
                .get("type")
                .map(|t| match t {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Array(arr) => arr
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(" | "),
                    _ => "any".to_owned(),
                })
                .unwrap_or_else(|| {
                    if spec.get("enum").is_some() {
                        "enum".to_owned()
                    } else if spec.get("anyOf").is_some() || spec.get("oneOf").is_some() {
                        "union".to_owned()
                    } else {
                        "any".to_owned()
                    }
                });
            let description = spec
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            SchemaParam {
                name: name.clone(),
                ty,
                required: required_set.contains(name.as_str()),
                description,
            }
        })
        .collect();
    // Show required parameters first, then alphabetical.
    params.sort_by(|a, b| {
        b.required
            .cmp(&a.required)
            .then_with(|| a.name.cmp(&b.name))
    });
    params
}

fn status_banner(session: &Session) -> impl IntoElement + use<> {
    if session.running {
        return view()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(ui::PENDING_SURFACE)
            .role(AccessibilityRole::Alert)
            .child(
                text(format!(
                    "Connecting and inspecting {}…",
                    session.server_name
                ))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ui::PENDING_FOREGROUND),
            );
    }

    let Some(report) = &session.report else {
        return view();
    };

    if !report.ok {
        return view()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(ui::ERROR_SURFACE)
            .role(AccessibilityRole::Alert)
            .child(
                text(report.message.clone())
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ui::ERROR_FOREGROUND),
            );
    }

    let mut parts = vec![report.message.clone()];
    if let Some(proto) = &report.protocol_version {
        parts.push(format!("MCP {proto}"));
    }
    let tool_count = report.tools.len();
    let res_count = report.resources.len() + report.resource_templates.len();
    let prompt_count = report.prompts.len();
    parts.push(format!(
        "{tool_count} {}",
        if tool_count == 1 { "tool" } else { "tools" }
    ));
    parts.push(format!(
        "{res_count} {}",
        if res_count == 1 {
            "resource"
        } else {
            "resources"
        }
    ));
    parts.push(format!(
        "{prompt_count} {}",
        if prompt_count == 1 {
            "prompt"
        } else {
            "prompts"
        }
    ));

    view()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(ui::SUCCESS_SURFACE)
        .role(AccessibilityRole::Alert)
        .child(
            text(parts.join(" · "))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ui::SUCCESS_FOREGROUND),
        )
}

fn section_card(title: &str) -> View {
    view()
        .p_4()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            text(title.to_uppercase())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
}

fn kv_row(key: &str, value: String) -> impl IntoElement + use<> {
    view()
        .flex_row()
        .items_start()
        .gap_3()
        .child(
            text(key.to_owned())
                .w(px(132.0))
                .flex_shrink_0()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().muted_foreground),
        )
        .child(text(value).flex_1().min_w_0().text_size(px(12.5)))
}

fn capability_badge(
    label: &str,
    supported: bool,
    detail: Option<&str>,
) -> impl IntoElement + use<> {
    let text_label = match (supported, detail) {
        (true, Some(extra)) => format!("{label} ({extra})"),
        _ => label.to_owned(),
    };
    let (bg, fg) = if supported {
        (ui::SKILL_BADGE_SURFACE, ui::SKILL_ENABLED)
    } else {
        (ui::MUTED_TILE_SURFACE, ui::MUTED_TILE_FOREGROUND)
    };
    ui::pill_badge(text_label, bg, fg)
}

fn overview_tab(server: &Server, report: &InspectionReport) -> impl IntoElement + use<> {
    let mut stack = view().gap_3();

    // Server Info card
    let mut info_card = section_card("Server info");
    if let Some(info) = &report.server_info {
        info_card = info_card
            .child(kv_row("Name", info.name.clone()))
            .child(kv_row("Version", info.version.clone()));
        if let Some(title) = &info.title {
            info_card = info_card.child(kv_row("Title", title.clone()));
        }
        if let Some(desc) = &info.description {
            info_card = info_card.child(kv_row("Description", desc.clone()));
        }
        if let Some(url) = &info.website_url {
            info_card = info_card.child(kv_row("Website", url.clone()));
        }
    } else {
        info_card = info_card.child(
            text("Server did not report implementation metadata.")
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    if let Some(proto) = &report.protocol_version {
        info_card = info_card.child(kv_row("Protocol version", proto.clone()));
    }
    info_card = info_card.child(kv_row(
        "Inspection time",
        format!("{} ms", report.elapsed.as_millis()),
    ));
    stack = stack.child(info_card);

    // Capabilities card
    let caps: &InspectedCapabilities = &report.capabilities;
    let res_detail = match (caps.resources_subscribe, caps.resources_list_changed) {
        (true, true) => Some("subscribe, listChanged"),
        (true, false) => Some("subscribe"),
        (false, true) => Some("listChanged"),
        (false, false) => None,
    };
    let mut badges = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(capability_badge(
            "Tools",
            caps.tools,
            caps.tools_list_changed.then_some("listChanged"),
        ))
        .child(capability_badge("Resources", caps.resources, res_detail))
        .child(capability_badge(
            "Prompts",
            caps.prompts,
            caps.prompts_list_changed.then_some("listChanged"),
        ))
        .child(capability_badge("Logging", caps.logging, None))
        .child(capability_badge("Completions", caps.completions, None));
    for exp in &caps.experimental {
        badges = badges.child(ui::pill_badge(
            format!("experimental:{exp}"),
            ui::PRESET_BADGE_SURFACE,
            ui::PRESET_BADGE_FOREGROUND,
        ));
    }
    stack = stack.child(section_card("Advertised capabilities").child(badges));

    // Instructions card (when provided by the server)
    if let Some(instructions) = &report.instructions {
        stack = stack.child(
            section_card("Server instructions").child(ui::markdown_view(instructions.clone())),
        );
    }

    // Connection configuration summary
    let mut conn_card = section_card("Connection");
    match &server.connection {
        Connection::Stdio { command, args, env } => {
            conn_card = conn_card
                .child(kv_row("Transport", "stdio".to_owned()))
                .child(kv_row(
                    "Command",
                    shell_words::join(
                        std::iter::once(command.as_str()).chain(args.iter().map(String::as_str)),
                    ),
                ));
            if !env.is_empty() {
                let mapping = env
                    .iter()
                    .map(|(k, v)| format!("{k} <- ${v}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                conn_card = conn_card.child(kv_row("Environment", mapping));
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            conn_card = conn_card
                .child(kv_row("Transport", "Streamable HTTP".to_owned()))
                .child(kv_row("Endpoint", url.clone()));
            if let Some(var) = bearer_token_env_var {
                conn_card = conn_card.child(kv_row("Bearer token", format!("${var}")));
            }
            if !header_env.is_empty() {
                let mapping = header_env
                    .iter()
                    .map(|(k, v)| format!("{k} <- ${v}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                conn_card = conn_card.child(kv_row("Headers", mapping));
            }
        }
    }
    stack.child(conn_card)
}

fn filter_box(placeholder: &'static str, query: Signal<String>) -> impl IntoElement + use<> {
    view()
        .max_w(px(320.0))
        .h(px(34.0))
        .px(px(10.0))
        .flex_row()
        .items_center()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(ui::search_icon())
        .child(
            input()
                .flex_1()
                .min_w_0()
                .label(placeholder)
                .placeholder(placeholder)
                .bg(AdaptiveColor::TRANSPARENT)
                .text_size(px(13.0))
                .value(move || query.get())
                .on_change(move |q: &str| query.set(q.to_owned())),
        )
}

fn tool_card(
    tool: &InspectedTool,
    expanded_set: Signal<BTreeSet<String>>,
) -> impl IntoElement + use<> {
    let key = format!("tool:{}", tool.name);
    let key_open = key.clone();
    let key_toggle = key.clone();
    let key_chevron = key.clone();
    let name = tool.name.clone();
    let title = tool.title.clone();
    let description = tool.description.clone();
    let params = extract_schema_params(&tool.input_schema);
    let schema_json = serde_json::to_string_pretty(&tool.input_schema)
        .unwrap_or_else(|_| tool.input_schema.to_string());
    let output_schema_json = tool
        .output_schema
        .as_ref()
        .map(|s| serde_json::to_string_pretty(s).unwrap_or_else(|_| s.to_string()));

    let mut badges = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    if let Some(ann) = &tool.annotations {
        if ann.read_only_hint == Some(true) {
            badges = badges.child(ui::pill_badge(
                "Read-only",
                ui::SKILL_BADGE_SURFACE,
                ui::SKILL_ENABLED,
            ));
        }
        if ann.destructive_hint == Some(true) {
            badges = badges.child(ui::pill_badge(
                "Destructive",
                ui::ERROR_SURFACE,
                ui::ERROR_FOREGROUND,
            ));
        }
        if ann.idempotent_hint == Some(true) {
            badges = badges.child(ui::pill_badge(
                "Idempotent",
                ui::STDIO_SURFACE,
                ui::STDIO_FOREGROUND,
            ));
        }
        if ann.open_world_hint == Some(true) {
            badges = badges.child(ui::pill_badge(
                "Open world",
                ui::PRESET_BADGE_SURFACE,
                ui::PRESET_BADGE_FOREGROUND,
            ));
        }
    }
    let param_count_label = match params.len() {
        0 => "No params".to_owned(),
        1 => "1 param".to_owned(),
        n => format!("{n} params"),
    };
    badges = badges.child(ui::pill_badge(
        param_count_label,
        ui::MUTED_TILE_SURFACE,
        ui::MUTED_TILE_FOREGROUND,
    ));

    let mut header_left = view().flex_1().min_w_0().gap(px(2.0)).child(
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                text(name.clone())
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(title.map(|t| {
                text(t)
                    .text_size(px(12.0))
                    .text_color(|| theme().muted_foreground)
            })),
    );
    if let Some(desc) = description {
        header_left = header_left.child(
            text(desc)
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }

    let trigger = button()
        .app_class(ui::PRESSABLE)
        .accessibility_label(format!("Toggle schema for tool {name}"))
        .flex_row()
        .items_start()
        .gap_2()
        .p(px(12.0))
        .rounded_md()
        .on_press(move || {
            expanded_set.update(|set| {
                if !set.remove(&key_toggle) {
                    set.insert(key_toggle.clone());
                }
            });
        })
        .child(
            view()
                .pt(px(2.0))
                .text_color(|| theme().muted_foreground)
                .child(dynamic(move || {
                    let is_open = expanded_set.with(|set| set.contains(&key_chevron));
                    ui::library_disclosure(is_open)
                })),
        )
        .child(header_left)
        .child(badges);

    let mut detail = view()
        .px(px(14.0))
        .pb(px(14.0))
        .pt(px(10.0))
        .gap_3()
        .border_t_1()
        .border_color(ui::CARD_DIVIDER);

    if !params.is_empty() {
        let mut param_list = view().gap(px(6.0)).child(
            text("PARAMETERS")
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        );
        for param in params {
            let mut row = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    text(param.name)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    param.ty,
                    ui::MUTED_TILE_SURFACE,
                    ui::MUTED_TILE_FOREGROUND,
                ));
            if param.required {
                row = row.child(ui::pill_badge(
                    "required",
                    ui::WARNING_BADGE_SURFACE,
                    ui::WARNING_FOREGROUND,
                ));
            }
            if let Some(desc) = param.description {
                row = row.child(
                    text(desc)
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                );
            }
            param_list = param_list.child(row);
        }
        detail = detail.child(param_list);
    }

    detail = detail.child(
        view()
            .gap_1()
            .child(
                text("INPUT SCHEMA")
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                view().p_3().rounded_md().bg(ui::TERMINAL_SURFACE).child(
                    text(schema_json)
                        .text_size(px(11.5))
                        .text_color(ui::TERMINAL_FOREGROUND),
                ),
            ),
    );

    if let Some(out_json) = output_schema_json {
        detail = detail.child(
            view()
                .gap_1()
                .child(
                    text("OUTPUT SCHEMA")
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view().p_3().rounded_md().bg(ui::TERMINAL_SURFACE).child(
                        text(out_json)
                            .text_size(px(11.5))
                            .text_color(ui::TERMINAL_FOREGROUND),
                    ),
                ),
        );
    }

    view()
        .key(key)
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            collapsible()
                .open(move || expanded_set.with(|set| set.contains(&key_open)))
                .reveal(true)
                .content(detail)
                .child(trigger),
        )
}

fn tools_tab(
    report: &InspectionReport,
    query: Signal<String>,
    expanded_set: Signal<BTreeSet<String>>,
) -> impl IntoElement + use<> {
    let mut container = view().gap_3();
    if let Some(err) = &report.tools_error {
        container = container.child(
            view()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(ui::ERROR_SURFACE)
                .role(AccessibilityRole::Alert)
                .child(
                    text(err.clone())
                        .text_size(px(12.5))
                        .text_color(ui::ERROR_FOREGROUND),
                ),
        );
    }
    if !report.capabilities.tools {
        return container.child(
            text("This server does not advertise the tools capability.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }
    if report.tools.is_empty() {
        return container.child(
            text("No tools reported by this server.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }

    let tools = report.tools.clone();
    container
        .child(filter_box("Filter tools…", query))
        .child(dynamic(move || {
            let q = query.get().trim().to_lowercase();
            let matching: Vec<&InspectedTool> = tools
                .iter()
                .filter(|t| {
                    q.is_empty()
                        || t.name.to_lowercase().contains(&q)
                        || t.title
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(&q))
                        || t.description
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(&q))
                })
                .collect();
            let mut list = view().gap_2();
            if matching.is_empty() {
                return list.child(
                    text("No matching tools.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                );
            }
            for tool in matching {
                list = list.child(tool_card(tool, expanded_set));
            }
            list
        }))
}

fn resource_card(resource: &InspectedResource) -> impl IntoElement + use<> {
    let mut badges = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    if let Some(mime) = &resource.mime_type {
        badges = badges.child(ui::pill_badge(
            mime.clone(),
            ui::HTTP_SURFACE,
            ui::HTTP_FOREGROUND,
        ));
    }
    if let Some(size) = resource.size {
        badges = badges.child(ui::pill_badge(
            format_bytes(size),
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));
    }

    let mut card = view()
        .key(format!("res:{}", resource.uri))
        .p(px(14.0))
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            view()
                .flex_row()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(resource.name.clone())
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(resource.title.as_ref().map(|t| {
                            text(t.clone())
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground)
                        })),
                )
                .child(badges),
        )
        .child(
            view()
                .px(px(10.0))
                .py(px(6.0))
                .rounded_md()
                .bg(ui::WORKSPACE_SURFACE)
                .child(
                    text(resource.uri.clone())
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    if let Some(desc) = &resource.description {
        card = card.child(
            text(desc.clone())
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    card
}

fn resource_template_card(template: &InspectedResourceTemplate) -> impl IntoElement + use<> {
    let mut badges = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    badges = badges.child(ui::pill_badge(
        "Template",
        ui::PRESET_BADGE_SURFACE,
        ui::PRESET_BADGE_FOREGROUND,
    ));
    if let Some(mime) = &template.mime_type {
        badges = badges.child(ui::pill_badge(
            mime.clone(),
            ui::HTTP_SURFACE,
            ui::HTTP_FOREGROUND,
        ));
    }

    let mut card = view()
        .key(format!("tpl:{}", template.uri_template))
        .p(px(14.0))
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            view()
                .flex_row()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(template.name.clone())
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(template.title.as_ref().map(|t| {
                            text(t.clone())
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground)
                        })),
                )
                .child(badges),
        )
        .child(
            view()
                .px(px(10.0))
                .py(px(6.0))
                .rounded_md()
                .bg(ui::WORKSPACE_SURFACE)
                .child(
                    text(template.uri_template.clone())
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    if let Some(desc) = &template.description {
        card = card.child(
            text(desc.clone())
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    card
}

fn resources_tab(report: &InspectionReport, query: Signal<String>) -> impl IntoElement + use<> {
    let mut container = view().gap_3();
    for err in [&report.resources_error, &report.resource_templates_error]
        .into_iter()
        .flatten()
    {
        container = container.child(
            view()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(ui::ERROR_SURFACE)
                .role(AccessibilityRole::Alert)
                .child(
                    text(err.clone())
                        .text_size(px(12.5))
                        .text_color(ui::ERROR_FOREGROUND),
                ),
        );
    }
    if !report.capabilities.resources {
        return container.child(
            text("This server does not advertise the resources capability.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }
    if report.resources.is_empty() && report.resource_templates.is_empty() {
        return container.child(
            text("No resources or resource templates reported by this server.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }

    let resources = report.resources.clone();
    let templates = report.resource_templates.clone();
    container
        .child(filter_box("Filter resources…", query))
        .child(dynamic(move || {
            let q = query.get().trim().to_lowercase();
            let matching_res: Vec<&InspectedResource> = resources
                .iter()
                .filter(|r| {
                    q.is_empty()
                        || r.name.to_lowercase().contains(&q)
                        || r.uri.to_lowercase().contains(&q)
                        || r.description
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(&q))
                })
                .collect();
            let matching_tpl: Vec<&InspectedResourceTemplate> = templates
                .iter()
                .filter(|t| {
                    q.is_empty()
                        || t.name.to_lowercase().contains(&q)
                        || t.uri_template.to_lowercase().contains(&q)
                        || t.description
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(&q))
                })
                .collect();
            let mut list = view().gap_3();
            if matching_res.is_empty() && matching_tpl.is_empty() {
                return list.child(
                    text("No matching resources.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                );
            }
            if !matching_res.is_empty() {
                let mut section = view().gap_2().child(
                    text(format!("RESOURCES ({})", matching_res.len()))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                );
                for res in matching_res {
                    section = section.child(resource_card(res));
                }
                list = list.child(section);
            }
            if !matching_tpl.is_empty() {
                let mut section = view().gap_2().child(
                    text(format!("RESOURCE TEMPLATES ({})", matching_tpl.len()))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                );
                for tpl in matching_tpl {
                    section = section.child(resource_template_card(tpl));
                }
                list = list.child(section);
            }
            list
        }))
}

fn prompt_card(prompt: &InspectedPrompt) -> impl IntoElement + use<> {
    let arg_badge = match prompt.arguments.len() {
        0 => "No args".to_owned(),
        1 => "1 arg".to_owned(),
        n => format!("{n} args"),
    };
    let mut card = view()
        .key(format!("prompt:{}", prompt.name))
        .p(px(14.0))
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            view()
                .flex_row()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(prompt.name.clone())
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(prompt.title.as_ref().map(|t| {
                            text(t.clone())
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground)
                        })),
                )
                .child(ui::pill_badge(
                    arg_badge,
                    ui::MUTED_TILE_SURFACE,
                    ui::MUTED_TILE_FOREGROUND,
                )),
        );
    if let Some(desc) = &prompt.description {
        card = card.child(
            text(desc.clone())
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    if !prompt.arguments.is_empty() {
        let mut args_section = view()
            .pt_2()
            .gap(px(6.0))
            .border_t_1()
            .border_color(ui::CARD_DIVIDER)
            .child(
                text("ARGUMENTS")
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().muted_foreground),
            );
        for arg in &prompt.arguments {
            let mut row = view().flex_row().flex_wrap().items_center().gap_2().child(
                text(arg.name.clone())
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD),
            );
            if arg.required {
                row = row.child(ui::pill_badge(
                    "required",
                    ui::WARNING_BADGE_SURFACE,
                    ui::WARNING_FOREGROUND,
                ));
            } else {
                row = row.child(ui::pill_badge(
                    "optional",
                    ui::MUTED_TILE_SURFACE,
                    ui::MUTED_TILE_FOREGROUND,
                ));
            }
            if let Some(desc) = &arg.description {
                row = row.child(
                    text(desc.clone())
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                );
            }
            args_section = args_section.child(row);
        }
        card = card.child(args_section);
    }
    card
}

fn prompts_tab(report: &InspectionReport, query: Signal<String>) -> impl IntoElement + use<> {
    let mut container = view().gap_3();
    if let Some(err) = &report.prompts_error {
        container = container.child(
            view()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(ui::ERROR_SURFACE)
                .role(AccessibilityRole::Alert)
                .child(
                    text(err.clone())
                        .text_size(px(12.5))
                        .text_color(ui::ERROR_FOREGROUND),
                ),
        );
    }
    if !report.capabilities.prompts {
        return container.child(
            text("This server does not advertise the prompts capability.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }
    if report.prompts.is_empty() {
        return container.child(
            text("No prompts reported by this server.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }

    let prompts = report.prompts.clone();
    container
        .child(filter_box("Filter prompts…", query))
        .child(dynamic(move || {
            let q = query.get().trim().to_lowercase();
            let matching: Vec<&InspectedPrompt> = prompts
                .iter()
                .filter(|p| {
                    q.is_empty()
                        || p.name.to_lowercase().contains(&q)
                        || p.title
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(&q))
                        || p.description
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(&q))
                })
                .collect();
            let mut list = view().gap_2();
            if matching.is_empty() {
                return list.child(
                    text("No matching prompts.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                );
            }
            for prompt in matching {
                list = list.child(prompt_card(prompt));
            }
            list
        }))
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

pub(super) fn page(ui: &Ui, session: &Session) -> impl IntoElement + use<> {
    let back_ui = ui.clone();
    let (section, parent, parent_a11y, current) = match &session.origin {
        Origin::Library => (
            "Library",
            "MCP".to_owned(),
            "Back to MCP Library",
            format!("{} · Inspect", session.server_name),
        ),
        Origin::Server(_) => (
            "Library",
            session.server_name.clone(),
            "Back to server configuration",
            "Inspect".to_owned(),
        ),
        Origin::Project { root, .. } => (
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
                    text(connection_summary(&session.server))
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
            Tab::Overview => overview_tab(&server_clone, &report_clone).into_element(),
            Tab::Tools => tools_tab(&report_clone, query, expanded_set).into_element(),
            Tab::Resources => resources_tab(&report_clone, query).into_element(),
            Tab::Prompts => prompts_tab(&report_clone, query).into_element(),
        });

        body = body.child(tab_bar).child(panel);
    }

    scroll().flex_1().child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_schema_params_sorts_required_first_and_formats_types() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "zeta": { "type": "integer", "description": "Optional limit" },
                "alpha": { "type": ["string", "null"], "description": "Required query" },
                "mode": { "enum": ["fast", "deep"] },
                "beta": { "type": "boolean" }
            },
            "required": ["beta", "alpha"]
        });

        let params = extract_schema_params(&schema);
        assert_eq!(params.len(), 4);
        assert_eq!(params[0].name, "alpha");
        assert!(params[0].required);
        assert_eq!(params[0].ty, "string | null");
        assert_eq!(params[0].description.as_deref(), Some("Required query"));

        assert_eq!(params[1].name, "beta");
        assert!(params[1].required);
        assert_eq!(params[1].ty, "boolean");

        assert_eq!(params[2].name, "mode");
        assert!(!params[2].required);
        assert_eq!(params[2].ty, "enum");

        assert_eq!(params[3].name, "zeta");
        assert!(!params[3].required);
        assert_eq!(params[3].ty, "integer");
    }

    #[test]
    fn extract_schema_params_handles_empty_schema() {
        let schema = serde_json::json!({ "type": "object" });
        assert!(extract_schema_params(&schema).is_empty());
    }

    #[test]
    fn format_bytes_scales_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2.0 MiB");
    }
}
