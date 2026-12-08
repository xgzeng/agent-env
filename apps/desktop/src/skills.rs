//! Browse-only central Skills Manager catalog, skill details, and skill preset views.

use agent_env::hash::parse_skill_md;
use agent_env::skills_manager::{AgentInfo, Catalog, SkillInfo, load_catalog};
use nsh_base::{SelectEntry, SelectItem, button, input, select, theme};
use nsh_core::prelude::*;

use super::{Destination, Ui, registry, ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ScopeFilter {
    #[default]
    All,
    Global,
    InPresets,
    Standalone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Filter {
    pub query: String,
    pub scope: ScopeFilter,
    pub preset: Option<String>,
    pub tag: Option<String>,
}

impl Filter {
    pub(super) fn matches(&self, skill: &SkillInfo) -> bool {
        let scope_ok = match self.scope {
            ScopeFilter::All => true,
            ScopeFilter::Global => !skill.deployed_to.is_empty(),
            ScopeFilter::InPresets => !skill.presets.is_empty(),
            ScopeFilter::Standalone => skill.presets.is_empty(),
        };
        if !scope_ok {
            return false;
        }
        if let Some(preset) = &self.preset
            && !skill.presets.iter().any(|p| p == preset)
        {
            return false;
        }
        if let Some(tag) = &self.tag
            && !skill.tags.iter().any(|t| t == tag)
        {
            return false;
        }
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        skill.name.to_lowercase().contains(&q)
            || skill
                .description
                .as_deref()
                .is_some_and(|d| d.to_lowercase().contains(&q))
            || skill.tags.iter().any(|t| t.to_lowercase().contains(&q))
            || skill.presets.iter().any(|p| p.to_lowercase().contains(&q))
            || skill
                .source_type
                .as_deref()
                .is_some_and(|s| s.to_lowercase().contains(&q))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Library,
    SkillPreset(String),
    McpPreset(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Library,
    Skill { name: String, origin: Origin },
    Preset(String),
}

pub(super) struct Viewer {
    pub page: Page,
    catalog: Result<Catalog, String>,
}

impl Default for Viewer {
    fn default() -> Self {
        Self::new()
    }
}

impl Viewer {
    pub fn new() -> Self {
        Self::with_catalog(load_catalog(None).map_err(|e| e.to_string()))
    }

    pub fn with_catalog(catalog: Result<Catalog, String>) -> Self {
        Self {
            page: Page::Library,
            catalog,
        }
    }

    pub fn reload(&mut self) {
        self.catalog = load_catalog(None).map_err(|e| e.to_string());
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_ref().ok()
    }

    pub fn error(&self) -> Option<&str> {
        self.catalog.as_ref().err().map(String::as_str)
    }

    pub fn open(&mut self, page: Page) {
        self.page = page;
    }
}

fn navigate(ui: &Ui, page: Page) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || ui.edit(|w| w.request(Destination::Skills(page.clone())))
}

fn refresh_button(ui: &Ui) -> impl IntoElement + use<> {
    let refresh_ui = ui.clone();
    button()
        .app_class(ui::PRESSABLE)
        .h(px(34.0))
        .px(px(14.0))
        .items_center()
        .justify_center()
        .rounded_md()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .on_press(move || {
            refresh_ui.edit(|w| {
                w.skills.reload();
                if !w.registry.dirty() {
                    w.registry.reload();
                }
            })
        })
        .child(
            text("Refresh")
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM),
        )
}

fn preset_filter_select(presets: Vec<String>, filter: Signal<Filter>) -> impl IntoElement + use<> {
    let mut choices = Vec::with_capacity(presets.len() + 1);
    choices.push(SelectItem::new("__all__", "All presets"));
    for name in &presets {
        choices.push(SelectItem::new(name.clone(), name.clone()));
    }
    select()
        .accessibility_label("Filter by preset")
        .items(choices)
        .value(move || {
            Some(SharedString::from(
                filter.get().preset.unwrap_or_else(|| "__all__".to_owned()),
            ))
        })
        .on_change(move |value: &Option<SharedString>| {
            if let Some(selected) = value {
                let next = (selected.as_str() != "__all__").then(|| selected.to_string());
                filter.update(|f| f.preset = next);
            }
        })
        .trigger(
            view()
                .px_3()
                .h(px(34.0))
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .child(
                    text(move || match filter.get().preset {
                        Some(name) => format!("Preset · {name}"),
                        None => "Preset · All".to_owned(),
                    })
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM),
                ),
        )
        .popup_style(|s| {
            s.p_1()
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(|| theme().popover)
                .shadow_md()
        })
        .render_item(|entry: &SelectEntry| view().px_2().py_1().child(text(entry.title.clone())))
        .item_class("rounded-md focus:bg-accent selected:font-medium")
}

fn skill_card(ui: &Ui, skill: &SkillInfo) -> impl IntoElement + use<> {
    let name = skill.name.clone();
    let description = skill
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or("No description")
        .to_owned();
    let is_global = !skill.deployed_to.is_empty();
    let global_count = skill.deployed_to.len();
    let source = skill.source_type.clone();
    let presets = skill.presets.clone();
    let tags = skill.tags.clone();
    let card_nav = navigate(
        ui,
        Page::Skill {
            name: name.clone(),
            origin: Origin::Library,
        },
    );

    let mut badges = view().flex_row().items_center().gap(px(6.0));
    if is_global {
        badges = badges.child(ui::pill_badge(
            "GLOBAL",
            ui::SKILL_BADGE_SURFACE,
            ui::SKILL_ENABLED,
        ));
    }
    if let Some(src) = source.as_deref().filter(|s| !s.trim().is_empty()) {
        badges = badges.child(ui::pill_badge(
            src.to_uppercase(),
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));
    }

    let top_row = button()
        .app_class(ui::PRESSABLE)
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .rounded_md()
        .accessibility_label(format!("Inspect skill {name}"))
        .on_press(card_nav)
        .child(ui::skill_tile(36.0, 18.0, true))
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
        .child(badges);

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
            let filter = ui.skills_filter;
            let target = preset_name.clone();
            footer = footer.child(
                button()
                    .app_class(ui::PRESSABLE)
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::PRESET_SURFACE)
                    .accessibility_label(format!("Filter by preset {preset_name}"))
                    .on_press(move || filter.update(|f| f.preset = Some(target.clone())))
                    .child(
                        text(preset_name)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ui::STDIO_FOREGROUND),
                    ),
            );
        }
    }
    for tag in tags {
        let filter = ui.skills_filter;
        let target = tag.clone();
        footer = footer.child(
            button()
                .app_class(ui::PRESSABLE)
                .px_2()
                .py(px(2.0))
                .rounded_md()
                .bg(ui::WORKSPACE_SURFACE)
                .accessibility_label(format!("Filter by tag {tag}"))
                .on_press(move || filter.update(|f| f.tag = Some(target.clone())))
                .child(
                    text(format!("#{tag}"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    footer = footer.child(view().flex_1());
    if is_global {
        let noun = if global_count == 1 {
            "1 global agent".to_owned()
        } else {
            format!("{global_count} global agents")
        };
        footer = footer.child(
            text(noun)
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    }

    view()
        .key(name)
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(top_row)
        .child(footer)
}

fn unavailable_card(ui: &Ui, error: &str) -> impl IntoElement + use<> {
    view()
        .p_4()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(ui::WARNING_BORDER)
        .bg(ui::WARNING_SURFACE)
        .role(AccessibilityRole::Alert)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui::warning_icon())
                .child(
                    text("Skills Manager catalog is unavailable")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ui::WARNING_FOREGROUND),
                ),
        )
        .child(
            text(error.to_owned())
                .text_size(px(12.5))
                .text_color(ui::WARNING_FOREGROUND),
        )
        .child(view().items_start().child(refresh_button(ui)))
}

fn library_page(ui: &Ui, viewer: &Viewer) -> impl IntoElement + use<> {
    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(ui::breadcrumb(ui, "Library", "Skills"));

    let Some(catalog) = viewer.catalog() else {
        body = body
            .child(
                text("Skill Library")
                    .text_size(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(unavailable_card(
                ui,
                viewer
                    .error()
                    .unwrap_or("Initialize Skills Manager at https://skillsmanager.dev."),
            ));
        return scroll().flex_1().child(body);
    };

    let total = catalog.skills.len();
    let preset_count = catalog.presets.len();
    let global_count = catalog
        .skills
        .iter()
        .filter(|s| !s.deployed_to.is_empty())
        .count();
    let in_presets_count = catalog
        .skills
        .iter()
        .filter(|s| !s.presets.is_empty())
        .count();
    let standalone_count = total - in_presets_count;

    let skill_noun = if total == 1 { "skill" } else { "skills" };
    let preset_noun = if preset_count == 1 {
        "preset"
    } else {
        "presets"
    };

    let header = view()
        .flex_row()
        .items_start()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    text("Skill Library")
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(format!(
                        "{total} {skill_noun} · {preset_count} {preset_noun} · {global_count} deployed globally · browse-only from Skills Manager"
                    ))
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(refresh_button(ui));
    body = body.child(header);

    let filter = ui.skills_filter;
    let search_box = view()
        .flex_1()
        .max_w(px(280.0))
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
                .test_id("skill-library-search")
                .label("Search skills")
                .placeholder("Search skills, tags, or presets")
                .bg(AdaptiveColor::TRANSPARENT)
                .text_size(px(13.0))
                .value(move || filter.get().query)
                .on_change(move |q: &str| {
                    filter.update(|f| f.query = q.to_owned());
                }),
        );

    let chips = dynamic(move || {
        let current = filter.get();
        let mut row = view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(ui::filter_chip(
                format!("All · {total}"),
                current.scope == ScopeFilter::All,
                move || filter.update(|f| f.scope = ScopeFilter::All),
            ))
            .child(ui::filter_chip(
                format!("Global · {global_count}"),
                current.scope == ScopeFilter::Global,
                move || filter.update(|f| f.scope = ScopeFilter::Global),
            ))
            .child(ui::filter_chip(
                format!("In presets · {in_presets_count}"),
                current.scope == ScopeFilter::InPresets,
                move || filter.update(|f| f.scope = ScopeFilter::InPresets),
            ))
            .child(ui::filter_chip(
                format!("Standalone · {standalone_count}"),
                current.scope == ScopeFilter::Standalone,
                move || filter.update(|f| f.scope = ScopeFilter::Standalone),
            ));
        if let Some(tag) = current.tag {
            row = row.child(ui::filter_chip(
                format!("Tag: #{tag} ×"),
                true,
                move || filter.update(|f| f.tag = None),
            ));
        }
        row
    });

    let mut preset_names: Vec<String> = catalog.presets.iter().map(|p| p.name.clone()).collect();
    preset_names.sort();

    let mut toolbar = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(search_box);
    if !preset_names.is_empty() {
        toolbar = toolbar.child(preset_filter_select(preset_names, filter));
    }
    toolbar = toolbar.child(chips);
    body = body.child(toolbar);

    let mut skills = catalog.skills.clone();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    let card_ui = ui.clone();

    body = body.child(dynamic(move || {
        let current = filter.get();
        let matching: Vec<_> = skills.iter().filter(|s| current.matches(s)).collect();
        let mut grid = view().gap_3();
        if skills.is_empty() {
            return grid.child(
                text("No skills installed in Skills Manager yet.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            );
        }
        if matching.is_empty() {
            return grid.child(
                text("No matching skills.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            );
        }
        for pair in matching.chunks(2) {
            let mut row = view().flex_row().gap_3();
            for skill in pair {
                row = row.child(skill_card(&card_ui, skill));
            }
            if pair.len() == 1 {
                row = row.child(view().flex_1().min_w_0());
            }
            grid = grid.child(row);
        }
        grid
    }));

    scroll().flex_1().child(body)
}

fn resolve_agent(agents: &[AgentInfo], key: &str) -> AgentInfo {
    agents
        .iter()
        .find(|a| a.key == key)
        .cloned()
        .unwrap_or_else(|| AgentInfo {
            key: key.to_owned(),
            display_name: key.to_owned(),
            installed: true,
            enabled: true,
            skills_dir: None,
            project_relative_skills_dir: None,
            is_custom: true,
            category: None,
        })
}

fn detail_page(
    ui: &Ui,
    viewer: &Viewer,
    registry: Option<&agent_env::mcp::registry::Registry>,
    name: &str,
    origin: &Origin,
) -> impl IntoElement + use<> {
    let breadcrumb = match origin {
        Origin::Library => ui::breadcrumb_subpage(
            ui,
            "Library",
            "Skills",
            "Back to Skill Library",
            navigate(ui, Page::Library),
            name.to_owned(),
        )
        .into_element(),
        Origin::SkillPreset(preset_name) => ui::breadcrumb_subpage(
            ui,
            "Presets",
            preset_name.clone(),
            "Back to preset",
            navigate(ui, Page::Preset(preset_name.clone())),
            name.to_owned(),
        )
        .into_element(),
        Origin::McpPreset(mcp_id) => {
            let preset_label = registry
                .and_then(|r| r.presets.get(mcp_id))
                .and_then(|p| p.name.as_deref())
                .unwrap_or("Unnamed preset")
                .to_owned();
            let back_ui = ui.clone();
            let target_id = mcp_id.clone();
            ui::breadcrumb_subpage(
                ui,
                "Presets",
                preset_label,
                "Back to preset",
                move || {
                    back_ui.edit(|w| {
                        w.request(Destination::Registry(registry::Page::Preset(
                            target_id.clone(),
                        )))
                    })
                },
                name.to_owned(),
            )
            .into_element()
        }
    };

    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(breadcrumb);

    let Some(catalog) = viewer.catalog() else {
        body = body.child(unavailable_card(
            ui,
            viewer
                .error()
                .unwrap_or("Skills Manager catalog is unavailable."),
        ));
        return scroll().flex_1().child(body);
    };

    let Some(skill) = catalog.find_skill(name) else {
        body = body
            .child(
                text(name.to_owned())
                    .text_size(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text("This skill is no longer in the Skills Manager catalog.")
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
            );
        return scroll().flex_1().child(body);
    };

    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::skill_tile(40.0, 20.0, true))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(skill.name.clone())
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    text(
                        skill
                            .description
                            .as_deref()
                            .filter(|d| !d.trim().is_empty())
                            .unwrap_or("No description")
                            .to_owned(),
                    )
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(ui::pill_badge(
            "READ-ONLY · SKILLS MANAGER",
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));
    body = body.child(header);

    let mut meta_card = view()
        .p_4()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            text("METADATA")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(meta_row("Central path", skill.path.display().to_string()));

    if let Some(src) = skill
        .source_type
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let value = match skill.source_ref.as_deref().filter(|r| !r.trim().is_empty()) {
            Some(reference) => format!("{src} ({reference})"),
            None => src.to_owned(),
        };
        meta_card = meta_card.child(meta_row("Source", value));
    }

    if !skill.presets.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for preset_name in &skill.presets {
            let open_ui = ui.clone();
            let target_name = preset_name.clone();
            let mcp_match = registry.and_then(|r| {
                r.presets.iter().find_map(|(id, p)| {
                    (p.name.as_deref() == Some(target_name.as_str())).then(|| id.clone())
                })
            });
            pills = pills.child(
                button()
                    .app_class(ui::PRESSABLE)
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::PRESET_SURFACE)
                    .accessibility_label(format!("Open preset {preset_name}"))
                    .on_press(move || {
                        let destination = match &mcp_match {
                            Some(id) => Destination::Registry(registry::Page::Preset(id.clone())),
                            None => Destination::Skills(Page::Preset(target_name.clone())),
                        };
                        open_ui.edit(|w| w.request(destination));
                    })
                    .child(
                        text(preset_name.clone())
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ui::STDIO_FOREGROUND),
                    ),
            );
        }
        meta_card = meta_card.child(meta_custom_row("Presets", pills));
    }

    if !skill.tags.is_empty() {
        let mut pills = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for tag in &skill.tags {
            pills = pills.child(
                view()
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::WORKSPACE_SURFACE)
                    .child(
                        text(format!("#{tag}"))
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        meta_card = meta_card.child(meta_custom_row("Tags", pills));
    }

    if skill.deployed_to.is_empty() {
        meta_card = meta_card.child(meta_row("Global deployments", "None".into()));
    } else {
        let mut agents_row = view().flex_row().flex_wrap().items_center().gap(px(6.0));
        for agent_key in &skill.deployed_to {
            let info = resolve_agent(&catalog.agents, agent_key);
            agents_row = agents_row.child(ui::agent_badge(&info));
        }
        meta_card = meta_card.child(meta_custom_row("Global deployments", agents_row));
    }

    let doc = parse_skill_md(&skill.path);
    let extra_frontmatter: Vec<_> = doc
        .frontmatter
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "name" | "description"))
        .collect();
    if !extra_frontmatter.is_empty() {
        for (field, value) in extra_frontmatter {
            meta_card = meta_card.child(meta_row(field, value.clone()));
        }
    }
    body = body.child(meta_card);

    let mut doc_card = view()
        .p_4()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            text("SKILL.MD")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        );

    if doc.exists {
        if doc.body.trim().is_empty() {
            doc_card = doc_card.child(
                text("SKILL.md has no markdown body.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            );
        } else {
            doc_card = doc_card.child(ui::markdown_view(doc.body));
        }
    } else {
        doc_card = doc_card.child(
            text("SKILL.md unavailable on disk.")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }
    body = body.child(doc_card);

    scroll().flex_1().child(body)
}

fn meta_row(label: &str, value: String) -> impl IntoElement + use<> {
    view()
        .flex_row()
        .items_start()
        .gap_3()
        .child(
            text(label.to_owned())
                .w(px(136.0))
                .flex_shrink_0()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().muted_foreground),
        )
        .child(text(value).flex_1().min_w_0().text_size(px(12.5)))
}

fn meta_custom_row(label: &str, content: impl IntoElement) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            text(label.to_owned())
                .w(px(136.0))
                .flex_shrink_0()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().muted_foreground),
        )
        .child(view().flex_1().min_w_0().child(content))
}

pub(super) fn read_only_skills_card(
    ui: &Ui,
    catalog: &Catalog,
    preset_name: &str,
    origin: Origin,
) -> impl IntoElement + use<> {
    let mut members: Vec<&SkillInfo> = catalog
        .skills
        .iter()
        .filter(|s| s.presets.iter().any(|p| p == preset_name))
        .collect();
    members.sort_by(|a, b| a.name.cmp(&b.name));
    let count = members.len();
    let noun = if count == 1 {
        "1 skill"
    } else {
        &format!("{count} skills")
    };

    let mut card = view()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px_4()
                .py(px(14.0))
                .border_b_1()
                .border_color(ui::CARD_DIVIDER)
                .child(
                    text("Skills")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::pill_badge(
                    noun.to_owned(),
                    ui::SKILL_BADGE_SURFACE,
                    ui::SKILL_ENABLED,
                ))
                .child(view().flex_1())
                .child(
                    text("Managed in Skills Manager")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if members.is_empty() {
        card = card.child(
            view().p_4().child(
                text("No skills in this Skills Manager preset.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            ),
        );
    } else {
        let len = members.len();
        for (idx, skill) in members.into_iter().enumerate() {
            let skill_name = skill.name.clone();
            let description = skill
                .description
                .as_deref()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or("No description")
                .to_owned();
            let is_global = !skill.deployed_to.is_empty();
            let row_nav = navigate(
                ui,
                Page::Skill {
                    name: skill_name.clone(),
                    origin: origin.clone(),
                },
            );
            card = card.child(
                button()
                    .app_class(ui::PRESSABLE)
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .accessibility_label(format!("Inspect skill {skill_name}"))
                    .when(idx + 1 < len, |r| {
                        r.border_b_1().border_color(ui::CARD_DIVIDER)
                    })
                    .on_press(row_nav)
                    .child(ui::skill_tile(32.0, 16.0, true))
                    .child(
                        view()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                text(skill_name)
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(
                                text(description)
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .child(is_global.then(|| {
                        ui::pill_badge("GLOBAL", ui::SKILL_BADGE_SURFACE, ui::SKILL_ENABLED)
                    })),
            );
        }
    }
    card
}

fn preset_page(ui: &Ui, viewer: &Viewer, preset_name: &str) -> impl IntoElement + use<> {
    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .min_w_0()
        .child(ui::breadcrumb(ui, "Presets", preset_name.to_owned()));

    let Some(catalog) = viewer.catalog() else {
        body = body.child(unavailable_card(
            ui,
            viewer
                .error()
                .unwrap_or("Skills Manager catalog is unavailable."),
        ));
        return scroll().flex_1().child(body);
    };

    let Some(preset) = catalog.find_preset(preset_name) else {
        body = body
            .child(
                text(preset_name.to_owned())
                    .text_size(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text("This preset is no longer in the Skills Manager catalog.")
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
            );
        return scroll().flex_1().child(body);
    };

    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::preset_header_tile())
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(preset.name.clone())
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    text(
                        preset
                            .description
                            .as_deref()
                            .filter(|d| !d.trim().is_empty())
                            .unwrap_or("No description")
                            .to_owned(),
                    )
                    .text_size(px(13.0))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(ui::pill_badge(
            "READ-ONLY · SKILLS MANAGER",
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ));

    body = body.child(header).child(read_only_skills_card(
        ui,
        catalog,
        &preset.name,
        Origin::SkillPreset(preset.name.clone()),
    ));

    scroll().flex_1().child(body)
}

pub(super) fn page(
    ui: &Ui,
    viewer: &Viewer,
    registry: Option<&agent_env::mcp::registry::Registry>,
) -> impl IntoElement + use<> {
    match &viewer.page {
        Page::Library => library_page(ui, viewer).into_element(),
        Page::Skill { name, origin } => {
            detail_page(ui, viewer, registry, name, origin).into_element()
        }
        Page::Preset(name) => preset_page(ui, viewer, name).into_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_skill(
        name: &str,
        desc: Option<&str>,
        presets: &[&str],
        tags: &[&str],
        deployed_to: &[&str],
    ) -> SkillInfo {
        SkillInfo {
            id: format!("id-{name}"),
            name: name.into(),
            description: desc.map(str::to_owned),
            path: PathBuf::from(format!("/tmp/{name}")),
            enabled: true,
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            source_type: Some("local".into()),
            source_ref: None,
            preset_ids: Vec::new(),
            presets: presets.iter().map(|p| (*p).to_owned()).collect(),
            deployed_to: deployed_to.iter().map(|a| (*a).to_owned()).collect(),
        }
    }

    #[test]
    fn filter_matches_scope_preset_tag_and_query() {
        let global_in_preset = sample_skill(
            "rust-best-practices",
            Some("Write idiomatic Rust"),
            &["Rust"],
            &["rust", "lint"],
            &["codex"],
        );
        let standalone = sample_skill(
            "de-slopify",
            Some("Polish public copy"),
            &[],
            &["writing"],
            &[],
        );

        let mut filter = Filter::default();
        assert!(filter.matches(&global_in_preset));
        assert!(filter.matches(&standalone));

        filter.scope = ScopeFilter::Global;
        assert!(filter.matches(&global_in_preset));
        assert!(!filter.matches(&standalone));

        filter.scope = ScopeFilter::InPresets;
        assert!(filter.matches(&global_in_preset));
        assert!(!filter.matches(&standalone));

        filter.scope = ScopeFilter::Standalone;
        assert!(!filter.matches(&global_in_preset));
        assert!(filter.matches(&standalone));

        filter.scope = ScopeFilter::All;
        filter.preset = Some("Rust".into());
        assert!(filter.matches(&global_in_preset));
        assert!(!filter.matches(&standalone));

        filter.preset = None;
        filter.tag = Some("writing".into());
        assert!(!filter.matches(&global_in_preset));
        assert!(filter.matches(&standalone));

        filter.tag = None;
        filter.query = "idiomatic".into();
        assert!(filter.matches(&global_in_preset));
        assert!(!filter.matches(&standalone));
    }
}
