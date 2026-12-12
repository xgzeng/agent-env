//! Tools, Resources, and Prompts tabs for the live MCP server inspector.

use std::collections::BTreeSet;

use agent_env::mcp::probe::{
    InspectedPrompt, InspectedResource, InspectedResourceTemplate, InspectedTool, InspectionReport,
};
use nsh_base::{button, collapsible, theme};
use nsh_core::prelude::*;

use super::schema::{extract_schema_params, format_bytes};
use crate::ui;

fn filter_box(placeholder: &'static str, query: Signal<String>) -> impl IntoElement + use<> {
    ui::search_input(
        placeholder,
        placeholder,
        None,
        ui::LIBRARY_SURFACE,
        Some(320.0),
        move || query.get(),
        move |q| query.set(q.to_owned()),
    )
}

fn muted_empty(message: &'static str) -> impl IntoElement {
    text(message)
        .text_sm()
        .text_color(|| theme().muted_foreground)
}

fn schema_code_block(heading: &'static str, json: String) -> impl IntoElement + use<> {
    view()
        .gap_1()
        .child(
            text(heading)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view().p_3().rounded_md().bg(ui::TERMINAL_SURFACE).child(
                text(json)
                    .text_size(px(11.5))
                    .text_color(ui::TERMINAL_FOREGROUND),
            ),
        )
}

fn param_row(
    name: String,
    ty: Option<String>,
    required: bool,
    show_optional: bool,
    description: Option<String>,
) -> impl IntoElement + use<> {
    let mut row = view().flex_row().flex_wrap().items_center().gap_2().child(
        text(name)
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD),
    );
    if let Some(ty) = ty {
        row = row.child(ui::pill_badge(
            ty,
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));
    }
    if required {
        row = row.child(ui::pill_badge(
            "required",
            ui::WARNING_BADGE_SURFACE,
            ui::WARNING_FOREGROUND,
        ));
    } else if show_optional {
        row = row.child(ui::pill_badge(
            "optional",
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));
    }
    if let Some(desc) = description {
        row = row.child(
            text(desc)
                .text_size(px(12.0))
                .text_color(|| theme().muted_foreground),
        );
    }
    row
}

fn matches_text(q: &str, name: &str, secondary: Option<&str>, desc: Option<&str>) -> bool {
    q.is_empty()
        || name.to_lowercase().contains(q)
        || secondary.is_some_and(|s| s.to_lowercase().contains(q))
        || desc.is_some_and(|s| s.to_lowercase().contains(q))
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
        for (enabled, label, bg, fg) in [
            (
                ann.read_only_hint == Some(true),
                "Read-only",
                ui::SUCCESS_SURFACE,
                ui::SUCCESS_FOREGROUND,
            ),
            (
                ann.destructive_hint == Some(true),
                "Destructive",
                ui::ERROR_SURFACE,
                ui::ERROR_FOREGROUND,
            ),
            (
                ann.idempotent_hint == Some(true),
                "Idempotent",
                ui::STDIO_SURFACE,
                ui::STDIO_FOREGROUND,
            ),
            (
                ann.open_world_hint == Some(true),
                "Open world",
                ui::PRESET_BADGE_SURFACE,
                ui::PRESET_BADGE_FOREGROUND,
            ),
        ] {
            if enabled {
                badges = badges.child(ui::pill_badge(label, bg, fg));
            }
        }
    }
    let param_count_label = if params.is_empty() {
        "No params".to_owned()
    } else {
        ui::plural(params.len(), "param", "params")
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
            param_list = param_list.child(param_row(
                param.name,
                Some(param.ty),
                param.required,
                false,
                param.description,
            ));
        }
        detail = detail.child(param_list);
    }

    detail = detail.child(schema_code_block("INPUT SCHEMA", schema_json));
    if let Some(out_json) = output_schema_json {
        detail = detail.child(schema_code_block("OUTPUT SCHEMA", out_json));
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

struct UriCard<'a> {
    key: String,
    name: &'a str,
    title: Option<&'a str>,
    uri: &'a str,
    description: Option<&'a str>,
    mime_type: Option<&'a str>,
    size: Option<u64>,
    is_template: bool,
}

