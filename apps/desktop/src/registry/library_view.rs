//! MCP Library browse page and server summary cards.

use agent_env::mcp::health::{HealthEntry, HealthMonitor};
use agent_env::mcp::{Connection, McpServer, McpTransportType};
use agent_env::registry::Registry;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::editor::{Delete, Editor, Page};
use super::navigate;
use crate::{Ui, mcp_inspector, ui};

pub(crate) fn server_summary(server: &McpServer) -> String {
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

fn server_meta(server: &McpServer) -> Option<String> {
    match &server.connection {
        Connection::Stdio { env, .. } => {
            (!env.is_empty()).then(|| ui::plural(env.len(), "env var", "env vars"))
        }
        Connection::Http {
            bearer_token_env_var,
            header_env,
            ..
        } => {
            let mut parts = Vec::new();
            if !header_env.is_empty() {
                parts.push(ui::plural(header_env.len(), "header", "headers"));
            }
            if bearer_token_env_var.is_some() {
                parts.push("Bearer token".to_owned());
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        }
    }
}

fn preset_names_for<'a>(registry: &'a Registry, server_id: &str) -> Vec<&'a str> {
    let mut names: Vec<_> = registry
        .presets
        .values()
        .filter(|preset| preset.mcps.contains(server_id))
        .map(|preset| preset.name.trim())
        .collect();
    names.sort_unstable();
    names
}

