//! The configuration of Ghostty: the same files and the same keys as the application has. What this
//! terminal does not know yet is skipped and said in the log.

use std::path::{Path, PathBuf};
use std::{env, io};

use libghostty_vt::color::{Palette, Rgb};
use libghostty_vt::terminal::CursorStyle;

use crate::keybinds::Keybinds;

/// Where the application is installed. Its themes, the description of the terminal for other programs and
/// the integration with shells are taken from it.
const RESOURCES: &str = "/Applications/Ghostty.app/Contents/Resources";

/// The colour of bold texts that have none of their own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BoldColor {
    Color(Rgb),
    /// The bright form of the colour that the text has.
    Bright,
}

/// Whether the option key is Alt for programs, or writes the other characters of the keyboard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum OptionAsAlt {
    No,
    Yes,
    Left,
    Right,
}

/// One value for each side: left and right, or top and bottom.
type Sides = (f32, f32);

#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a switch of its own in the configuration"
)]
pub(crate) struct Config {
    /// The first is the font, the others have what it has not.
    pub font_families: Vec<String>,
    pub font_size: f32,
    /// The names with one to turn a feature on and zero to turn it off.
    pub font_features: Vec<(String, u32)>,
    pub cell_height: Adjustment,
    pub cell_width: Adjustment,

    pub background: Rgb,
    pub foreground: Rgb,
    pub palette: Vec<(u8, Rgb)>,
    pub cursor_color: Option<Rgb>,
    pub cursor_text: Option<Rgb>,
    pub selection_background: Option<Rgb>,
    pub selection_foreground: Option<Rgb>,
    pub bold_color: Option<BoldColor>,
    pub faint_opacity: f32,
    pub search: Highlight,
    pub search_selected: Highlight,

    pub cursor_style: CursorStyle,
    /// `None` leaves it to the programs.
    pub cursor_blink: Option<bool>,

    pub padding_x: Sides,
    pub padding_y: Sides,
    pub background_opacity: f32,
    pub background_blur: bool,
    /// How many cells a new window has, `None` for the default size.
    pub window_size: Option<(u16, u16)>,
    pub unfocused_split_opacity: f32,
    pub unfocused_split_fill: Option<Rgb>,
    pub split_divider: Option<Rgb>,
    pub title: Option<String>,

    pub command: Option<String>,
    pub working_directory: Option<PathBuf>,
    pub environment: Vec<(String, String)>,
    pub is_shell_integrated: bool,
    pub shell_features: ShellFeatures,
    pub scrollback_bytes: usize,
    pub scrollback_lines: Option<usize>,

    /// A click into the command that is being written moves the cursor there.
    pub does_click_move: bool,
    pub does_copy_on_select: bool,
    pub is_mouse_hidden_by_typing: bool,
    pub wheel_precise: f32,
    pub wheel_discrete: f32,
    pub option_as_alt: OptionAsAlt,
    pub does_confirm_close: bool,

    pub keybinds: Keybinds,
    /// What was in the files and is not understood.
    pub problems: Vec<String>,
}

/// The colours of a found text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Highlight {
    pub background: Rgb,
    pub foreground: Rgb,
}

/// A change of a size that the font gives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Adjustment {
    Pixels(f32),
    /// One is the whole size.
    Part(f32),
}

impl Adjustment {
    pub fn apply(self, size: f32) -> f32 {
        match self {
            Self::Pixels(more) => size + more,
            Self::Part(part) => size * (1. + part),
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.strip_suffix('%') {
            Some(percents) => {
                Some(Self::Part(percents.trim().parse::<f32>().ok()? / 100.))
            }
            None => value.parse().ok().map(Self::Pixels),
        }
    }
}

/// What the integration does in a shell.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a switch of its own in the configuration"
)]
pub(crate) struct ShellFeatures {
    cursor: bool,
    sudo: bool,
    title: bool,
    ssh_env: bool,
    ssh_terminfo: bool,
    path: bool,
}

impl ShellFeatures {
    fn set(&mut self, name: &str) -> bool {
        let (name, is_on) = match name.strip_prefix("no-") {
            Some(name) => (name, false),
            None => (name, true),
        };
        let feature = match name {
            "cursor" => &mut self.cursor,
            "sudo" => &mut self.sudo,
            "title" => &mut self.title,
            "ssh-env" => &mut self.ssh_env,
            "ssh-terminfo" => &mut self.ssh_terminfo,
            "path" => &mut self.path,
            _ => return false,
        };
        *feature = is_on;
        true
    }