fn uri_card(spec: UriCard<'_>) -> impl IntoElement + use<> {
    let mut badges = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    if spec.is_template {
        badges = badges.child(ui::pill_badge(
            "Template",
            ui::PRESET_BADGE_SURFACE,
            ui::PRESET_BADGE_FOREGROUND,
        ));
    }
    if let Some(mime) = spec.mime_type {
        badges = badges.child(ui::pill_badge(
            mime.to_owned(),
            ui::HTTP_SURFACE,
            ui::HTTP_FOREGROUND,
        ));
    }
    if let Some(bytes) = spec.size {
        badges = badges.child(ui::pill_badge(
            format_bytes(bytes),
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));
    }

    let mut card = view()
        .key(spec.key)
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
                            text(spec.name.to_owned())
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(spec.title.map(|t| {
                            text(t.to_owned())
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
                    text(spec.uri.to_owned())
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    if let Some(desc) = spec.description {
        card = card.child(
            text(desc.to_owned())
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    card
}

fn prompt_card(prompt: &InspectedPrompt) -> impl IntoElement + use<> {
    let arg_badge = if prompt.arguments.is_empty() {
        "No args".to_owned()
    } else {
        ui::plural(prompt.arguments.len(), "arg", "args")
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
            args_section = args_section.child(param_row(
                arg.name.clone(),
                None,
                arg.required,
                true,
                arg.description.clone(),
            ));
        }
        card = card.child(args_section);
    }
    card
}

fn capability_tab_container(errors: &[Option<&str>]) -> View {
    let mut container = view().gap_3();
    for err in errors.iter().flatten() {
        container = container.child(ui::alert_banner(
            ui::ERROR_SURFACE,
            ui::ERROR_FOREGROUND,
            *err,
        ));
    }
    container
}

pub(super) fn tools_tab(
    report: &InspectionReport,
    query: Signal<String>,
    expanded_set: Signal<BTreeSet<String>>,
) -> impl IntoElement + use<> {
    let container = capability_tab_container(&[report.tools_error.as_deref()]);
    if !report.capabilities.tools {
        return container
            .child(muted_empty(
                "This server does not advertise the tools capability.",
            ))
            .into_element();
    }
    if report.tools.is_empty() {
        return container
            .child(muted_empty("No tools reported by this server."))
            .into_element();
    }

    let tools = report.tools.clone();
    container
        .child(filter_box("Filter tools…", query))
        .child(dynamic(move || {
            let q = query.get().trim().to_lowercase();
            let matching: Vec<&InspectedTool> = tools
                .iter()
                .filter(|t| matches_text(&q, &t.name, t.title.as_deref(), t.description.as_deref()))
                .collect();
            let mut list = view().gap_2();
            if matching.is_empty() {
                return list.child(muted_empty("No matching tools."));
            }
            for tool in matching {
                list = list.child(tool_card(tool, expanded_set));
            }
            list
        }))
        .into_element()
}

pub(super) fn resources_tab(
    report: &InspectionReport,
    query: Signal<String>,
) -> impl IntoElement + use<> {
    let container = capability_tab_container(&[
        report.resources_error.as_deref(),
        report.resource_templates_error.as_deref(),
    ]);
    if !report.capabilities.resources {
        return container
            .child(muted_empty(
                "This server does not advertise the resources capability.",
            ))
            .into_element();
    }
    if report.resources.is_empty() && report.resource_templates.is_empty() {
        return container
            .child(muted_empty(
                "No resources or resource templates reported by this server.",
            ))
            .into_element();
    }

    let resources = report.resources.clone();
    let templates = report.resource_templates.clone();
    container
        .child(filter_box("Filter resources…", query))
        .child(dynamic(move || {
            let q = query.get().trim().to_lowercase();
            let matching_res: Vec<&InspectedResource> = resources
                .iter()
                .filter(|r| matches_text(&q, &r.name, Some(&r.uri), r.description.as_deref()))
                .collect();
            let matching_tpl: Vec<&InspectedResourceTemplate> = templates
                .iter()
                .filter(|t| {
                    matches_text(&q, &t.name, Some(&t.uri_template), t.description.as_deref())
                })
                .collect();
            let mut list = view().gap_3();
            if matching_res.is_empty() && matching_tpl.is_empty() {
                return list.child(muted_empty("No matching resources."));
            }
            if !matching_res.is_empty() {
                let mut section = view().gap_2().child(
                    text(format!("RESOURCES ({})", matching_res.len()))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                );
                for res in matching_res {
                    section = section.child(uri_card(UriCard {
                        key: format!("res:{}", res.uri),
                        name: &res.name,
                        title: res.title.as_deref(),
                        uri: &res.uri,
                        description: res.description.as_deref(),
                        mime_type: res.mime_type.as_deref(),
                        size: res.size,
                        is_template: false,
                    }));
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
                    section = section.child(uri_card(UriCard {
                        key: format!("tpl:{}", tpl.uri_template),
                        name: &tpl.name,
                        title: tpl.title.as_deref(),
                        uri: &tpl.uri_template,
                        description: tpl.description.as_deref(),
                        mime_type: tpl.mime_type.as_deref(),
                        size: None,
                        is_template: true,
                    }));
                }
                list = list.child(section);
            }
            list
        }))
        .into_element()
}

pub(super) fn prompts_tab(
    report: &InspectionReport,
    query: Signal<String>,
) -> impl IntoElement + use<> {
    let container = capability_tab_container(&[report.prompts_error.as_deref()]);
    if !report.capabilities.prompts {
        return container
            .child(muted_empty(
                "This server does not advertise the prompts capability.",
            ))
            .into_element();
    }
    if report.prompts.is_empty() {
        return container
            .child(muted_empty("No prompts reported by this server."))
            .into_element();
    }

    let prompts = report.prompts.clone();
    container
        .child(filter_box("Filter prompts…", query))
        .child(dynamic(move || {
            let q = query.get().trim().to_lowercase();
            let matching: Vec<&InspectedPrompt> = prompts
                .iter()
                .filter(|p| matches_text(&q, &p.name, p.title.as_deref(), p.description.as_deref()))
                .collect();
            let mut list = view().gap_2();
            if matching.is_empty() {
                return list.child(muted_empty("No matching prompts."));
            }
            for prompt in matching {
                list = list.child(prompt_card(prompt));
            }
            list
        }))
        .into_element()
}