fn server_card(
    ui: &Ui,
    id: &str,
    server: &McpServer,
    presets: Vec<&str>,
    health: Option<&HealthEntry>,
    stale: bool,
) -> impl IntoElement + use<> {
    let name = server.name.clone();
    let description = server
        .description
        .as_deref()
        .unwrap_or("No description")
        .to_owned();
    let transport = server.connection.transport();
    let summary = server_summary(server);
    let meta = server_meta(server);
    let edit_nav = navigate(ui, Page::Server(id.to_owned()));
    let card_nav = navigate(ui, Page::Server(id.to_owned()));
    let inspect_ui = ui.clone();
    let inspect_id = id.to_owned();
    let inspect_name = name.clone();
    let inspect_server = server.clone();
    let check_ui = ui.clone();
    let check_id = id.to_owned();
    let check_server = server.clone();
    let delete_ui = ui.clone();
    let delete_id = id.to_owned();

    let mut footer = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    if presets.is_empty() {
        footer = footer.child(
            text("Not in any preset")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    } else {
        footer = footer.child(
            text("In presets")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
        for preset_name in presets {
            footer = footer.child(
                view()
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::secondary_surface)
                    .child(
                        text(preset_name.to_owned())
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ui::primary),
                    ),
            );
        }
    }
    let usage_label = {
        let usage = ui.usage.get();
        (usage.checked_projects > 0 || usage.has_unknown())
            .then(|| usage.label(agent_env::ResourceKind::McpServer, id))
    };
    if let Some(label) = usage_label {
        footer = footer.child(
            text(label)
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    footer = footer.child(view().flex_1());
    if let Some(meta) = meta {
        footer = footer.child(
            text(meta)
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    if let Some(entry) = health {
        footer = footer.child(ui::availability_badge(
            entry,
            Some(&format!("mcp-card-availability/{id}")),
        ));
    }

    let top_row = view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .flex_1()
                .min_w_0()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .rounded_md()
                .on_press(card_nav)
                .child(ui::transport_tile(transport, 36.0, 18.0, true))
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(name.clone())
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(
                            text(description)
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground)
                                .truncate(),
                        ),
                )
                .child(ui::transport_badge(transport, true)),
        )
        .child(ui::server_actions(
            &name,
            stale,
            edit_nav,
            move || {
                mcp_inspector::open(
                    &inspect_ui,
                    mcp_inspector::Origin::Library,
                    Some(inspect_id.clone()),
                    inspect_name.clone(),
                    inspect_server.clone(),
                );
            },
            move || {
                check_ui.edit(|w| {
                    w.health.force_check([(check_id.as_str(), &check_server)]);
                });
            },
            move || {
                delete_ui.edit(|w| w.confirm_registry_delete(Delete::Server(delete_id.clone())));
            },
        ));

    view()
        .test_id(&format!("server-card/{id}"))
        .key(id.to_owned())
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .rounded_lg()
        .border_1()
        .border_color(ui::border)
        .bg(ui::card_surface)
        .child(top_row)
        .child(
            view()
                .px(px(10.0))
                .py(px(7.0))
                .rounded_md()
                .bg(ui::workspace_surface)
                .child(
                    text(summary)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                        .truncate(),
                ),
        )
        .child(footer)
}

pub(super) fn library_body(
    ui: &Ui,
    editor: &Editor,
    registry: &Registry,
    health: &HealthMonitor,
) -> impl IntoElement + use<> {
    let total = registry.mcp_servers.len();
    let preset_count = registry.presets.len();
    let any_checking = health.any_checking(registry.mcp_servers.keys().map(String::as_str));
    let check_all_ui = ui.clone();
    let add_http_ui = ui.clone();
    let add_stdio_ui = ui.clone();

    let mut header = view().flex_row().items_start().gap_3().child(
        view()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                text("MCP Library")
                    .text_size(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text(format!(
                    "{} · {} · shared by every project on this machine",
                    ui::plural(total, "server", "servers"),
                    ui::plural(preset_count, "preset", "presets"),
                ))
                .text_size(px(13.0))
                .text_color(|| theme().muted_foreground),
            ),
    );
    if total > 0 {
        header = header.child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .test_id("mcp-library-check-all")
                .disabled(any_checking)
                .h(px(34.0))
                .px(px(14.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .rounded_md()
                .border_1()
                .border_color(ui::border)
                .bg(ui::card_surface)
                .on_press(move || {
                    check_all_ui.edit(|w| {
                        let targets: Vec<(String, McpServer)> = w
                            .registry
                            .registry()
                            .into_iter()
                            .flat_map(|reg| reg.mcp_servers.iter())
                            .map(|(id, srv)| (id.clone(), srv.clone()))
                            .collect();
                        w.health
                            .force_check(targets.iter().map(|(id, srv)| (id.as_str(), srv)));
                    });
                })
                .child(ui::refresh_icon(14.0))
                .child(
                    text(if any_checking {
                        "Checking…"
                    } else {
                        "Check all"
                    })
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM),
                ),
        );
    }
    let header = header.child(
        nsh_base::menu()
            .align(nsh_core::overlay::Align::End)
            .margin(px(8.0))
            .offset(px(4.0))
            .popup_style(|style| {
                style
                    .p_1()
                    .rounded_md()
                    .border_1()
                    .border_color(ui::border)
                    .bg(ui::card_surface)
                    .shadow_md()
            })
            .trigger(
                nsh_base::button()
                    .test_id("mcp-add-server")
                    .app_class(ui::PRESSABLE)
                    .h(px(34.0))
                    .px(px(14.0))
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded_md()
                    .bg(ui::primary)
                    .text_color(ui::primary_foreground)
                    .child(ui::plus_icon(14.0))
                    .child(
                        text("Add server")
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(
                nsh_base::menu_item()
                    .app_class(ui::PRESSABLE)
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(6.0))
                    .rounded_sm()
                    .on_select(move || {
                        add_stdio_ui.edit(|w| w.registry.add_server(McpTransportType::Stdio))
                    })
                    .child(ui::transport_svg(McpTransportType::Stdio, 14.0))
                    .child(text("Add stdio server").text_size(px(13.0))),
            )
            .child(
                nsh_base::menu_item()
                    .app_class(ui::PRESSABLE)
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(6.0))
                    .rounded_sm()
                    .on_select(move || {
                        add_http_ui.edit(|w| w.registry.add_server(McpTransportType::Http))
                    })
                    .child(ui::transport_svg(McpTransportType::Http, 14.0))
                    .child(text("Add HTTP server").text_size(px(13.0))),
            ),
    );

    let stdio_count = registry
        .mcp_servers
        .values()
        .filter(|s| s.connection.transport() == McpTransportType::Stdio)
        .count();
    let http_count = total - stdio_count;
    let filter = ui.registry_filter;
    let search_box = ui::search_input(
        "Search servers",
        "Search servers",
        None,
        ui::card_surface,
        Some(280.0),
        move || filter.get().query,
        move |q| filter.update(|f| f.query = q.to_owned()),
    );

    let chips = dynamic(move || {
        let current = filter.get().transport;
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(ui::filter_chip(
                format!("All · {total}"),
                current.is_none(),
                move || filter.update(|f| f.transport = None),
            ))
            .child(ui::filter_chip(
                format!("Stdio · {stdio_count}"),
                current == Some(McpTransportType::Stdio),
                move || filter.update(|f| f.transport = Some(McpTransportType::Stdio)),
            ))
            .child(ui::filter_chip(
                format!("HTTP · {http_count}"),
                current == Some(McpTransportType::Http),
                move || filter.update(|f| f.transport = Some(McpTransportType::Http)),
            ))
    });

    let mut servers: Vec<(String, McpServer, Vec<String>, Option<HealthEntry>)> = registry
        .mcp_servers
        .iter()
        .map(|(id, server)| {
            let presets = preset_names_for(registry, id)
                .into_iter()
                .map(str::to_owned)
                .collect();
            let entry = health.get(id, &server.connection).cloned();
            (id.clone(), server.clone(), presets, entry)
        })
        .collect();
    servers.sort_by(|a, b| a.1.name.cmp(&b.1.name));

    let stale = editor.stale;
    let card_ui = ui.clone();

    view()
        .gap(px(14.0))
        .child(ui::breadcrumb(ui, "Library", "MCP"))
        .child(header)
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(search_box)
                .child(chips),
        )
        .child(dynamic(move || {
            let current = filter.get();
            let query = current.query.trim().to_lowercase();
            let matching: Vec<_> = servers
                .iter()
                .filter(|(_, server, _, _)| {
                    current
                        .transport
                        .is_none_or(|t| server.connection.transport() == t)
                        && (query.is_empty()
                            || server.name.to_lowercase().contains(&query)
                            || server
                                .description
                                .as_deref()
                                .is_some_and(|d| d.to_lowercase().contains(&query))
                            || server_summary(server).to_lowercase().contains(&query))
                })
                .collect();
            if servers.is_empty() {
                return text("No MCP servers yet")
                    .text_sm()
                    .text_color(|| theme().muted_foreground)
                    .into_element();
            }
            if matching.is_empty() {
                return text("No matching MCP servers.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground)
                    .into_element();
            }
            ui::two_col_grid(&matching, |(id, server, presets, entry)| {
                let preset_refs: Vec<&str> = presets.iter().map(String::as_str).collect();
                server_card(&card_ui, id, server, preset_refs, entry.as_ref(), stale)
            })
            .into_element()
        }))
}
