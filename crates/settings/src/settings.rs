use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use ::core::slice;
use floem::{peniko::Color, prelude::palette::css};
use itertools::Itertools;
use language::directory::Directory;
use lsp_types::{CompletionItemKind, SymbolKind};
use once_cell::sync::Lazy;
use parking_lot::RwLock;
use proxy::plugin::wasi::find_all_volts;
use rpc::plugin::VoltID;
use serde::Deserialize;
use strum::VariantNames;
use tracing::error;

use self::{
    color::LapceColor,
    color_theme::{ColorThemeConfig, ThemeColor, ThemeColorPreference},
    core::CoreConfig,
    editor::{EditorConfig, SCALE_OR_SIZE_LIMIT, WrapStyle},
    icon::LapceIcons,
    icon_theme::IconThemeConfig,
    svg::SvgStore,
    terminal::TerminalConfig,
    ui::UIConfig,
};
use app_types::workspace::LapceWorkspace;

pub mod agent;
pub mod bridge;
pub mod color;
pub mod color_theme;
pub mod core;
pub mod editor;
pub use app_types::icon;
pub mod icon_theme;
pub mod svg;
pub mod terminal;
pub mod ui;
pub mod watcher;

pub const LOGO: &str = include_str!("../../../extra/images/logo.svg");
const DEFAULT_SETTINGS: &str = include_str!("../../../defaults/settings.toml");
const DEFAULT_LIGHT_THEME: &str = include_str!("../../../defaults/light-theme.toml");
const DEFAULT_DARK_THEME: &str = include_str!("../../../defaults/dark-theme.toml");
const DEFAULT_ONE_DARK_THEME: &str =
    include_str!("../../../defaults/one-dark-theme.toml");
const DEFAULT_ICON_THEME: &str = include_str!("../../../defaults/icon-theme.toml");

static DEFAULT_CONFIG: Lazy<config::Config> = Lazy::new(LapceConfig::default_config);
static DEFAULT_LAPCE_CONFIG: Lazy<LapceConfig> =
    Lazy::new(LapceConfig::default_lapce_config);

static DEFAULT_DARK_THEME_CONFIG: Lazy<config::Config> = Lazy::new(|| {
    config::Config::builder()
        .add_source(config::File::from_str(
            DEFAULT_DARK_THEME,
            config::FileFormat::Toml,
        ))
        .build()
        .unwrap()
});

/// The default theme is the dark theme.
static DEFAULT_DARK_THEME_COLOR_CONFIG: Lazy<ColorThemeConfig> = Lazy::new(|| {
    let (_, theme) =
        LapceConfig::load_color_theme_from_str(DEFAULT_DARK_THEME).unwrap();
    theme.get::<ColorThemeConfig>("color-theme")
    .expect("Failed to load default dark theme. This is likely due to a missing or misnamed field in dark-theme.toml")
});

static DEFAULT_ICON_THEME_CONFIG: Lazy<config::Config> = Lazy::new(|| {
    config::Config::builder()
        .add_source(config::File::from_str(
            DEFAULT_ICON_THEME,
            config::FileFormat::Toml,
        ))
        .build()
        .unwrap()
});
static DEFAULT_ICON_THEME_ICON_CONFIG: Lazy<IconThemeConfig> = Lazy::new(|| {
    DEFAULT_ICON_THEME_CONFIG.get::<IconThemeConfig>("icon-theme")
    .expect("Failed to load default icon theme. This is likely due to a missing or misnamed field in icon-theme.toml")
});

/// Used for creating a `DropdownData` for a setting
#[derive(Debug, Clone)]
pub struct DropdownInfo {
    /// The currently selected item.
    pub active_index: usize,
    pub items: im::Vector<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub struct LapceConfig {
    #[serde(skip)]
    pub id: u64,
    pub core: CoreConfig,
    pub ui: UIConfig,
    pub editor: EditorConfig,
    pub terminal: TerminalConfig,
    /// The Agent panel's settings.
    pub agent: agent::AgentConfig,
    /// The program that does what Aigent cannot do in Rust.
    pub bridge: bridge::BridgeConfig,
    #[serde(default)]
    pub color_theme: ColorThemeConfig,
    #[serde(default)]
    pub icon_theme: IconThemeConfig,
    #[serde(flatten)]
    pub plugins: HashMap<String, HashMap<String, serde_json::Value>>,
    #[serde(skip)]
    pub color: ThemeColor,
    #[serde(skip)]
    pub available_color_themes: HashMap<String, (String, config::Config)>,
    #[serde(skip)]
    pub available_icon_themes:
        HashMap<String, (String, config::Config, Option<PathBuf>)>,
    // #[serde(skip)]
    // tab_layout_info: Arc<RwLock<HashMap<(FontFamily, usize), f64>>>,
    #[serde(skip)]
    svg_store: Arc<RwLock<SvgStore>>,
    /// A list of the themes that are available. This is primarily for populating
    /// the theme picker, and serves as a cache.
    #[serde(skip)]
    color_theme_list: im::Vector<String>,
    #[serde(skip)]
    icon_theme_list: im::Vector<String>,
    /// The couple names for the wrap style
    #[serde(skip)]
    wrap_style_list: im::Vector<String>,
}

impl LapceConfig {
    pub fn load(
        workspace: &LapceWorkspace,
        disabled_volts: &[VoltID],
        extra_plugin_paths: &[PathBuf],
    ) -> Self {
        let config = Self::merge_config(workspace, None, None);
        let mut lapce_config: LapceConfig = match config.try_deserialize() {
            Ok(config) => config,
            Err(error) => {
                tracing::warn!(
                    "the settings are not understood, the defaults are used: {error}"
                );
                DEFAULT_LAPCE_CONFIG.clone()
            }
        };

        lapce_config.available_color_themes =
            Self::load_color_themes(disabled_volts, extra_plugin_paths);
        lapce_config.available_icon_themes =
            Self::load_icon_themes(disabled_volts, extra_plugin_paths);
        lapce_config.resolve_theme(workspace);

        lapce_config.color_theme_list = lapce_config
            .available_color_themes
            .values()
            .map(|(name, _)| name.clone())
            .sorted()
            .collect();
        lapce_config.color_theme_list.sort();

        lapce_config.icon_theme_list = lapce_config
            .available_icon_themes
            .values()
            .map(|(name, _, _)| name.clone())
            .sorted()
            .collect();
        lapce_config.icon_theme_list.sort();

        lapce_config.wrap_style_list = im::vector![
            WrapStyle::None.to_string(),
            WrapStyle::EditorWidth.to_string(),
            // TODO: WrapStyle::WrapColumn.to_string(),
            WrapStyle::WrapWidth.to_string()
        ];

        lapce_config.terminal.get_indexed_colors();

        lapce_config
    }

