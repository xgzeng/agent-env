//! Overview tab for the live MCP server inspector.

use agent_env::mcp::probe::{InspectedCapabilities, InspectionReport};
use agent_env::mcp::{Connection, McpServer};
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::ui;

const KV_LABEL_WIDTH: f32 = 132.0;

fn capability_badge(
    label: &str,
    supported: bool,
    detail: Option<&str>,
) -> impl IntoElement + use<> {
    let text_label = match (supported, detail) {
        (true, Some(extra)) => format!("{label} ({extra})"),
        _ => label.to_owned(),
    };
    let (bg, fg): (ui::ThemeColor, ui::ThemeColor) = if supported {
        (ui::success_surface, ui::success_foreground)
    } else {
        (ui::muted_surface, ui::muted_foreground)
    };
    ui::pill_badge(text_label, bg, fg)
}

pub(super) fn overview_tab(
    server: &McpServer,
    report: &InspectionReport,
) -> impl IntoElement + use<> {
    let mut stack = view().gap_3();

    let mut info_card = ui::section_card("Server info");
    if let Some(info) = &report.server_info {
        info_card = info_card
            .child(ui::kv_row("Name", KV_LABEL_WIDTH, info.name.clone()))
            .child(ui::kv_row("Version", KV_LABEL_WIDTH, info.version.clone()));
        if let Some(title) = &info.title {
            info_card = info_card.child(ui::kv_row("Title", KV_LABEL_WIDTH, title.clone()));
        }
        if let Some(desc) = &info.description {
            info_card = info_card.child(ui::kv_row("Description", KV_LABEL_WIDTH, desc.clone()));
        }
        if let Some(url) = &info.website_url {
            info_card = info_card.child(ui::kv_row("Website", KV_LABEL_WIDTH, url.clone()));
        }
    } else {
        info_card = info_card.child(
            text("Server did not report implementation metadata.")
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    if let Some(proto) = &report.protocol_version {
        info_card = info_card.child(ui::kv_row(
            "Protocol version",
            KV_LABEL_WIDTH,
            proto.clone(),
        ));
    }
    info_card = info_card.child(ui::kv_row(
        "Inspection time",
        KV_LABEL_WIDTH,
        format!("{} ms", report.elapsed.as_millis()),
    ));
    stack = stack.child(info_card);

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
            ui::preset_badge_surface,
            ui::preset_badge_foreground,
        ));
    }
    stack = stack.child(ui::section_card("Advertised capabilities").child(badges));

    if let Some(instructions) = &report.instructions {
        stack = stack.child(
            ui::section_card("Server instructions").child(ui::markdown_view(instructions.clone())),
        );
    }

    let mut conn_card = ui::section_card("Connection");
    match &server.connection {
        Connection::Stdio { command, args, env } => {
            conn_card = conn_card
                .child(ui::kv_row("Transport", KV_LABEL_WIDTH, "stdio".to_owned()))
                .child(ui::kv_row(
                    "Command",
                    KV_LABEL_WIDTH,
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
                conn_card = conn_card.child(ui::kv_row("Environment", KV_LABEL_WIDTH, mapping));
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            conn_card = conn_card
                .child(ui::kv_row(
                    "Transport",
                    KV_LABEL_WIDTH,
                    "Streamable HTTP".to_owned(),
                ))
                .child(ui::kv_row("Endpoint", KV_LABEL_WIDTH, url.clone()));
            if let Some(var) = bearer_token_env_var {
                conn_card = conn_card.child(ui::kv_row(
                    "Bearer token",
                    KV_LABEL_WIDTH,
                    format!("${var}"),
                ));
            }
            if !header_env.is_empty() {
                let mapping = header_env
                    .iter()
                    .map(|(k, v)| format!("{k} <- ${v}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                conn_card = conn_card.child(ui::kv_row("Headers", KV_LABEL_WIDTH, mapping));
            }
        }
    }
    stack.child(conn_card)
}
