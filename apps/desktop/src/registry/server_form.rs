//! MCP server definition editor form and environment/header mapping table.

use agent_env::registry::{McpServer, McpTransportType};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::editor::{Editor, Page, ServerForm, mapping_complete};
use super::navigate;
use super::probe::{probe_banner, record_probe_error, start_probe};
use crate::{Destination, Ui, action, mcp_inspector, ui};

fn update_field(
    ui: &Ui,
    f: impl Fn(&mut ServerForm, String) + Clone + 'static,
) -> impl Fn(&str) + Clone + 'static {
    let ui = ui.clone();
    move |value| {
        ui.edit_registry_text(|editor| {
            if let Some(form) = editor.draft.as_mut() {
                f(form, value.to_owned());
            }
        })
    }
}

fn with_parsed_server_draft(ui: &Ui, on_ok: impl FnOnce(&Ui, Option<String>, String, McpServer)) {
    let parsed = {
        let workspace = ui.workspace.borrow();
        let server_id = match &workspace.registry.page {
            Page::Server(id) => Some(id.clone()),
            Page::Library => None,
        };
        workspace.registry.draft.as_ref().map(|draft| {
            let name = if draft.name.trim().is_empty() {
                "Unnamed server".to_owned()
            } else {
                draft.name.trim().to_owned()
            };
            (server_id, name, draft.server())
        })
    };
    if let Some((server_id, name, result)) = parsed {
        match result {
            Ok(server) => on_ok(ui, server_id, name, server),
            Err(err) => record_probe_error(ui, name, err),
        }
    }
}