    fn merge_config(
        workspace: &LapceWorkspace,
        color_theme_config: Option<config::Config>,
        icon_theme_config: Option<config::Config>,
    ) -> config::Config {
        let mut config = DEFAULT_CONFIG.clone();

        if let Some(theme) = color_theme_config {
            // TODO: use different color theme basis if the theme declares its color preference
            // differently
            config = config::Config::builder()
                .add_source(config.clone())
                .add_source(DEFAULT_DARK_THEME_CONFIG.clone())
                .add_source(theme)
                .build()
                .unwrap_or_else(|err| {
                    tracing::warn!(
                        "the colour theme could not be added to the settings and is \
                         left out: {err}"
                    );
                    config.clone()
                });
        }

        if let Some(theme) = icon_theme_config {
            config = config::Config::builder()
                .add_source(config.clone())
                .add_source(theme)
                .build()
                .unwrap_or_else(|err| {
                    tracing::warn!(
                        "the icon theme could not be added to the settings and is \
                         left out: {err}"
                    );
                    config.clone()
                });
        }

        if let Some(path) = Self::settings_file() {
            config = Self::add_settings_file(config, &path);
        }

        if let Some(path) = workspace.path.as_ref() {
            let path = path.join("./.lapce/settings.toml");
            config = Self::add_settings_file(config, &path);
        }

        config
    }

    /// `config` with the settings of the file at `path` over it, if there is one.
    fn add_settings_file(config: config::Config, path: &Path) -> config::Config {
        config::Config::builder()
            .add_source(config.clone())
            .add_source(config::File::from(path).required(false))
            .build()
            .unwrap_or_else(|err| {
                tracing::warn!(
                    "the settings in {path:?} could not be read and are left out: {}",
                    toml_error(&err)
                );
                config
            })
    }

    fn update_id(&mut self) {
        self.id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            // A clock before 1970: every id is the same then.
            .unwrap_or(0);
    }

