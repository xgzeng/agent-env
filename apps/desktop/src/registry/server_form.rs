//! MCP server definition editor form and environment/header mapping table.

use agent_env::mcp::McpTransportType;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::editor::{Editor, Page, ServerForm, mapping_complete};
use super::navigate;
use super::probe::{ProbeState, probe_banner, start_probe};
use crate::{Destination, Ui, action, ui};

fn update_field(
    ui: &Ui,
    changed: Signal<u64>,
    f: impl Fn(&mut ServerForm, String) + Clone + 'static,
) -> impl Fn(&str) + Clone + 'static {
    let ui = ui.clone();
    move |value| {
        ui.edit_registry_text(|editor| {
            editor.probe = None;
            if let Some(form) = editor.draft.as_mut() {
                f(form, value.to_owned());
            }
        });
        changed.update(|n| *n += 1);
    }
}

fn mapping_rows(
    ui: &Ui,
    changed: Signal<u64>,
    items: &[(String, String)],
    http: bool,
) -> impl IntoElement + use<> {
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
                        editor.probe = None;
                        editor.draft.as_mut().is_some_and(|form| {
                            form.update_mapping(http, index, column, value.to_owned())
                        })
                    });
                    changed.update(|n| *n += 1);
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
                                        w.registry.probe = None;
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
                                    editor.probe = None;
                                    editor
                                        .draft
                                        .as_mut()
                                        .is_some_and(|form| form.add_mapping(http))
                                });
                                changed.update(|n| *n += 1);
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
        .child(
            text("Enter variable names only. Keep secret values in the environment.")
                .text_xs()
                .text_color(ui::muted_foreground),
        )
        .child(table().accessibility_label(title).child(header).child(body))
}

pub(super) fn server_page(ui: &Ui, editor: &Editor, form: &ServerForm) -> impl IntoElement + use<> {
    let changed = signal(0u64);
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
                .child(
                    text("Edit name and description")
                        .text_xs()
                        .text_color(ui::muted_foreground),
                )
                .child(ui::inline_header_input(
                    "Name",
                    form.name.clone(),
                    "Server name",
                    true,
                    update_field(ui, changed, |f, v| f.name = v),
                    || (),
                    || (),
                ))
                .child(ui::inline_header_input(
                    "Description",
                    form.description.clone(),
                    "Add a description",
                    false,
                    update_field(ui, changed, |f, v| f.description = v),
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
                        update_field(ui, changed, |f, v| f.endpoint = v),
                    ))
                    .child(ui::inline_row_field(
                        "Bearer token variable",
                        form.bearer.clone(),
                        "Environment variable name",
                        None,
                        update_field(ui, changed, |f, v| f.bearer = v),
                    )),
            )
            .child(mapping_rows(ui, changed, &form.headers, true));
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
                        update_field(ui, changed, |form, value| form.command_line = value),
                    ))
                    .child(
                        text("Quote arguments that contain spaces.")
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(mapping_rows(ui, changed, &form.env, false));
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
    let results = ui.clone();
    content = content
        .child(dynamic(move || {
            changed.get();
            let workspace = results.workspace.borrow();
            view().child(workspace.registry.probe.as_ref().map(probe_banner))
        }))
        .child(card);

    let cancel = ui.clone();
    let controls = ui.clone();
    let guidance = if form.transport == McpTransportType::Http {
        "Testing contacts this endpoint without saving."
    } else {
        "Testing runs this command without saving."
    };
    let footer = view()
        .flex_shrink_0()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_3()
        .px(px(28.0))
        .py_3()
        .border_t_1()
        .border_color(ui::border)
        .bg(ui::card_surface)
        .child(
            text(guidance)
                .flex_1()
                .text_size(px(12.5))
                .text_color(ui::muted_foreground),
        )
        .child(ui::secondary_button("Cancel", move || {
            cancel.edit(|w| w.request(Destination::Registry(Page::Library)))
        }))
        .child(dynamic(move || {
            changed.get();
            let workspace = controls.workspace.borrow();
            let editor = &workspace.registry;
            let dirty = editor.dirty();
            let running = matches!(editor.probe, Some(ProbeState::Running(_)));
            let save = controls.clone();
            let test = controls.clone();
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(dirty.then(|| {
                    text("Unsaved changes")
                        .text_xs()
                        .text_color(ui::muted_foreground)
                }))
                .child(
                    nsh_base::button()
                        .app_class(ui::PRESSABLE)
                        .test_id("test-connection")
                        .disabled(running)
                        .h(px(34.0))
                        .px_3()
                        .rounded_md()
                        .justify_center()
                        .border_1()
                        .border_color(ui::border)
                        .bg(ui::card_surface)
                        .on_press(move || start_probe(&test))
                        .child(
                            text(if running {
                                "Testing…"
                            } else {
                                "Test connection"
                            })
                            .text_size(px(13.0)),
                        ),
                )
                .child(ui::primary_button(
                    "Save",
                    !dirty || editor.stale || editor.snapshot.is_none(),
                    move || {
                        save.edit(|w| {
                            if w.registry.dirty() && w.registry.save_server() {
                                w.prune_health();
                            }
                        })
                    },
                ))
        }));

    let server_id = match &editor.page {
        Page::Server(id) => id.as_str(),
        Page::Library => "",
    };
    let usage_summary = ui.usage.get();
    let matching_projects = usage_summary
        .projects_for(agent_env::ResourceKind::McpServer, server_id)
        .to_vec();
    let preset_refs = crate::usage::registry_preset_references(
        editor.registry(),
        agent_env::ResourceKind::McpServer,
        server_id,
    );
    let mut usage_card = ui::section_card("Usage").child(ui::kv_row(
        "Recent projects",
        136.0,
        usage_summary.label(agent_env::ResourceKind::McpServer, server_id),
    ));
    if !matching_projects.is_empty() {
        let mut links = view().flex_row().flex_wrap().items_center().gap_2();
        for proj in matching_projects {
            let nav_ui = ui.clone();
            let root = proj.root.clone();
            links = links.child(ui::secondary_button(proj.label, move || {
                nav_ui.edit(|w| w.request(Destination::Project(root.clone())));
            }));
        }
        usage_card = usage_card.child(ui::kv_custom_row("Matches", 136.0, false, links));
    }
    if !preset_refs.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap_2();
        for (preset_id, preset_name) in preset_refs {
            let nav_ui = ui.clone();
            pills = pills.child(ui::secondary_button(preset_name, move || {
                nav_ui.edit(|w| w.request(Destination::Preset(preset_id.clone())));
            }));
        }
        usage_card = usage_card.child(ui::kv_custom_row("Registry presets", 136.0, false, pills));
    }
    usage_card = usage_card.child(
        text(usage_summary.advisory_note())
            .text_size(px(11.5))
            .text_color(ui::muted_foreground),
    );
    content = content.child(usage_card);

    view()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(scroll().flex_1().min_h_0().child(content))
        .child(footer)
}