fn mapping_rows(ui: &Ui, items: &[(String, String)], http: bool) -> impl IntoElement + use<> {
    use nsh_base::{table, table_body, table_cell, table_head, table_header, table_row};

    let title = if http { "Headers" } else { "Environment" };
    let hint = if http {
        "Send a header whose value comes from a shell variable"
    } else {
        "Map a child process variable to one in your shell"
    };
    let destination_label = if http { "Header" } else { "Child variable" };
    let dest_placeholder = if http { "X-Header-Name" } else { "NAME" };
    let header = table_header().child(
        table_row()
            .gap_2()
            .pb_1()
            .child(
                table_head().flex_1().min_w_0().child(
                    text(destination_label)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
            )
            .child(view().w_4().flex_shrink_0())
            .child(
                table_head().flex_1().min_w_0().child(
                    text("Source variable")
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
            )
            .child(view().w_8().flex_shrink_0()),
    );
    let initial = items.to_vec();
    let count = signal(initial.len());
    let ui = ui.clone();
    // The mounted list only grows at the end. Deletion rebuilds it from the draft.
    let body = table_body().gap_2().child(each(
        move || (0..count.get()).collect::<Vec<_>>(),
        |index| *index,
        move |row, _| {
            let index = row.get_untracked();
            let values = initial.get(index).cloned().unwrap_or_default();
            let ready = signal(mapping_complete(&values));
            let is_new_row = index + 1 == initial.len();
            let (destination, origin) = values;
            let input = |label: String,
                         value: String,
                         placeholder: &'static str,
                         column: fn(&mut (String, String)) -> &mut String| {
                let ui = ui.clone();
                ui::mapping_input(label, value, placeholder, is_new_row, move |value: &str| {
                    let complete = ui.edit_registry_text(|editor| {
                        editor.draft.as_mut().is_some_and(|form| {
                            form.update_mapping(http, index, column, value.to_owned())
                        })
                    });
                    ready.set(complete);
                })
            };
            let remove = ui.clone();
            let add = ui.clone();
            table_row()
                .items_center()
                .gap_2()
                .child(table_cell().flex_1().min_w_0().child(input(
                    format!("{destination_label} {}", index + 1),
                    destination,
                    dest_placeholder,
                    |row| &mut row.0,
                )))
                .child(ui::mapping_arrow())
                .child(table_cell().flex_1().min_w_0().child(input(
                    format!("Source variable {}", index + 1),
                    origin,
                    "SOURCE",
                    |row| &mut row.1,
                )))
                .child(
                    table_cell().w_8().flex_shrink_0().child(
                        when(
                            move || index + 1 < count.get(),
                            move || {
                                let remove = remove.clone();
                                ui::remove_mapping(index, move || {
                                    remove.edit(|w| {
                                        if let Some(form) = w.registry.draft.as_mut() {
                                            form.mapping_rows_mut(http).remove(index);
                                        }
                                    });
                                })
                                .into_element()
                            },
                        )
                        .otherwise(move || {
                            let ui = add.clone();
                            ui::add_mapping(ready, move || {
                                let added = ui.edit_registry_text(|editor| {
                                    editor
                                        .draft
                                        .as_mut()
                                        .is_some_and(|form| form.add_mapping(http))
                                });
                                if added {
                                    count.update(|count| *count += 1);
                                }
                            })
                            .into_element()
                        }),
                    ),
                )
        },
    ));
    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    text(title)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    text(hint)
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(table().accessibility_label(title).child(header).child(body))
}

pub(super) fn server_page(ui: &Ui, editor: &Editor, form: &ServerForm) -> impl IntoElement + use<> {
    let breadcrumb_name = if form.name.trim().is_empty() {
        "Unnamed server".to_owned()
    } else {
        form.name.clone()
    };
    let breadcrumb = ui::breadcrumb_subpage(
        ui,
        "Library",
        "MCP",
        "Back to MCP Library",
        navigate(ui, Page::Library),
        breadcrumb_name,
    );

    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::transport_tile(form.transport, 40.0, 20.0, true))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(ui::inline_header_input(
                    "Name",
                    form.name.clone(),
                    "Server name",
                    true,
                    update_field(ui, |f, v| f.name = v),
                    || (),
                    || (),
                ))
                .child(ui::inline_header_input(
                    "Description",
                    form.description.clone(),
                    "Add a description",
                    false,
                    update_field(ui, |f, v| f.description = v),
                    || (),
                    || (),
                )),
        )
        .child(ui::transport_badge(form.transport, true));

    let section_title = if form.transport == McpTransportType::Http {
        "Connection"
    } else {
        "Command"
    };
    let mut card = ui::section_card(section_title);

    if form.transport == McpTransportType::Http {
        card = card
            .child(
                view()
                    .gap(px(10.0))
                    .child(ui::inline_row_field(
                        "Endpoint",
                        form.endpoint.clone(),
                        "https://example.com/mcp",
                        Some(McpTransportType::Http),
                        update_field(ui, |f, v| f.endpoint = v),
                    ))
                    .child(ui::inline_row_field(
                        "Bearer Token",
                        form.bearer.clone(),
                        "Environment variable name",
                        None,
                        update_field(ui, |f, v| f.bearer = v),
                    )),
            )
            .child(mapping_rows(ui, &form.headers, true));
    } else {
        card = card
            .child(
                view()
                    .gap_1()
                    .child(
                        text("Command and arguments")
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(ui::command_input(
                        "Command and arguments",
                        form.command_line.clone(),
                        update_field(ui, |form, value| form.command_line = value),
                    ))
                    .child(
                        text("Quote arguments that contain spaces.")
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(mapping_rows(ui, &form.env, false));
    }

    let mut content = view().px(px(28.0)).pt_5().pb_5().gap(px(14.0)).min_w_0();
    if let Some(error) = &editor.error {
        content = content.child(text(error.clone()).role(AccessibilityRole::Alert));
    }
    if editor.stale || editor.snapshot.is_none() {
        let ui = ui.clone();
        content = content.child(
            view()
                .items_start()
                .child(action("Reload", move || ui.edit(|w| w.registry.reload()))),
        );
    }
    content = content.child(breadcrumb).child(header);
    if let Some(probe_state) = &editor.probe {
        content = content.child(probe_banner(
            probe_state,
            Some(&form.name),
            Some(ui.clone()),
        ));
    }
    content = content.child(card);

    let cancel = ui.clone();
    let inspect_ui = ui.clone();
    let check_ui = ui.clone();
    let save = ui.clone();
    let checking = editor.probe.as_ref().is_some_and(|p| p.running);
    let footer = view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_3()
        .px(px(28.0))
        .py_3()
        .border_t_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(ui::warning_icon())
        .child(
            text("Keep secrets out of commands, arguments, and endpoints.")
                .flex_1()
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(ui::secondary_button("Cancel", move || {
            cancel.edit(|w| w.request(Destination::Registry(Page::Library)))
        }))
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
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
                .on_press(move || {
                    with_parsed_server_draft(&inspect_ui, |ui, server_id, name, server| {
                        mcp_inspector::open(
                            ui,
                            mcp_inspector::Origin::Server,
                            server_id,
                            name,
                            server,
                        );
                    });
                })
                .child(ui::inspect_icon(14.0))
                .child(
                    text("Inspect")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .disabled(checking)
                .h(px(34.0))
                .px(px(14.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .text_color(ui::STDIO_FOREGROUND)
                .on_press(move || {
                    with_parsed_server_draft(&check_ui, |ui, server_id, name, server| {
                        start_probe(ui, server_id, name, server);
                    });
                })
                .child(
                    text(if checking { "Checking…" } else { "Check" })
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(ui::primary_button(
            "Save",
            editor.stale || editor.snapshot.is_none(),
            move || {
                save.edit(|w| {
                    if w.registry.save_server() {
                        w.prune_health();
                    }
                })
            },
        ));

    view()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(scroll().flex_1().min_h_0().child(content))
        .child(footer)
}