    /// As the scripts of the integration read it from the environment.
    pub fn list(self, does_blink: bool) -> String {
        let cursor = if does_blink {
            "cursor:blink"
        } else {
            "cursor:steady"
        };
        let all = [
            (self.cursor, cursor),
            (self.sudo, "sudo"),
            (self.title, "title"),
            (self.ssh_env, "ssh-env"),
            (self.ssh_terminfo, "ssh-terminfo"),
            (self.path, "path"),
        ];
        let on = all.into_iter().filter(|(is_on, _)| *is_on);
        on.map(|(_, name)| name).collect::<Vec<_>>().join(",")
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

impl Default for Config {
    /// What the application has without any file.
    fn default() -> Self {
        Self {
            font_families: Vec::new(),
            font_size: 13.,
            font_features: Vec::new(),
            cell_height: Adjustment::Pixels(0.),
            cell_width: Adjustment::Pixels(0.),
            background: rgb(0x28, 0x2c, 0x34),
            foreground: rgb(0xff, 0xff, 0xff),
            palette: Vec::new(),
            cursor_color: None,
            cursor_text: None,
            selection_background: None,
            selection_foreground: None,
            bold_color: None,
            faint_opacity: 0.5,
            search: Highlight {
                background: rgb(0xff, 0xe0, 0x82),
                foreground: rgb(0, 0, 0),
            },
            search_selected: Highlight {
                background: rgb(0xf2, 0xa5, 0x7e),
                foreground: rgb(0, 0, 0),
            },
            cursor_style: CursorStyle::Block,
            cursor_blink: None,
            padding_x: (2., 2.),
            padding_y: (2., 2.),
            background_opacity: 1.,
            background_blur: false,
            window_size: None,
            unfocused_split_opacity: 0.7,
            unfocused_split_fill: None,
            split_divider: None,
            title: None,
            command: None,
            working_directory: None,
            environment: Vec::new(),
            is_shell_integrated: true,
            shell_features: ShellFeatures {
                cursor: true,
                sudo: false,
                title: true,
                ssh_env: false,
                ssh_terminfo: false,
                path: true,
            },
            scrollback_bytes: 50_000_000,
            scrollback_lines: None,
            does_click_move: true,
            does_copy_on_select: false,
            is_mouse_hidden_by_typing: false,
            wheel_precise: 1.,
            wheel_discrete: 3.,
            option_as_alt: OptionAsAlt::No,
            does_confirm_close: true,
            keybinds: Keybinds::default(),
            problems: Vec::new(),
        }
    }
}

impl Config {
    /// Reads the files of the user. One that is not there is no problem.
    pub fn load() -> Self {
        let mut config = Self::default();
        for path in paths() {
            config.read_file(&path, 0);
        }
        for problem in &config.problems {
            tracing::warn!("the configuration of Ghostty: {problem}");
        }
        config
    }

    fn read_file(&mut self, path: &Path, depth: usize) {
        match fs::read_to_string(path) {
            Ok(text) => self.read(&text, path.parent(), depth),
            Err(error) if error.kind() == io::ErrorKind::NotFound && depth == 0 => {}
            Err(error) => self.problems.push(error.to_string()),
        }
    }

    /// Reads the text of a file. A theme goes first, wherever it is written, so that the file can change
    /// its colours.
    pub(crate) fn read(&mut self, text: &str, folder: Option<&Path>, depth: usize) {
        let lines = || text.lines().filter_map(entry);
        for (_, theme) in lines().filter(|(key, _)| *key == "theme") {
            self.read_theme(theme, depth);
        }
        // It is said once for a file: the first family is not added to those of the file before.
        let mut has_font = false;
        let mut others = Vec::new();
        for (key, value) in lines() {
            match key {
                "theme" => {}
                "font-family" if value.is_empty() => self.font_families.clear(),
                "font-family" => {
                    if !has_font {
                        self.font_families.clear();
                    }
                    has_font = true;
                    self.font_families.push(value.to_string());
                }
                "config-file" => others.push(value),
                _ => match self.set(key, value) {
                    Set::Done => {}
                    Set::Unknown => tracing::debug!("{key} is not known here"),
                    Set::Bad => self
                        .problems
                        .push(format!("{key} cannot be set to {value:?}")),
                },
            }
        }
        // They are read after the whole file that names them.
        for other in others {
            let (other, is_optional) = match other.strip_prefix('?') {
                Some(other) => (unquoted(other), true),
                None => (other, false),
            };
            let path = folder.unwrap_or(Path::new("")).join(expanded(other));
            if depth >= 8 {
                self.problems
                    .push(format!("{} is too deep", path.display()));
            } else if !is_optional || path.exists() {
                self.read_file(&path, depth + 1);
            }
        }
    }

    /// A theme is a name for both appearances, or `light:one,dark:other`. The window has the dark one.
    fn read_theme(&mut self, theme: &str, depth: usize) {
        let mut names = theme.split(',').map(str::trim);
        let name = names
            .clone()
            .find_map(|it| it.strip_prefix("dark:"))
            .or_else(|| names.next())
            .unwrap_or_default();
        if name.is_empty() || depth >= 8 {
            return;
        }
        let user = home().map(|it| it.join(".config/ghostty/themes").join(name));
        let own = resources().map(|it| it.join("ghostty/themes").join(name));
        // An absolute path stands for itself.
        let found = [user, own].into_iter().flatten().find(|it| it.is_file());
        match found {
            Some(path) => self.read_file(&path, depth + 1),
            None => self.problems.push(format!("there is no theme {name:?}")),
        }
    }

    fn set(&mut self, key: &str, value: &str) -> Set {
        // An empty value is the default one.
        if value.is_empty() && key != "keybind" {
            return Set::Done;
        }
        let done = match key {
            _ if key.starts_with("font-") || key.starts_with("adjust-") => {
                return self.set_font(key, value);
            }
            "palette" => match Palette::parse_palette_entry(value) {
                Ok((index, color)) => {
                    self.palette.push((index.0, color));
                    true
                }
                Err(_) => false,
            },
            "background" => put_color(&mut self.background, value),
            "foreground" => put_color(&mut self.foreground, value),
            "cursor-color" => put_some_color(&mut self.cursor_color, value),
            "cursor-text" => put_some_color(&mut self.cursor_text, value),
            "selection-background" => {
                put_some_color(&mut self.selection_background, value)
            }
            "selection-foreground" => {
                put_some_color(&mut self.selection_foreground, value)
            }
            "search-background" => put_color(&mut self.search.background, value),
            "search-foreground" => put_color(&mut self.search.foreground, value),
            "search-selected-background" => {
                put_color(&mut self.search_selected.background, value)
            }
            "search-selected-foreground" => {
                put_color(&mut self.search_selected.foreground, value)
            }
            "bold-color" if value == "bright" => {
                self.bold_color = Some(BoldColor::Bright);
                true
            }
            "bold-color" => {
                let color = color(value);
                self.bold_color = color.map(BoldColor::Color);
                color.is_some()
            }
            "faint-opacity" => put(&mut self.faint_opacity, value),
            "cursor-style" => {
                let style = match value {
                    "block" => CursorStyle::Block,
                    "bar" => CursorStyle::Bar,
                    "underline" => CursorStyle::Underline,
                    "block_hollow" => CursorStyle::BlockHollow,
                    _ => return Set::Bad,
                };
                self.cursor_style = style;
                true
            }
            "cursor-style-blink" => {
                self.cursor_blink = value.parse().ok();
                self.cursor_blink.is_some()
            }
            _ => return self.set_window(key, value),
        };
        if done { Set::Done } else { Set::Bad }
    }

    fn set_font(&mut self, key: &str, value: &str) -> Set {
        let done = match key {
            "font-size" => put(&mut self.font_size, value),
            "font-feature" => {
                let features = value.split(',').map(str::trim);
                self.font_features.extend(features.map(feature));
                true
            }
            "adjust-cell-height" => {
                return put_adjustment(&mut self.cell_height, value);
            }
            "adjust-cell-width" => {
                return put_adjustment(&mut self.cell_width, value);
            }
            _ => return Set::Unknown,
        };
        if done { Set::Done } else { Set::Bad }
    }

    fn set_window(&mut self, key: &str, value: &str) -> Set {
        let mut size = self.window_size.unwrap_or_default();
        let done = match key {
            "window-padding-x" => put_sides(&mut self.padding_x, value),
            "window-padding-y" => put_sides(&mut self.padding_y, value),
            "background-opacity" => put(&mut self.background_opacity, value),
            "background-blur" => {
                self.background_blur = !matches!(value, "false" | "0");
                true
            }
            "window-width" => put(&mut size.0, value),
            "window-height" => put(&mut size.1, value),
            "unfocused-split-opacity" => {
                put(&mut self.unfocused_split_opacity, value)
            }
            "unfocused-split-fill" => {
                put_some_color(&mut self.unfocused_split_fill, value)
            }
            "split-divider-color" => put_some_color(&mut self.split_divider, value),
            "title" => {
                self.title = Some(value.to_string());
                true
            }
            _ => return self.set_program(key, value),
        };
        // It holds only when both are said.
        self.window_size = (size != (0, 0)).then_some(size);
        if done { Set::Done } else { Set::Bad }
    }

    fn set_program(&mut self, key: &str, value: &str) -> Set {
        let done = match key {
            "command" => {
                self.command = Some(value.to_string());
                true
            }
            "working-directory" => {
                self.working_directory = match value {
                    "inherit" => None,
                    "home" => home(),
                    path => Some(expanded(path)),
                };
                true
            }
            "env" => match value.split_once('=') {
                Some((name, value)) => {
                    self.environment
                        .push((name.trim().to_string(), value.trim().to_string()));
                    true
                }
                None => false,
            },
            "shell-integration" => {
                self.is_shell_integrated = value != "none";
                true
            }
            "shell-integration-features" => {
                let mut names = value.split(',').map(str::trim);
                names.all(|name| self.shell_features.set(name))
            }
            // The first is the old name of the second.
            "scrollback-limit" | "scrollback-limit-bytes" => {
                put(&mut self.scrollback_bytes, value)
            }
            "scrollback-limit-lines" => {
                self.scrollback_lines = value.parse().ok();
                self.scrollback_lines.is_some() || value == "unlimited"
            }
            // The other values are about the selection of X11, which macOS has not.
            "copy-on-select" => {
                self.does_copy_on_select = value == "clipboard";
                true
            }
            "cursor-click-to-move" => put(&mut self.does_click_move, value),
            "mouse-hide-while-typing" => {
                put(&mut self.is_mouse_hidden_by_typing, value)
            }
            "mouse-scroll-multiplier" => self.set_wheel(value),
            "macos-option-as-alt" => {
                self.option_as_alt = match value {
                    "true" => OptionAsAlt::Yes,
                    "false" => OptionAsAlt::No,
                    "left" => OptionAsAlt::Left,
                    "right" => OptionAsAlt::Right,
                    _ => return Set::Bad,
                };
                true
            }
            "confirm-close-surface" => {
                self.does_confirm_close = value != "false";
                true
            }
            "keybind" => {
                if let Err(problem) = self.keybinds.add(value) {
                    self.problems.push(problem);
                }
                true
            }
            _ => return Set::Unknown,
        };
        if done { Set::Done } else { Set::Bad }
    }

    /// `3`, or `precision:1,discrete:3`.
    fn set_wheel(&mut self, value: &str) -> bool {
        value
            .split(',')
            .all(|part| match part.trim().split_once(':') {
                Some(("precision", value)) => put(&mut self.wheel_precise, value),
                Some(("discrete", value)) => put(&mut self.wheel_discrete, value),
                Some(_) => false,
                None => {
                    put(&mut self.wheel_precise, part)
                        && put(&mut self.wheel_discrete, part)
                }
            })
    }

    /// All the colours that a program chooses from by a number.
    pub(crate) fn whole_palette(&self) -> Palette {
        let mut palette = Palette::default();
        for (index, color) in &self.palette {
            palette.0[usize::from(*index)] = *color;
        }
        palette
    }
}

enum Set {
    Done,
    /// A key of the application that this terminal has not.
    Unknown,
    Bad,
}

/// The key and the value of a line, `None` for a comment.
fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), unquoted(value.trim())))
}

