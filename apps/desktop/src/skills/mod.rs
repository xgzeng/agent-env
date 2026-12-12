//! Browse-only central Skills Manager catalog, skill details, and skill preset views.

mod detail;
mod library;

use agent_env::mcp::registry::Registry;
use agent_env::skills_manager::{Catalog, SkillInfo, load_catalog};
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::{Destination, Ui, ui};

pub(crate) use detail::read_only_skills_card;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ScopeFilter {
    #[default]
    All,
    Global,
    InPresets,
    Standalone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub query: String,
    pub scope: ScopeFilter,
    pub preset: Option<String>,
    pub tag: Option<String>,
}

impl Filter {
    pub(crate) fn matches(&self, skill: &SkillInfo) -> bool {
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
pub(crate) enum Origin {
    Library,
    SkillPreset(String),
    McpPreset(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Library,
    Skill { name: String, origin: Origin },
    Preset(String),
}

pub(crate) struct Viewer {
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

pub(super) fn navigate(ui: &Ui, page: Page) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || ui.edit(|w| w.request(Destination::Skills(page.clone())))
}

pub(super) fn refresh_button(ui: &Ui) -> impl IntoElement + use<> {
    let refresh_ui = ui.clone();
    ui::secondary_button("Refresh", move || {
        refresh_ui.edit(|w| {
            w.skills.reload();
            if !w.registry.dirty() {
                w.registry.reload();
            }
        })
    })
}

pub(super) fn unavailable_card(ui: &Ui, error: &str) -> impl IntoElement + use<> {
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

pub(super) fn non_empty_description(description: Option<&str>) -> String {
    description
        .filter(|d| !d.trim().is_empty())
        .unwrap_or("No description")
        .to_owned()
}

pub(super) fn readonly_page_header(
    tile: impl IntoElement,
    title: String,
    description: Option<&str>,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(tile)
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(title)
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    text(non_empty_description(description))
                        .text_size(px(13.0))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(ui::pill_badge(
            "READ-ONLY · SKILLS MANAGER",
            ui::MUTED_TILE_SURFACE,
            ui::MUTED_TILE_FOREGROUND,
        ))
}

pub(crate) fn page(
    ui: &Ui,
    viewer: &Viewer,
    registry: Option<&Registry>,
) -> impl IntoElement + use<> {
    match &viewer.page {
        Page::Library => library::library_page(ui, viewer).into_element(),
        Page::Skill { name, origin } => {
            detail::detail_page(ui, viewer, registry, name, origin).into_element()
        }
        Page::Preset(name) => detail::preset_page(ui, viewer, name).into_element(),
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