    fn default_config() -> config::Config {
        config::Config::builder()
            .add_source(config::File::from_str(
                DEFAULT_SETTINGS,
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
    }

    fn default_lapce_config() -> LapceConfig {
        let mut default_lapce_config: LapceConfig =
            DEFAULT_CONFIG.clone().try_deserialize().expect("Failed to deserialize default config, this likely indicates a missing or misnamed field in settings.toml");
        default_lapce_config.color_theme = DEFAULT_DARK_THEME_COLOR_CONFIG.clone();
        default_lapce_config.icon_theme = DEFAULT_ICON_THEME_ICON_CONFIG.clone();
        default_lapce_config.resolve_colors(None);
        default_lapce_config
    }

    fn resolve_theme(&mut self, workspace: &LapceWorkspace) {
        let default_lapce_config = DEFAULT_LAPCE_CONFIG.clone();
        self.rename_lapce_themes();

        let color_theme_config = self
            .available_color_themes
            .get(&self.core.color_theme.to_lowercase())
            .map(|(_, config)| config)
            .unwrap_or(&DEFAULT_DARK_THEME_CONFIG);

        let icon_theme_config = self
            .available_icon_themes
            .get(&self.core.icon_theme.to_lowercase())
            .map(|(_, config, _)| config)
            .unwrap_or(&DEFAULT_ICON_THEME_CONFIG);

        let icon_theme_path = self
            .available_icon_themes
            .get(&self.core.icon_theme.to_lowercase())
            .map(|(_, _, path)| path.clone().unwrap_or_default());

        match Self::merge_config(
            workspace,
            Some(color_theme_config.clone()),
            Some(icon_theme_config.clone()),
        )
        .try_deserialize::<LapceConfig>()
        {
            Ok(new) => {
                self.core = new.core;
                self.rename_lapce_themes();
                self.ui = new.ui;
                self.editor = new.editor;
                self.terminal = new.terminal;
                self.terminal.get_indexed_colors();
                self.agent = new.agent;
                self.bridge = new.bridge;

                self.color_theme = new.color_theme;
                self.icon_theme = new.icon_theme;
                if let Some(path) = icon_theme_path {
                    self.icon_theme.path = path;
                }
                self.plugins = new.plugins;
            }
            Err(err) => tracing::warn!(
                "the settings with the themes {:?} and {:?} are not understood and \
                 the ones before them stay: {err}",
                self.core.color_theme,
                self.core.icon_theme
            ),
        }
        self.resolve_colors(Some(&default_lapce_config));
        self.update_id();
    }

    /// Settings written by Lapce name its themes, which have Aigent's name now. A theme of a
    /// plugin or a person that has the old name keeps it.
    fn rename_lapce_themes(&mut self) {
        fn rename(name: &mut String, is_there: impl Fn(&str) -> bool) {
            let old = name.to_lowercase();
            if let Some(rest) = old.strip_prefix("lapce ")
                && !is_there(&old)
                && is_there(&format!("aigent {rest}"))
            {
                *name = format!("Aigent {}", &name["lapce ".len()..]);
            }
        }
        rename(&mut self.core.color_theme, |name| {
            self.available_color_themes.contains_key(name)
        });
        rename(&mut self.core.icon_theme, |name| {
            self.available_icon_themes.contains_key(name)
        });
    }

    fn load_color_themes(
        disabled_volts: &[VoltID],
        extra_plugin_paths: &[PathBuf],
    ) -> HashMap<String, (String, config::Config)> {
        let mut themes = Self::load_local_themes().unwrap_or_default();

        for (key, theme) in
            Self::load_plugin_color_themes(disabled_volts, extra_plugin_paths)
        {
            themes.insert(key, theme);
        }

        let (name, theme) =
            Self::load_color_theme_from_str(DEFAULT_LIGHT_THEME).unwrap();
        themes.insert(name.to_lowercase(), (name, theme));
        let (name, theme) =
            Self::load_color_theme_from_str(DEFAULT_DARK_THEME).unwrap();
        themes.insert(name.to_lowercase(), (name, theme));
        let (name, theme) =
            Self::load_color_theme_from_str(DEFAULT_ONE_DARK_THEME).unwrap();
        themes.insert(name.to_lowercase(), (name, theme));

        themes
    }

    pub fn default_color_theme(&self) -> &ColorThemeConfig {
        &DEFAULT_DARK_THEME_COLOR_CONFIG
    }

    /// Set the active color theme.
    /// Note that this does not save the config.
    pub fn set_color_theme(&mut self, workspace: &LapceWorkspace, theme: &str) {
        self.core.color_theme = theme.to_string();
        self.resolve_theme(workspace);
    }

    /// Set the active icon theme.  
    /// Note that this does not save the config.
    pub fn set_icon_theme(&mut self, workspace: &LapceWorkspace, theme: &str) {
        self.core.icon_theme = theme.to_string();
        self.resolve_theme(workspace);
    }

    /// Get the color by the name from the current theme if it exists
    /// Otherwise, get the color from the base them
    /// # Panics
    /// If the color was not able to be found in either theme, which may be indicative that
    /// it is misspelled or needs to be added to the base-theme.
    pub fn color(&self, name: &str) -> Color {
        match self.color.ui.get(name) {
            Some(c) => *c,
            None => {
                error!("Failed to find key: {name}");
                css::HOT_PINK
            }
        }
    }

    /// Retrieve a color value whose key starts with "style."
    pub fn style_color(&self, name: &str) -> Option<Color> {
        self.color.syntax.get(name).copied()
    }

    pub fn completion_color(
        &self,
        kind: Option<CompletionItemKind>,
    ) -> Option<Color> {
        let kind = kind?;
        let theme_str = match kind {
            CompletionItemKind::METHOD => "method",
            CompletionItemKind::FUNCTION => "method",
            CompletionItemKind::ENUM => "enum",
            CompletionItemKind::ENUM_MEMBER => "enum-member",
            CompletionItemKind::CLASS => "class",
            CompletionItemKind::VARIABLE => "field",
            CompletionItemKind::STRUCT => "structure",
            CompletionItemKind::KEYWORD => "keyword",
            CompletionItemKind::CONSTANT => "constant",
            CompletionItemKind::PROPERTY => "property",
            CompletionItemKind::FIELD => "field",
            CompletionItemKind::INTERFACE => "interface",
            CompletionItemKind::SNIPPET => "snippet",
            CompletionItemKind::MODULE => "builtinType",
            _ => "string",
        };

        self.style_color(theme_str)
    }

    fn resolve_colors(&mut self, default_config: Option<&LapceConfig>) {
        self.color.base = self
            .color_theme
            .base
            .resolve(default_config.map(|c| &c.color_theme.base));
        self.color.ui = self
            .color_theme
            .resolve_ui_color(&self.color.base, default_config.map(|c| &c.color.ui));
        self.color.syntax = self.color_theme.resolve_syntax_color(
            &self.color.base,
            default_config.map(|c| &c.color.syntax),
        );

        let fg = self.color(LapceColor::EDITOR_FOREGROUND).to_rgba8();
        let bg = self.color(LapceColor::EDITOR_BACKGROUND).to_rgba8();
        let is_light = fg.r as u32 + fg.g as u32 + fg.b as u32
            > bg.r as u32 + bg.g as u32 + bg.b as u32;
        let high_contrast = self.color_theme.high_contrast.unwrap_or(false);
        self.color.color_preference = match (is_light, high_contrast) {
            (true, true) => ThemeColorPreference::HighContrastLight,
            (false, true) => ThemeColorPreference::HighContrastDark,
            (true, false) => ThemeColorPreference::Light,
            (false, false) => ThemeColorPreference::Dark,
        };
    }

    fn load_local_themes() -> Option<HashMap<String, (String, config::Config)>> {
        let themes_folder = Directory::themes_directory()?;
        let entries = match std::fs::read_dir(&themes_folder) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!(
                    "the themes folder {themes_folder:?} could not be read: {err}"
                );
                return None;
            }
        };
        let themes: HashMap<String, (String, config::Config)> = entries
            .filter_map(|entry| match entry {
                Ok(entry) => Self::load_color_theme(&entry.path()),
                Err(err) => {
                    tracing::warn!(
                        "a file of the themes folder {themes_folder:?} could not be \
                         read: {err}"
                    );
                    None
                }
            })
            .collect();
        Some(themes)
    }

    fn load_color_theme(path: &Path) -> Option<(String, (String, config::Config))> {
        if !path.is_file() {
            return None;
        }
        let (name, config) = read_theme(path, "color-theme")?;
        Some((name.to_lowercase(), (name, config)))
    }

    /// Load the given theme by its contents.  
    /// Returns `(name, theme fields)`
    fn load_color_theme_from_str(
        s: &str,
    ) -> Result<(String, config::Config), config::ConfigError> {
        let config = config::Config::builder()
            .add_source(config::File::from_str(s, config::FileFormat::Toml))
            .build()?;
        named_theme(config, "color-theme")
    }

    fn load_icon_themes(
        disabled_volts: &[VoltID],
        extra_plugin_paths: &[PathBuf],
    ) -> HashMap<String, (String, config::Config, Option<PathBuf>)> {
        let mut themes = HashMap::new();

        for (key, (name, theme, path)) in
            Self::load_plugin_icon_themes(disabled_volts, extra_plugin_paths)
        {
            themes.insert(key, (name, theme, Some(path)));
        }

        let (name, theme) =
            Self::load_icon_theme_from_str(DEFAULT_ICON_THEME).unwrap();
        themes.insert(name.to_lowercase(), (name, theme, None));

        themes
    }