fn unquoted(value: &str) -> &str {
    let inner = value.strip_prefix('"').and_then(|it| it.strip_suffix('"'));
    inner.unwrap_or(value)
}

fn color(value: &str) -> Option<Rgb> {
    Rgb::parse(value).ok()
}

fn put<T: std::str::FromStr>(place: &mut T, value: &str) -> bool {
    match value.trim().parse() {
        Ok(value) => {
            *place = value;
            true
        }
        Err(_) => false,
    }
}

fn put_color(place: &mut Rgb, value: &str) -> bool {
    match color(value) {
        Some(color) => {
            *place = color;
            true
        }
        None => false,
    }
}

fn put_some_color(place: &mut Option<Rgb>, value: &str) -> bool {
    // The names of the colours of the cell, which this terminal takes when none is set.
    if matches!(value, "cell-foreground" | "cell-background") {
        *place = None;
        return true;
    }
    *place = color(value);
    place.is_some()
}

fn put_adjustment(place: &mut Adjustment, value: &str) -> Set {
    match Adjustment::parse(value) {
        Some(adjustment) => {
            *place = adjustment;
            Set::Done
        }
        None => Set::Bad,
    }
}

/// `4` for both sides, or `2,4`.
fn put_sides(place: &mut Sides, value: &str) -> bool {
    match value.split_once(',') {
        Some((first, second)) => {
            put(&mut place.0, first) && put(&mut place.1, second)
        }
        None => put(&mut place.0, value) && put(&mut place.1, value),
    }
}

