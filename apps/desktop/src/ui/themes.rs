//! Runtime theme catalog, custom `theme.json` loader, and appearance persistence.

use std::path::Path;

use nsh_base::{DEFAULT_THEME, Theme};
use nsh_core::element::{Tokens, set_color_scheme, set_tokens};
use nsh_core::platform::Appearance;
use nsh_core::prelude::AdaptiveColor;
use nsh_core::storage::Storage;

const GRAPHITE_THEME_JSON: &str = include_str!("../../themes/graphite.json");
const NORD_THEME_JSON: &str = include_str!("../../themes/nord.json");

const STORAGE_THEME_ID: &str = "theme_id";
const STORAGE_CUSTOM_JSON: &str = "theme_custom_json";
const STORAGE_CUSTOM_NAME: &str = "theme_custom_name";
const STORAGE_APPEARANCE: &str = "appearance";

/// Built-in NSH `cssVars` themes shipped with the desktop app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemePreset {
    #[default]
    Default,
    Graphite,
    Nord,
}

impl ThemePreset {
    pub(crate) const ALL: [Self; 3] = [Self::Default, Self::Graphite, Self::Nord];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Graphite => "graphite",
            Self::Nord => "nord",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Graphite => "Graphite",
            Self::Nord => "Nord",
        }
    }

    pub(crate) fn json(self) -> &'static str {
        match self {
            Self::Default => DEFAULT_THEME,
            Self::Graphite => GRAPHITE_THEME_JSON,
            Self::Nord => NORD_THEME_JSON,
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            "default" => Some(Self::Default),
            "graphite" => Some(Self::Graphite),
            "nord" => Some(Self::Nord),
            _ => None,
        }
    }

    pub(crate) fn theme(self) -> Theme {
        match self {
            Self::Default => {
                let mut theme = Theme::default();
                theme.set_color("ring", theme.primary);
                theme.set_color("sidebar-ring", theme.primary);
                theme
            }
            Self::Graphite | Self::Nord => {
                Theme::from_json(self.json()).expect("bundled theme preset JSON must be valid")
            }
        }
    }

    pub(crate) fn tokens(self) -> Tokens {
        self.theme().into_tokens()
    }

    /// Primary color from the preset's own parsed theme, used for menu swatches.
    pub(crate) fn preview_primary(self) -> AdaptiveColor {
        self.theme().primary
    }
}

/// User-loaded custom shadcn/NSH `cssVars` theme JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CustomTheme {
    pub name: String,
    pub json: String,
}

impl CustomTheme {
    /// Validates and parses a user-supplied `theme.json` string.
    pub(crate) fn parse(json: &str, fallback_name: Option<&str>) -> Result<(Self, Tokens), String> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| format!("Invalid theme JSON: {e}"))?;
        if !value
            .get("cssVars")
            .is_some_and(serde_json::Value::is_object)
        {
            return Err(
                "Theme file must contain a top-level \"cssVars\" object (shadcn/NSH format)."
                    .to_owned(),
            );
        }
        let parsed = Theme::from_json(json).map_err(|e| format!("Invalid theme file: {e}"))?;
        let name = value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| fallback_name.map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("Custom")
            .to_owned();
        Ok((
            Self {
                name,
                json: json.to_owned(),
            },
            parsed.into_tokens(),
        ))
    }

    /// Reads and validates a `theme.json` file from disk.
    pub(crate) fn load_file(path: &Path) -> Result<(Self, Tokens), String> {
        let contents = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read theme file '{}': {e}", path.display()))?;
        let fallback = path.file_stem().and_then(|s| s.to_str());
        Self::parse(&contents, fallback)
    }

    pub(crate) fn preview_primary(&self) -> Option<AdaptiveColor> {
        Theme::from_json(&self.json).ok().map(|t| t.primary)
    }
}

/// Currently selected palette source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemeSelection {
    #[default]
    Default,
    Preset(ThemePreset),
    Custom,
}

impl ThemeSelection {
    pub(crate) fn as_preset(self) -> Option<ThemePreset> {
        match self {
            Self::Default => Some(ThemePreset::Default),
            Self::Preset(p) => Some(p),
            Self::Custom => None,
        }
    }

    pub(crate) fn storage_id(self) -> &'static str {
        match self {
            Self::Default => ThemePreset::Default.id(),
            Self::Preset(p) => p.id(),
            Self::Custom => "custom",
        }
    }
}

/// Persisted theme and appearance settings for the desktop app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemePreference {
    pub selection: ThemeSelection,
    pub custom: Option<CustomTheme>,
    pub appearance: Appearance,
}

impl Default for ThemePreference {
    fn default() -> Self {
        Self {
            selection: ThemeSelection::Preset(ThemePreset::Default),
            custom: None,
            appearance: Appearance::System,
        }
    }
}