    fn load_icon_theme_from_str(
        s: &str,
    ) -> Result<(String, config::Config), config::ConfigError> {
        let config = config::Config::builder()
            .add_source(config::File::from_str(s, config::FileFormat::Toml))
            .build()?;
        named_theme(config, "icon-theme")
    }

    fn load_plugin_color_themes(
        disabled_volts: &[VoltID],
        extra_plugin_paths: &[PathBuf],
    ) -> HashMap<String, (String, config::Config)> {
        let mut themes: HashMap<String, (String, config::Config)> = HashMap::new();
        for meta in find_all_volts(extra_plugin_paths) {
            if disabled_volts.contains(&meta.id()) {
                continue;
            }
            if let Some(plugin_themes) = meta.color_themes.as_ref() {
                for theme_path in plugin_themes {
                    if let Some((key, theme)) =
                        Self::load_color_theme(&PathBuf::from(theme_path))
                    {
                        themes.insert(key, theme);
                    }
                }
            }
        }
        themes
    }

    fn load_plugin_icon_themes(
        disabled_volts: &[VoltID],
        extra_plugin_paths: &[PathBuf],
    ) -> HashMap<String, (String, config::Config, PathBuf)> {
        let mut themes: HashMap<String, (String, config::Config, PathBuf)> =
            HashMap::new();
        for meta in find_all_volts(extra_plugin_paths) {
            if disabled_volts.contains(&meta.id()) {
                continue;
            }
            if let Some(plugin_themes) = meta.icon_themes.as_ref() {
                for theme_path in plugin_themes {
                    if let Some((key, theme)) =
                        Self::load_icon_theme(&PathBuf::from(theme_path))
                    {
                        themes.insert(key, theme);
                    }
                }
            }
        }
        themes
    }

    fn load_icon_theme(
        path: &Path,
    ) -> Option<(String, (String, config::Config, PathBuf))> {
        if !path.is_file() {
            return None;
        }
        let (name, config) = read_theme(path, "icon-theme")?;
        Some((
            name.to_lowercase(),
            (name, config, path.parent().unwrap().to_path_buf()),
        ))
    }

    pub fn export_theme(&self) -> String {
        let mut table = toml::value::Table::new();
        let mut theme = self.color_theme.clone();
        theme.name = "".to_string();
        table.insert(
            "color-theme".to_string(),
            toml::Value::try_from(&theme).unwrap(),
        );
        table.insert("ui".to_string(), toml::Value::try_from(&self.ui).unwrap());
        let value = toml::Value::Table(table);
        toml::to_string_pretty(&value).unwrap()
    }

    pub fn settings_file() -> Option<PathBuf> {
        let path = Directory::config_directory()?.join("settings.toml");

        if !path.exists()
            && let Err(err) = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
        {
            tracing::warn!("the file {path:?} could not be created: {err}");
        }

        Some(path)
    }

    pub fn keymaps_file() -> Option<PathBuf> {
        let path = Directory::config_directory()?.join("keymaps.toml");

        if !path.exists()
            && let Err(err) = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
        {
            tracing::warn!("the file {path:?} could not be created: {err}");
        }

        Some(path)
    }

    pub fn ui_svg(&self, icon: &'static str) -> String {
        let svg = self.icon_theme.ui.get(icon).and_then(|path| {
            let path = self.icon_theme.path.join(path);
            self.svg_store.write().get_svg_on_disk(&path)
        });

        svg.unwrap_or_else(|| {
            let name = DEFAULT_ICON_THEME_ICON_CONFIG.ui.get(icon).unwrap();
            self.svg_store.write().get_default_svg(name)
        })
    }

    pub fn files_svg(&self, paths: &[&Path]) -> (String, Option<Color>) {
        let svg = self
            .icon_theme
            .resolve_path_to_icon(paths)
            .and_then(|p| self.svg_store.write().get_svg_on_disk(&p));

        if let Some(svg) = svg {
            let color = if self.icon_theme.use_editor_color.unwrap_or(false) {
                Some(self.color(LapceColor::LAPCE_ICON_ACTIVE))
            } else {
                None
            };
            (svg, color)
        } else {
            (
                self.ui_svg(LapceIcons::FILE),
                Some(self.color(LapceColor::LAPCE_ICON_ACTIVE)),
            )
        }
    }

    pub fn file_svg(&self, path: &Path) -> (String, Option<Color>) {
        self.files_svg(slice::from_ref(&path))
    }

    pub fn symbol_svg(&self, kind: &SymbolKind) -> Option<String> {
        let kind_str = match *kind {
            SymbolKind::ARRAY => LapceIcons::SYMBOL_KIND_ARRAY,
            SymbolKind::BOOLEAN => LapceIcons::SYMBOL_KIND_BOOLEAN,
            SymbolKind::CLASS => LapceIcons::SYMBOL_KIND_CLASS,
            SymbolKind::CONSTANT => LapceIcons::SYMBOL_KIND_CONSTANT,
            SymbolKind::ENUM_MEMBER => LapceIcons::SYMBOL_KIND_ENUM_MEMBER,
            SymbolKind::ENUM => LapceIcons::SYMBOL_KIND_ENUM,
            SymbolKind::EVENT => LapceIcons::SYMBOL_KIND_EVENT,
            SymbolKind::FIELD => LapceIcons::SYMBOL_KIND_FIELD,
            SymbolKind::FILE => LapceIcons::SYMBOL_KIND_FILE,
            SymbolKind::INTERFACE => LapceIcons::SYMBOL_KIND_INTERFACE,
            SymbolKind::KEY => LapceIcons::SYMBOL_KIND_KEY,
            SymbolKind::FUNCTION => LapceIcons::SYMBOL_KIND_FUNCTION,
            SymbolKind::METHOD => LapceIcons::SYMBOL_KIND_METHOD,
            SymbolKind::OBJECT => LapceIcons::SYMBOL_KIND_OBJECT,
            SymbolKind::NAMESPACE => LapceIcons::SYMBOL_KIND_NAMESPACE,
            SymbolKind::NUMBER => LapceIcons::SYMBOL_KIND_NUMBER,
            SymbolKind::OPERATOR => LapceIcons::SYMBOL_KIND_OPERATOR,
            SymbolKind::TYPE_PARAMETER => LapceIcons::SYMBOL_KIND_TYPE_PARAMETER,
            SymbolKind::PROPERTY => LapceIcons::SYMBOL_KIND_PROPERTY,
            SymbolKind::STRING => LapceIcons::SYMBOL_KIND_STRING,
            SymbolKind::STRUCT => LapceIcons::SYMBOL_KIND_STRUCT,
            SymbolKind::VARIABLE => LapceIcons::SYMBOL_KIND_VARIABLE,
            _ => return None,
        };

        Some(self.ui_svg(kind_str))
    }