/// `calt`, `+calt`, `-calt` or `calt=0`.
fn feature(value: &str) -> (String, u32) {
    if let Some(name) = value.strip_prefix('-') {
        return (name.to_string(), 0);
    }
    let value = value.strip_prefix('+').unwrap_or(value);
    match value.split_once('=') {
        Some((name, number)) => {
            (name.trim().to_string(), number.trim().parse().unwrap_or(1))
        }
        None => (value.to_string(), 1),
    }
}

fn home() -> Option<PathBuf> {
    env::home_dir()
}

fn expanded(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// What comes with the application, when it is installed.
pub(crate) fn resources() -> Option<PathBuf> {
    Some(PathBuf::from(RESOURCES)).filter(|it| it.is_dir())
}

/// The files of the user, a later one goes over those before.
fn paths() -> Vec<PathBuf> {
    let Some(home) = home() else {
        return Vec::new();
    };
    let support = home.join("Library/Application Support/com.mitchellh.ghostty");
    let own = env::var_os("XDG_CONFIG_HOME")
        .filter(|it| !it.is_empty())
        .map_or_else(|| home.join(".config"), PathBuf::from)
        .join("ghostty");
    vec![
        own.join("config"),
        own.join("config.ghostty"),
        support.join("config"),
        support.join("config.ghostty"),
    ]
}

/// The file that the user edits: the first that is there.
pub(crate) fn path() -> Option<PathBuf> {
    let paths = paths();
    let found = paths.iter().find(|it| it.is_file());
    found.or(paths.first()).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keybinds::{Action, Trigger};

    fn read(text: &str) -> Config {
        let mut config = Config::default();
        config.read(text, None, 0);
        config
    }

    #[test]
    fn values_are_read_with_quotes_spaces_and_comments() {
        let config = read(
            "# a comment\nfont-family = \"Fira Code\"\nfont-family = Menlo\n\n  font-size=15.5\n\
             background = #292C33\npalette = 1=#BF6B69\nwindow-padding-x = 1,4\ncursor-style = bar\n\
             cursor-style-blink = false\nmouse-scroll-multiplier = discrete:5\nfont-feature = -calt, ss01",
        );
        assert_eq!(config.problems, [""; 0]);
        assert_eq!(config.font_families, ["Fira Code", "Menlo"]);
        assert_eq!(config.font_size.to_string(), "15.5");
        assert_eq!(config.background, rgb(0x29, 0x2c, 0x33));
        assert_eq!(config.whole_palette().0[1], rgb(0xbf, 0x6b, 0x69));
        assert_eq!(config.padding_x, (1., 4.));
        assert_eq!(config.cursor_style, CursorStyle::Bar);
        assert_eq!(config.cursor_blink, Some(false));
        assert_eq!((config.wheel_precise, config.wheel_discrete), (1., 5.));
        assert_eq!(
            config.font_features,
            [("calt".to_string(), 0), ("ss01".to_string(), 1)]
        );
    }

    #[test]
    fn a_later_line_goes_over_an_earlier_one_and_an_empty_one_changes_nothing() {
        let config = read("font-size = 10\nfont-size = 12\nfont-size =");
        assert_eq!(config.font_size.to_string(), "12");
    }

    #[test]
    fn a_wrong_value_is_said_and_an_unknown_key_is_not() {
        let config = read("font-size = big\ngtk-wide-tabs = true\ncolumn");
        assert_eq!(config.problems, ["font-size cannot be set to \"big\""]);
        assert_eq!(config.font_size.to_string(), "13");
    }

    #[test]
    fn the_features_of_a_shell_are_changed_one_by_one() {
        let config = read("shell-integration-features = no-title,sudo");
        assert_eq!(config.shell_features.list(true), "cursor:blink,sudo,path");
        assert_eq!(config.shell_features.list(false), "cursor:steady,sudo,path");
    }

    #[test]
    fn a_key_of_the_user_goes_over_the_default_one() {
        let config =
            read("keybind = cmd+r=reload_config\nkeybind = cmd+enter=unbind");
        let action = |trigger: &str| {
            let trigger = Trigger::parse(trigger).unwrap();
            config.keybinds.action(&trigger).cloned()
        };
        assert_eq!(action("cmd+r"), Some(Action::ReloadConfig));
        assert_eq!(action("cmd+enter"), None);
        assert_eq!(action("cmd+t"), Some(Action::NewTab));
    }
}