impl ThemePreference {
    /// Restores the saved preference from NSH's persistent `Storage`.
    pub(crate) fn load() -> Self {
        let custom = Storage::get_item(STORAGE_CUSTOM_JSON).and_then(|json| {
            let stored_name = Storage::get_item(STORAGE_CUSTOM_NAME);
            CustomTheme::parse(&json, stored_name.as_deref())
                .ok()
                .map(|(theme, _)| theme)
        });
        let selection = match Storage::get_item(STORAGE_THEME_ID).as_deref() {
            Some("custom") if custom.is_some() => ThemeSelection::Custom,
            Some(id) => ThemeSelection::Preset(ThemePreset::from_id(id).unwrap_or_default()),
            None => ThemeSelection::Preset(ThemePreset::Default),
        };
        let appearance = Storage::get_item(STORAGE_APPEARANCE)
            .as_deref()
            .and_then(appearance_from_str)
            .unwrap_or(Appearance::System);
        Self {
            selection,
            custom,
            appearance,
        }
    }

    /// Saves the current preference to NSH's persistent `Storage`.
    pub(crate) fn save(&self) {
        let _ = Storage::set_item(STORAGE_THEME_ID, self.selection.storage_id());
        let _ = Storage::set_item(STORAGE_APPEARANCE, appearance_id(self.appearance));
        match &self.custom {
            Some(custom) => {
                let _ = Storage::set_item(STORAGE_CUSTOM_JSON, custom.json.clone());
                let _ = Storage::set_item(STORAGE_CUSTOM_NAME, custom.name.clone());
            }
            None => {
                Storage::remove_item(STORAGE_CUSTOM_JSON);
                Storage::remove_item(STORAGE_CUSTOM_NAME);
            }
        }
    }

    /// Resolves the active `Tokens` for the selected preset or custom theme.
    pub(crate) fn tokens(&self) -> Tokens {
        match self.selection {
            ThemeSelection::Default => ThemePreset::Default.tokens(),
            ThemeSelection::Preset(preset) => preset.tokens(),
            ThemeSelection::Custom => self
                .custom
                .as_ref()
                .and_then(|c| Theme::from_json(&c.json).ok().map(Theme::into_tokens))
                .unwrap_or_else(|| ThemePreset::Default.tokens()),
        }
    }

    /// Applies both design tokens and appearance to the live NSH engine.
    pub(crate) fn apply_runtime(&self) {
        set_tokens(self.tokens());
        set_color_scheme(self.appearance);
    }

    /// Returns whether `preset` is the active theme.
    pub(crate) fn is_preset_active(&self, preset: ThemePreset) -> bool {
        self.selection.as_preset() == Some(preset)
    }

    /// Returns whether the saved custom theme is active.
    pub(crate) fn is_custom_active(&self) -> bool {
        self.selection == ThemeSelection::Custom && self.custom.is_some()
    }

    /// Short display label for the active theme.
    pub(crate) fn theme_label(&self) -> &str {
        match self.selection {
            ThemeSelection::Default => ThemePreset::Default.label(),
            ThemeSelection::Preset(preset) => preset.label(),
            ThemeSelection::Custom => self.custom.as_ref().map_or("Custom", |c| c.name.as_str()),
        }
    }

    /// Short display label for the active appearance mode.
    pub(crate) fn appearance_label(&self) -> &'static str {
        appearance_label(self.appearance)
    }
}

pub(crate) const APPEARANCES: [Appearance; 3] =
    [Appearance::System, Appearance::Light, Appearance::Dark];

pub(crate) fn appearance_id(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::System => "system",
        Appearance::Light => "light",
        Appearance::Dark => "dark",
    }
}

pub(crate) fn appearance_label(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::System => "System",
        Appearance::Light => "Light",
        Appearance::Dark => "Dark",
    }
}