    pub fn symbol_color(&self, kind: &SymbolKind) -> Option<Color> {
        let theme_str = match *kind {
            SymbolKind::METHOD => "method",
            SymbolKind::FUNCTION => "method",
            SymbolKind::ENUM => "enum",
            SymbolKind::ENUM_MEMBER => "enum-member",
            SymbolKind::CLASS => "class",
            SymbolKind::VARIABLE => "field",
            SymbolKind::STRUCT => "structure",
            SymbolKind::CONSTANT => "constant",
            SymbolKind::PROPERTY => "property",
            SymbolKind::FIELD => "field",
            SymbolKind::INTERFACE => "interface",
            SymbolKind::ARRAY => "",
            SymbolKind::BOOLEAN => "",
            SymbolKind::EVENT => "",
            SymbolKind::FILE => "",
            SymbolKind::KEY => "",
            SymbolKind::OBJECT => "",
            SymbolKind::NAMESPACE => "",
            SymbolKind::NUMBER => "number",
            SymbolKind::OPERATOR => "",
            SymbolKind::TYPE_PARAMETER => "",
            SymbolKind::STRING => "string",
            _ => return None,
        };

        self.style_color(theme_str)
    }

    pub fn logo_svg(&self) -> String {
        self.svg_store.read().logo_svg()
    }

    /// List of the color themes that are available by their display names.
    pub fn color_theme_list(&self) -> im::Vector<String> {
        self.color_theme_list.clone()
    }

    /// List of the icon themes that are available by their display names.
    pub fn icon_theme_list(&self) -> im::Vector<String> {
        self.icon_theme_list.clone()
    }

    pub fn terminal_font_family(&self) -> &str {
        if self.terminal.font_family.is_empty() {
            self.editor.font_family.as_str()
        } else {
            self.terminal.font_family.as_str()
        }
    }

    pub fn terminal_font_size(&self) -> usize {
        if self.terminal.font_size > 0 {
            self.terminal.font_size
        } else {
            self.editor.font_size()
        }
    }

    pub fn terminal_line_height(&self) -> usize {
        let font_size = self.terminal_font_size();

        if self.terminal.line_height > 0.0 {
            let line_height = if self.terminal.line_height < SCALE_OR_SIZE_LIMIT {
                self.terminal.line_height * font_size as f64
            } else {
                self.terminal.line_height
            };

            // Prevent overlapping lines
            (line_height.round() as usize).max(font_size)
        } else {
            self.editor.line_height()
        }
    }

    pub fn terminal_get_color(
        &self,
        color: &alacritty_terminal::vte::ansi::Color,
        colors: &alacritty_terminal::term::color::Colors,
    ) -> Color {
        match color {
            alacritty_terminal::vte::ansi::Color::Named(color) => {
                self.terminal_get_named_color(color)
            }
            alacritty_terminal::vte::ansi::Color::Spec(rgb) => {
                Color::from_rgb8(rgb.r, rgb.g, rgb.b)
            }
            alacritty_terminal::vte::ansi::Color::Indexed(index) => {
                if let Some(rgb) = colors[*index as usize] {
                    return Color::from_rgb8(rgb.r, rgb.g, rgb.b);
                }
                const NAMED_COLORS: [alacritty_terminal::vte::ansi::NamedColor; 16] = [
                    alacritty_terminal::vte::ansi::NamedColor::Black,
                    alacritty_terminal::vte::ansi::NamedColor::Red,
                    alacritty_terminal::vte::ansi::NamedColor::Green,
                    alacritty_terminal::vte::ansi::NamedColor::Yellow,
                    alacritty_terminal::vte::ansi::NamedColor::Blue,
                    alacritty_terminal::vte::ansi::NamedColor::Magenta,
                    alacritty_terminal::vte::ansi::NamedColor::Cyan,
                    alacritty_terminal::vte::ansi::NamedColor::White,
                    alacritty_terminal::vte::ansi::NamedColor::BrightBlack,
                    alacritty_terminal::vte::ansi::NamedColor::BrightRed,
                    alacritty_terminal::vte::ansi::NamedColor::BrightGreen,
                    alacritty_terminal::vte::ansi::NamedColor::BrightYellow,
                    alacritty_terminal::vte::ansi::NamedColor::BrightBlue,
                    alacritty_terminal::vte::ansi::NamedColor::BrightMagenta,
                    alacritty_terminal::vte::ansi::NamedColor::BrightCyan,
                    alacritty_terminal::vte::ansi::NamedColor::BrightWhite,
                ];
                if (*index as usize) < NAMED_COLORS.len() {
                    self.terminal_get_named_color(&NAMED_COLORS[*index as usize])
                } else {
                    self.terminal.indexed_colors.get(index).cloned().unwrap()
                }
            }
        }
    }