pub(crate) fn appearance_from_str(value: &str) -> Option<Appearance> {
    match value {
        "system" => Some(Appearance::System),
        "light" => Some(Appearance::Light),
        "dark" => Some(Appearance::Dark),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::prelude::px;

    #[test]
    fn all_builtin_theme_presets_parse_without_ignored_entries() {
        for preset in ThemePreset::ALL {
            let (parsed, ignored) = Theme::from_json_lenient(preset.json())
                .unwrap_or_else(|e| panic!("preset {} failed to parse: {e}", preset.id()));
            assert!(
                ignored.is_empty(),
                "preset {} had ignored entries: {ignored:?}",
                preset.id()
            );
            assert!(parsed.radius > px(0.0));
            assert_eq!(ThemePreset::from_id(preset.id()), Some(preset));
        }
        let default = ThemePreset::Default.theme();
        assert_eq!(default.ring, default.primary);
        assert_eq!(default.sidebar_ring, default.primary);
    }

    #[test]
    fn bundled_contrast_in_both_appearances() {
        use super::super::tokens::switch_off;
        use nsh_core::prelude::rgb;
        for preset in ThemePreset::ALL {
            let t = preset.theme();
            let warning = t
                .color("warning-foreground")
                .unwrap_or(AdaptiveColor::new(rgb(0x713f12), rgb(0xfde047)));
            let badge = t
                .color("warning-badge")
                .unwrap_or(AdaptiveColor::new(rgb(0xfef08a), rgb(0x3d3512)));
            let danger = t
                .color("destructive-foreground")
                .unwrap_or(t.primary_foreground);
            for (name, fg, bg, min) in [
                ("warning", warning, badge, 4.5),
                ("destructive", danger, t.destructive, 4.5),
                ("primary", t.primary_foreground, t.primary, 4.5),
                ("accent", t.primary, t.card, 4.5),
                ("focus", t.ring, t.background, 3.0),
                ("off", switch_off(), t.card, 3.0),
                ("on", t.primary, t.card, 3.0),
            ] {
                for (a, b) in [(fg.light, bg.light), (fg.dark, bg.dark)] {
                    let ratio = a.contrast_ratio(b);
                    assert!(ratio >= min, "{preset:?} {name} {ratio}");
                }
            }
        }
    }

    #[test]
    fn semantic_warning_and_danger_tokens_are_distinct_from_graphite_accent() {
        let graphite = ThemePreset::Graphite.theme();
        let warning_fg = graphite
            .color("warning-foreground")
            .expect("graphite warning-foreground");
        let warning_badge = graphite
            .color("warning-badge")
            .expect("graphite warning-badge");
        let danger_fg = graphite
            .color("danger-foreground")
            .expect("graphite danger-foreground");
        let danger_border = graphite
            .color("danger-border")
            .expect("graphite danger-border");

        assert_ne!(warning_fg.light, graphite.primary.light);
        assert_ne!(warning_fg.dark, graphite.primary.dark);
        assert_ne!(warning_badge.light, graphite.primary.light);
        assert_ne!(warning_badge.dark, graphite.primary.dark);
        assert_ne!(danger_fg.light, graphite.primary.light);
        assert_ne!(danger_fg.dark, graphite.primary.dark);
        assert_ne!(danger_fg, warning_fg);
        assert_ne!(danger_border, warning_fg);
    }

    #[test]
    fn builtin_theme_presets_have_distinct_palettes() {
        let default = ThemePreset::Default.theme();
        let graphite = ThemePreset::Graphite.theme();
        let nord = ThemePreset::Nord.theme();
        assert_ne!(default.primary, graphite.primary);
        assert_ne!(default.primary, nord.primary);
        assert_ne!(graphite.sidebar, nord.sidebar);
    }

    #[test]
    fn custom_theme_parser_validates_css_vars_and_resolves_name() {
        let err = CustomTheme::parse(r#"{"name":"bad"}"#, None).unwrap_err();
        assert!(err.contains("cssVars"));

        let err = CustomTheme::parse("not json", None).unwrap_err();
        assert!(err.contains("Invalid theme JSON"));

        // Minimal standard shadcn theme (no custom agent-env keys) loads cleanly.
        let minimal = r##"{
            "name": "Catppuccin",
            "cssVars": {
                "light": { "primary": "#8839ef", "background": "#eff1f5" },
                "dark": { "primary": "#cba6f7", "background": "#1e1e2e" }
            }
        }"##;
        let (custom, tokens) = CustomTheme::parse(minimal, Some("fallback")).unwrap();
        assert_eq!(custom.name, "Catppuccin");
        assert!(tokens.color("primary").is_some());
        assert!(tokens.color("background").is_some());

        // Falls back to file stem when JSON omits "name".
        let unnamed = r##"{"cssVars":{"light":{"primary":"#2563eb"}}}"##;
        let (custom, _) = CustomTheme::parse(unnamed, Some("ocean-theme")).unwrap();
        assert_eq!(custom.name, "ocean-theme");
    }

    #[test]
    fn theme_preference_resolves_selected_tokens_and_labels() {
        let mut pref = ThemePreference::default();
        assert_eq!(pref.theme_label(), "Default");
        assert_eq!(pref.appearance_label(), "System");
        assert!(pref.is_preset_active(ThemePreset::Default));

        pref.selection = ThemeSelection::Preset(ThemePreset::Nord);
        assert_eq!(pref.theme_label(), "Nord");
        assert!(pref.is_preset_active(ThemePreset::Nord));
        assert_eq!(
            pref.tokens().color("primary"),
            ThemePreset::Nord.tokens().color("primary")
        );

        let (custom, expected_tokens) = CustomTheme::parse(
            r##"{"name":"Rose","cssVars":{"light":{"primary":"#e11d48"},"dark":{"primary":"#fb7185"}}}"##,
            None,
        )
        .unwrap();
        pref.custom = Some(custom);
        pref.selection = ThemeSelection::Custom;
        assert!(pref.is_custom_active());
        assert_eq!(pref.theme_label(), "Rose");
        assert_eq!(
            pref.tokens().color("primary"),
            expected_tokens.color("primary")
        );
    }

    #[test]
    fn appearance_round_trips_through_storage_keys() {
        for appearance in APPEARANCES {
            assert_eq!(
                appearance_from_str(appearance_id(appearance)),
                Some(appearance)
            );
        }
        assert_eq!(appearance_from_str("unknown"), None);
    }
}