    fn terminal_get_named_color(
        &self,
        color: &alacritty_terminal::vte::ansi::NamedColor,
    ) -> Color {
        let (color, alpha) = match color {
            alacritty_terminal::vte::ansi::NamedColor::Cursor => {
                (LapceColor::TERMINAL_CURSOR, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Foreground => {
                (LapceColor::TERMINAL_FOREGROUND, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Background => {
                (LapceColor::TERMINAL_BACKGROUND, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Blue => {
                (LapceColor::TERMINAL_BLUE, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Green => {
                (LapceColor::TERMINAL_GREEN, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Yellow => {
                (LapceColor::TERMINAL_YELLOW, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Red => {
                (LapceColor::TERMINAL_RED, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::White => {
                (LapceColor::TERMINAL_WHITE, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Black => {
                (LapceColor::TERMINAL_BLACK, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Cyan => {
                (LapceColor::TERMINAL_CYAN, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::Magenta => {
                (LapceColor::TERMINAL_MAGENTA, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightBlue => {
                (LapceColor::TERMINAL_BRIGHT_BLUE, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightGreen => {
                (LapceColor::TERMINAL_BRIGHT_GREEN, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightYellow => {
                (LapceColor::TERMINAL_BRIGHT_YELLOW, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightRed => {
                (LapceColor::TERMINAL_BRIGHT_RED, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightWhite => {
                (LapceColor::TERMINAL_BRIGHT_WHITE, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightBlack => {
                (LapceColor::TERMINAL_BRIGHT_BLACK, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightCyan => {
                (LapceColor::TERMINAL_BRIGHT_CYAN, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightMagenta => {
                (LapceColor::TERMINAL_BRIGHT_MAGENTA, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::BrightForeground => {
                (LapceColor::TERMINAL_FOREGROUND, 1.0)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimBlack => {
                (LapceColor::TERMINAL_BLACK, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimRed => {
                (LapceColor::TERMINAL_RED, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimGreen => {
                (LapceColor::TERMINAL_GREEN, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimYellow => {
                (LapceColor::TERMINAL_YELLOW, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimBlue => {
                (LapceColor::TERMINAL_BLUE, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimMagenta => {
                (LapceColor::TERMINAL_MAGENTA, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimCyan => {
                (LapceColor::TERMINAL_CYAN, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimWhite => {
                (LapceColor::TERMINAL_WHITE, 0.66)
            }
            alacritty_terminal::vte::ansi::NamedColor::DimForeground => {
                (LapceColor::TERMINAL_FOREGROUND, 0.66)
            }
        };
        self.color(color).multiply_alpha(alpha)
    }

    /// Get the dropdown information for the specific setting, used for the settings UI.
    /// This should aim to efficiently return the data, because it is used to determine whether to
    /// update the dropdown items.
    pub fn get_dropdown_info(&self, kind: &str, key: &str) -> Option<DropdownInfo> {
        match (kind, key) {
            ("core", "color-theme") => Some(DropdownInfo {
                active_index: self
                    .color_theme_list
                    .iter()
                    .position(|s| s == &self.color_theme.name)
                    .unwrap_or(0),
                items: self.color_theme_list.clone(),
            }),
            ("core", "icon-theme") => Some(DropdownInfo {
                active_index: self
                    .icon_theme_list
                    .iter()
                    .position(|s| s == &self.icon_theme.name)
                    .unwrap_or(0),
                items: self.icon_theme_list.clone(),
            }),
            ("editor", "wrap-style") => Some(DropdownInfo {
                // TODO: it would be better to have the text not be the default kebab-case when
                // displayed in settings, but we would need to map back from the dropdown's value
                // or index.
                active_index: self
                    .wrap_style_list
                    .iter()
                    .flat_map(|w| WrapStyle::try_from_str(w))
                    .position(|w| w == self.editor.wrap_style)
                    .unwrap_or(0),
                items: self.wrap_style_list.clone(),
            }),
            ("ui", "tab-close-button") => Some(DropdownInfo {
                active_index: self.ui.tab_close_button as usize,
                items: ui::TabCloseButton::VARIANTS
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            }),
            ("ui", "tab-separator-height") => Some(DropdownInfo {
                active_index: self.ui.tab_separator_height as usize,
                items: ui::TabSeparatorHeight::VARIANTS
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            }),
            ("terminal", "default-profile") => Some(DropdownInfo {
                active_index: self
                    .terminal
                    .profiles
                    .iter()
                    .position(|(profile_name, _)| {
                        profile_name
                            == self
                                .terminal
                                .default_profile
                                .get("macos")
                                .unwrap_or(&String::from("default"))
                    })
                    .unwrap_or(0),
                items: self.terminal.profiles.clone().into_keys().collect(),
            }),
            _ => None,
        }
    }

    pub fn reset_setting(parent: &str, key: &str) -> Option<()> {
        Self::edit_settings_file(&Self::settings_file()?, parent, |table| {
            table.remove(key);
        })
    }

    /// Changes the table `parent` of the settings file at `path` with `edit`, making the table
    /// if it is not there. `None`, which is logged, when the file could not be changed.
    fn edit_settings_file(
        path: &Path,
        parent: &str,
        edit: impl FnOnce(&mut toml_edit::Table),
    ) -> Option<()> {
        let mut main_table = toml_document(path)?;

        // Find the container table
        let mut table = main_table.as_table_mut();
        for key in parent.split('.') {
            let item = table
                .entry(key)
                .or_insert(toml_edit::Item::Table(toml_edit::Table::default()));
            let Some(inner) = item.as_table_mut() else {
                tracing::warn!(
                    "a setting is not saved: {key:?} of {parent:?} is not a table \
                     in {path:?}"
                );
                return None;
            };
            table = inner;
        }

        edit(table);

        // Store
        if let Err(err) = std::fs::write(path, main_table.to_string()) {
            tracing::warn!("the settings could not be saved to {path:?}: {err}");
            return None;
        }

        Some(())
    }

    /// Update the config file with the given edit.  
    /// This should be called whenever the configuration is changed, so that it is persisted.
    pub fn update_file(
        parent: &str,
        key: &str,
        value: toml_edit::Value,
    ) -> Option<()> {
        // TODO: This is a hack to fix the fact that terminal default profile is saved in a
        // different manner than other fields: as terminal.default-profile.macos.
        // It would be better to not need a special hack.
        let (parent, key) = if parent == "terminal" && key == "default-profile" {
            ("terminal.default-profile", "macos")
        } else {
            (parent, key)
        };

        Self::edit_settings_file(&Self::settings_file()?, parent, |table| {
            table.insert(key, toml_edit::Item::Value(value));
        })
    }
}

/// The theme file at `path` with the theme's name, or `None`, which is logged. `table` is the
/// table a theme of its kind has.
fn read_theme(path: &Path, table: &str) -> Option<(String, config::Config)> {
    let theme = config::Config::builder()
        .add_source(config::File::from(path))
        .build()
        .and_then(|config| named_theme(config, table));
    match theme {
        Ok(theme) => Some(theme),
        // A file without an extension, such as the .DS_Store of macOS, is no theme.
        Err(err) if path.extension().is_none() => {
            tracing::debug!(
                "{path:?} is no theme and is passed over: {}",
                toml_error(&err)
            );
            None
        }
        Err(err) => {
            tracing::warn!(
                "the theme {path:?} could not be read and is left out: {}",
                toml_error(&err)
            );
            None
        }
    }
}

/// `config` with the name its `table` gives it.
fn named_theme(
    config: config::Config,
    table: &str,
) -> Result<(String, config::Config), config::ConfigError> {
    let name = config
        .get_table(table)?
        .get("name")
        .ok_or_else(|| config::ConfigError::NotFound(format!("{table}.name")))?
        .to_string();
    Ok((name, config))
}

/// The TOML file at `path`, to change and write back. `None`, which is logged, when it is there
/// and cannot be read or is not TOML: writing it then would lose what the person has in it.
pub fn toml_document(path: &Path) -> Option<toml_edit::Document> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            tracing::warn!("{path:?} could not be read and is not changed: {err}");
            return None;
        }
    };
    match content.parse() {
        Ok(document) => Some(document),
        Err(err) => {
            tracing::warn!(
                "{path:?} is not valid TOML and is not changed: {}",
                toml_error(&err)
            );
            None
        }
    }
}

/// Where and what a TOML error is, on one line and without the text of the file, which it
/// quotes: the settings may hold secrets.
pub fn toml_error(err: &dyn std::fmt::Display) -> String {
    err.to_string()
        .lines()
        .filter(|line| {
            let quoted =
                line.trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit());
            !quoted.starts_with('|')
        })
        .join(": ")
}

#[cfg(test)]
mod file_tests {
    use super::*;

    fn file(name: &str, content: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "aigent-settings-{}-{name}.toml",
            std::process::id()
        ));
        std::fs::write(&path, content).unwrap();
        path
    }

    /// A file with a mistake in it was replaced by one that had only the changed setting.
    #[test]
    fn a_settings_file_that_is_not_toml_is_not_overwritten() {
        let written = "[core]\nauto-reload-plugin = yes\n";
        let path = file("broken", written);
        let changed = LapceConfig::edit_settings_file(&path, "core", |table| {
            table.insert("auto-reload-plugin", toml_edit::value(false));
        });
        assert_eq!(changed, None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_setting_is_written_beside_the_others() {
        let path = file("valid", "[core]\nauto-reload-plugin = true\n");
        let changed = LapceConfig::edit_settings_file(&path, "ui.font", |table| {
            table.insert("size", toml_edit::value(3));
        });
        assert_eq!(changed, Some(()));
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("auto-reload-plugin = true"), "{content}");
        assert!(content.contains("size = 3"), "{content}");
        std::fs::remove_file(path).unwrap();
    }

    /// Set for the child of [`a_changed_setting_is_in_the_file_of_the_profile`].
    const CHILD: &str = "LAPCE_TEST_SETTINGS_CHILD";

    #[test]
    #[ignore = "run in a child process"]
    fn settings_are_changed_in_the_profile() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        for (parent, key, value) in [
            ("core", "default-profile", "a"),
            ("terminal", "font-family", "b"),
            ("terminal", "default-profile", "c"),
        ] {
            let changed = LapceConfig::update_file(parent, key, value.into());
            assert_eq!(changed, Some(()), "{parent}.{key}");
        }
        let file = LapceConfig::settings_file().unwrap();
        let content = std::fs::read_to_string(file).unwrap();
        let written: toml::Table = toml::from_str(&content).unwrap();
        let expected: toml::Table = toml::from_str(
            "core.default-profile = \"a\"\n\
             terminal.font-family = \"b\"\n\
             terminal.default-profile.macos = \"c\"\n",
        )
        .unwrap();
        assert_eq!(written, expected);
    }

    /// In a child, as the folder of the profile is one for the whole process.
    #[test]
    fn a_changed_setting_is_in_the_file_of_the_profile() {
        let profile = tempfile::tempdir().unwrap();
        let name = "file_tests::settings_are_changed_in_the_profile";
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--ignored", "--nocapture"])
            .env("LAPCE_PROFILE_DIR", profile.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_dropdown_shows_the_value_that_is_set() {
        let mut config = LapceConfig::default();
        let shown = |config: &LapceConfig, kind: &str, key: &str| {
            let info = config.get_dropdown_info(kind, key).unwrap();
            info.items[info.active_index].clone()
        };
        for (value, name) in [
            (ui::TabCloseButton::Left, "Left"),
            (ui::TabCloseButton::Right, "Right"),
            (ui::TabCloseButton::Off, "Off"),
        ] {
            config.ui.tab_close_button = value;
            assert_eq!(shown(&config, "ui", "tab-close-button"), name);
        }
        for (value, name) in [
            (ui::TabSeparatorHeight::Content, "Content"),
            (ui::TabSeparatorHeight::Full, "Full"),
        ] {
            config.ui.tab_separator_height = value;
            assert_eq!(shown(&config, "ui", "tab-separator-height"), name);
        }
        for name in ["one", "two", "three"] {
            let profiles = &mut config.terminal.profiles;
            profiles.insert(name.to_string(), Default::default());
        }
        for name in ["one", "two", "three"] {
            let default = &mut config.terminal.default_profile;
            default.insert("macos".to_string(), name.to_string());
            assert_eq!(shown(&config, "terminal", "default-profile"), name);
        }
        assert!(config.get_dropdown_info("ui", "scale").is_none());
    }

    #[test]
    fn a_toml_error_does_not_quote_the_file() {
        let err = "a = 1\ntoken = secret\n"
            .parse::<toml_edit::Document>()
            .unwrap_err();
        let said = toml_error(&err);
        assert!(said.contains("line 2"), "{said}");
        assert!(!said.contains("secret"), "{said}");
        assert!(!said.contains('\n'), "{said}");
    }
}

#[cfg(test)]
mod schema_tests {
    use std::collections::BTreeSet;

    use super::DEFAULT_SETTINGS;

    /// An editor that checks the settings by the schema calls what is not in it a mistake.
    #[test]
    fn the_schema_has_the_settings_there_are() {
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../extra/schemas/settings.json"
        ))
        .unwrap();
        let settings: toml::Table = toml::from_str(DEFAULT_SETTINGS).unwrap();
        for (section, settings) in &settings {
            let settings = settings.as_table().unwrap();
            let properties = &schema["definitions"]["Settings"]["properties"];
            let definition = properties[section]["$ref"]
                .as_str()
                .unwrap_or_else(|| panic!("the schema has no [{section}]"))
                .trim_start_matches("#/definitions/");
            let mut in_schema: BTreeSet<&str> =
                schema["definitions"][definition]["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect();
            if ["agent", "bridge"].contains(&section.as_str()) {
                assert!(in_schema.remove("env"), "{section}: only in a comment");
            }
            let there_are: BTreeSet<&str> =
                settings.keys().map(String::as_str).collect();
            assert_eq!(in_schema, there_are, "[{section}]");
        }
    }
}

#[cfg(test)]
mod one_dark_tests {
    use super::*;

    fn theme(text: &str) -> ColorThemeConfig {
        let (_, config) = LapceConfig::load_color_theme_from_str(text).unwrap();
        config.get::<ColorThemeConfig>("color-theme").unwrap()
    }

    #[test]
    fn one_dark_is_the_default_colour_theme() {
        assert_eq!(DEFAULT_LAPCE_CONFIG.core.color_theme, "One Dark");
        assert_eq!(theme(DEFAULT_ONE_DARK_THEME).name, "One Dark");
    }

    #[test]
    fn one_dark_names_each_colour_lapce_dark_names_and_no_other() {
        let (dark, one) = (theme(DEFAULT_DARK_THEME), theme(DEFAULT_ONE_DARK_THEME));
        let keys = |map: &std::collections::BTreeMap<String, String>| {
            map.keys().cloned().collect::<Vec<_>>()
        };
        assert_eq!(keys(&one.ui), keys(&dark.ui));
        assert_eq!(keys(&one.syntax), keys(&dark.syntax));
    }

    #[test]
    fn one_dark_has_its_own_line_number_and_punctuation_colours() {
        let one = theme(DEFAULT_ONE_DARK_THEME);
        let ui = |name: &str| one.ui.get(name).map(String::as_str);
        assert_eq!(ui(LapceColor::EDITOR_LINE_NUMBER), Some("#4E5A5F"));
        assert_eq!(ui(LapceColor::EDITOR_ACTIVE_LINE_NUMBER), Some("#D0D4DA"));
        let syntax = |name: &str| one.syntax.get(name).map(String::as_str);
        assert_eq!(syntax("operator"), Some("#6EB4BF"));
        assert_eq!(syntax("label"), Some("#74ADE8"));
        assert_eq!(syntax("punctuation"), Some("#ACB2BE"));
        assert_eq!(syntax("punctuation.special"), Some("#B1574B"));
    }

    /// The themes Lapce had before keep their look: the new keys name the colours used so far.
    #[test]
    fn lapce_dark_and_light_keep_their_line_numbers_and_punctuation() {
        for text in [DEFAULT_DARK_THEME, DEFAULT_LIGHT_THEME] {
            let theme = theme(text);
            let dim = theme.ui.get(LapceColor::EDITOR_DIM);
            assert_eq!(theme.ui.get(LapceColor::EDITOR_LINE_NUMBER), dim);
            let foreground = theme.ui.get(LapceColor::EDITOR_FOREGROUND);
            assert_eq!(
                theme.ui.get(LapceColor::EDITOR_ACTIVE_LINE_NUMBER),
                foreground
            );
            for name in ["operator", "label", "punctuation", "punctuation.special"] {
                assert_eq!(theme.syntax.get(name), foreground, "{name}");
            }
        }
    }

    #[test]
    fn one_dark_has_the_colours_of_the_agent_panel() {
        let one = theme(DEFAULT_ONE_DARK_THEME);
        let color = |name: &str| one.ui.get(name).map(String::as_str);
        assert_eq!(color(LapceColor::AGENT_PANEL_BACKGROUND), Some("#282C34"));
        assert_eq!(color(LapceColor::AGENT_MESSAGE_FOREGROUND), Some("#A9AFBC"));
        assert_eq!(
            color(LapceColor::AGENT_USER_MESSAGE_FOREGROUND),
            Some("#E1C65E")
        );
        assert_eq!(
            color(LapceColor::AGENT_USER_MESSAGE_BACKGROUND),
            Some("#282C34")
        );
        assert_eq!(
            color(LapceColor::AGENT_USER_MESSAGE_BORDER),
            Some("#33373E")
        );
    }

    /// A configuration with these colour themes and `chosen` as the one in the settings.
    fn chosen(themes: &[&str], chosen: &str) -> String {
        let mut config = DEFAULT_LAPCE_CONFIG.clone();
        for text in themes {
            let (name, theme) =
                LapceConfig::load_color_theme_from_str(text).unwrap();
            config
                .available_color_themes
                .insert(name.to_lowercase(), (name, theme));
        }
        config.core.color_theme = chosen.to_string();
        config.rename_lapce_themes();
        config.core.color_theme
    }

    #[test]
    fn settings_of_lapce_get_the_new_names_of_its_themes() {
        let ours = [
            DEFAULT_DARK_THEME,
            DEFAULT_LIGHT_THEME,
            DEFAULT_ONE_DARK_THEME,
        ];
        assert_eq!(chosen(&ours, "Lapce Dark"), "Aigent Dark");
        assert_eq!(chosen(&ours, "Lapce Light"), "Aigent Light");
        assert_eq!(chosen(&ours, "One Dark"), "One Dark");
        assert_eq!(chosen(&ours, "Lapce Solarized"), "Lapce Solarized");
    }

    #[test]
    fn a_theme_that_has_the_old_name_keeps_it() {
        let own = DEFAULT_DARK_THEME.replace("Aigent Dark", "Lapce Dark");
        assert_eq!(
            chosen(&[DEFAULT_DARK_THEME, &own], "Lapce Dark"),
            "Lapce Dark"
        );
    }
}
