use std::{collections::HashMap, rc::Rc, sync::Arc};

use alacritty_terminal::{
    Term,
    grid::{Dimensions, Scroll},
    index::Column,
    selection::{Selection, SelectionType},
    term::{TermMode, test::TermSize},
    vi_mode::ViMotion,
};
use anyhow::anyhow;
use floem::{
    event::{KeyEvent, PointerWheelEvent},
    kurbo::Size,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::{Key, Modifiers, NamedKey},
    views::editor::text::SystemClipboard,
};
use language::{
    command::{EditCommand, FocusCommand, ScrollCommand},
    mode::{Mode, VisualMode},
    movement::{LinePosition, Movement},
    register::Clipboard,
};
use parking_lot::RwLock;
use rpc::{
    dap_types::RunDebugConfig,
    terminal::{TermId, TerminalProfile},
};
use url::Url;

use app_types::workspace::LapceWorkspace;
use command::{CommandExecuted, CommandKind, InternalCommand};
use common::CommonData;
use debugger::{RunDebugMode, RunDebugProcess};
use keypress::{KeyPressFocus, condition::Condition};
use terminal::{
    event::TermEvent,
    raw::{EventProxy, RawTerminal},
};

#[derive(Clone, Debug)]
pub struct TerminalData {
    pub scope: Scope,
    pub term_id: TermId,
    pub workspace: Arc<LapceWorkspace>,
    pub title: RwSignal<String>,
    pub launch_error: RwSignal<Option<String>>,
    pub mode: RwSignal<Mode>,
    pub visual_mode: RwSignal<VisualMode>,
    pub raw: RwSignal<Arc<RwLock<RawTerminal>>>,
    pub run_debug: RwSignal<Option<RunDebugProcess>>,
    pub common: Rc<CommonData>,
}

impl KeyPressFocus for TerminalData {
    fn get_mode(&self) -> Mode {
        self.mode.get_untracked()
    }

    fn check_condition(&self, condition: Condition) -> bool {
        matches!(condition, Condition::TerminalFocus | Condition::PanelFocus)
    }

    fn run_command(
        &self,
        command: &command::LapceCommand,
        count: Option<usize>,
        _mods: Modifiers,
    ) -> command::CommandExecuted {
        self.common.view_id.get_untracked().request_paint();
        let config = self.common.config.get_untracked();
        match &command.kind {
            CommandKind::Move(cmd) => {
                let movement = cmd.to_movement(count);
                let raw = self.raw.get_untracked();
                let mut raw = raw.write();
                let term = &mut raw.term;
                match movement {
                    Movement::Left => {
                        term.vi_motion(ViMotion::Left);
                    }
                    Movement::Right => {
                        term.vi_motion(ViMotion::Right);
                    }
                    Movement::Up => {
                        term.vi_motion(ViMotion::Up);
                    }
                    Movement::Down => {
                        term.vi_motion(ViMotion::Down);
                    }
                    Movement::FirstNonBlank => {
                        term.vi_motion(ViMotion::FirstOccupied);
                    }
                    Movement::StartOfLine => {
                        term.vi_motion(ViMotion::First);
                    }
                    Movement::EndOfLine => {
                        term.vi_motion(ViMotion::Last);
                    }
                    Movement::WordForward => {
                        term.vi_motion(ViMotion::SemanticRight);
                    }
                    Movement::WordEndForward => {
                        term.vi_motion(ViMotion::SemanticRightEnd);
                    }
                    Movement::WordBackward => {
                        term.vi_motion(ViMotion::SemanticLeft);
                    }
                    Movement::Line(line) => {
                        match line {
                            LinePosition::First => {
                                term.scroll_display(Scroll::Top);
                                term.vi_mode_cursor.point.line = term.topmost_line();
                            }
                            LinePosition::Last => {
                                term.scroll_display(Scroll::Bottom);
                                term.vi_mode_cursor.point.line =
                                    term.bottommost_line();
                            }
                            LinePosition::Line(_) => {}
                        };
                    }
                    _ => (),
                };
            }
            CommandKind::Edit(cmd) => match cmd {
                EditCommand::NormalMode => {
                    if !config.core.modal {
                        return CommandExecuted::Yes;
                    }
                    self.mode.set(Mode::Normal);
                    let raw = self.raw.get_untracked();
                    let mut raw = raw.write();
                    let term = &mut raw.term;
                    if !term.mode().contains(TermMode::VI) {
                        term.toggle_vi_mode();
                    }
                    term.selection = None;
                }
                EditCommand::ToggleVisualMode => {
                    self.toggle_visual(VisualMode::Normal);
                }
                EditCommand::ToggleLinewiseVisualMode => {
                    self.toggle_visual(VisualMode::Linewise);
                }
                EditCommand::ToggleBlockwiseVisualMode => {
                    self.toggle_visual(VisualMode::Blockwise);
                }
                EditCommand::InsertMode => {
                    self.mode.set(Mode::Terminal);
                    let raw = self.raw.get_untracked();
                    let mut raw = raw.write();
                    let term = &mut raw.term;
                    if term.mode().contains(TermMode::VI) {
                        term.toggle_vi_mode();
                    }
                    let scroll = alacritty_terminal::grid::Scroll::Bottom;
                    term.scroll_display(scroll);
                    term.selection = None;
                }
                EditCommand::ClipboardCopy => {
                    let mut clipboard = SystemClipboard::new();
                    if matches!(self.mode.get_untracked(), Mode::Visual(_)) {
                        self.mode.set(Mode::Normal);
                    }
                    let raw = self.raw.get_untracked();
                    let mut raw = raw.write();
                    let term = &mut raw.term;
                    if let Some(content) = term.selection_to_string() {
                        clipboard.put_string(content);
                    }
                    if self.mode.get_untracked() != Mode::Terminal {
                        term.selection = None;
                    }
                }
                EditCommand::ClipboardCut => {
                    let content =
                        self.raw.get_untracked().read().term.selection_to_string();
                    if !self.delete_input_selection() {
                        return CommandExecuted::No;
                    }
                    if let Some(content) = content {
                        SystemClipboard::new().put_string(content);
                    }
                }
                EditCommand::ClipboardPaste => {
                    let mut clipboard = SystemClipboard::new();
                    let mut check_bracketed_paste: bool = false;
                    self.delete_input_selection();
                    if self.mode.get_untracked() == Mode::Terminal {
                        let raw = self.raw.get_untracked();
                        let mut raw = raw.write();
                        let term = &mut raw.term;
                        term.selection = None;
                        if term.mode().contains(TermMode::BRACKETED_PASTE) {
                            check_bracketed_paste = true;
                        }
                    }
                    if let Some(s) = clipboard.get_string() {
                        if check_bracketed_paste {
                            self.receive_char("\x1b[200~");
                            self.receive_char(&s.replace('\x1b', ""));
                            self.receive_char("\x1b[201~");
                        } else {
                            self.receive_char(&s);
                        }
                    }
                }
                _ => return CommandExecuted::No,
            },
            CommandKind::Scroll(cmd) => match cmd {
                ScrollCommand::PageUp => {
                    let raw = self.raw.get_untracked();
                    let mut raw = raw.write();
                    let term = &mut raw.term;
                    let scroll_lines = term.screen_lines() as i32 / 2;
                    term.vi_mode_cursor =
                        term.vi_mode_cursor.scroll(term, scroll_lines);

                    term.scroll_display(alacritty_terminal::grid::Scroll::Delta(
                        scroll_lines,
                    ));
                }
                ScrollCommand::PageDown => {
                    let raw = self.raw.get_untracked();
                    let mut raw = raw.write();
                    let term = &mut raw.term;
                    let scroll_lines = -(term.screen_lines() as i32 / 2);
                    term.vi_mode_cursor =
                        term.vi_mode_cursor.scroll(term, scroll_lines);

                    term.scroll_display(alacritty_terminal::grid::Scroll::Delta(
                        scroll_lines,
                    ));
                }
                _ => return CommandExecuted::No,
            },
            CommandKind::Focus(cmd) => match cmd {
                FocusCommand::SplitVertical => {
                    self.common.internal_command.send(
                        InternalCommand::SplitTerminal {
                            term_id: self.term_id,
                        },
                    );
                }
                FocusCommand::SplitHorizontal => {
                    self.common.internal_command.send(
                        InternalCommand::SplitTerminal {
                            term_id: self.term_id,
                        },
                    );
                }
                FocusCommand::SplitLeft => {
                    self.common.internal_command.send(
                        InternalCommand::SplitTerminalPrevious {
                            term_id: self.term_id,
                        },
                    );
                }
                FocusCommand::SplitRight => {
                    self.common.internal_command.send(
                        InternalCommand::SplitTerminalNext {
                            term_id: self.term_id,
                        },
                    );
                }
                FocusCommand::SplitExchange => {
                    self.common.internal_command.send(
                        InternalCommand::SplitTerminalExchange {
                            term_id: self.term_id,
                        },
                    );
                }
                FocusCommand::SearchForward => {
                    // if let Some(search_string) = self.find.search_string.as_ref() {
                    //     let mut raw = self.terminal.raw.lock();
                    //     let term = &mut raw.term;
                    //     self.terminal.search_next(
                    //         term,
                    //         search_string,
                    //         Direction::Right,
                    //     );
                    // }
                }
                FocusCommand::SearchBackward => {
                    // if let Some(search_string) = self.find.search_string.as_ref() {
                    //     let mut raw = self.terminal.raw.lock();
                    //     let term = &mut raw.term;
                    //     self.terminal.search_next(
                    //         term,
                    //         search_string,
                    //         Direction::Left,
                    //     );
                    // }
                }
                _ => return CommandExecuted::No,
            },
            _ => return CommandExecuted::No,
        };
        CommandExecuted::Yes
    }

    fn receive_char(&self, c: &str) {
        if self.mode.get_untracked() == Mode::Terminal {
            self.common
                .proxy
                .terminal_write(self.term_id, c.to_string());
            self.raw
                .get_untracked()
                .write()
                .term
                .scroll_display(Scroll::Bottom);
        }
    }
}

impl TerminalData {
    pub fn new(
        cx: Scope,
        workspace: Arc<LapceWorkspace>,
        profile: Option<TerminalProfile>,
        common: Rc<CommonData>,
    ) -> Self {
        Self::new_run_debug(cx, workspace, None, profile, common)
    }

    pub fn new_run_debug(
        cx: Scope,
        workspace: Arc<LapceWorkspace>,
        run_debug: Option<RunDebugProcess>,
        profile: Option<TerminalProfile>,
        common: Rc<CommonData>,
    ) -> Self {
        let cx = cx.create_child();
        let term_id = TermId::next();

        let title = if let Some(profile) = &profile {
            cx.create_rw_signal(profile.name.to_owned())
        } else {
            cx.create_rw_signal(String::from("Default"))
        };

        let launch_error = cx.create_rw_signal(None);

        let raw = Self::new_raw_terminal(
            &workspace,
            term_id,
            run_debug.as_ref(),
            profile,
            common.clone(),
            launch_error,
        );

        let run_debug = cx.create_rw_signal(run_debug);
        let mode = cx.create_rw_signal(Mode::Terminal);
        let visual_mode = cx.create_rw_signal(VisualMode::Normal);
        let raw = cx.create_rw_signal(raw);

        Self {
            scope: cx,
            term_id,
            workspace,
            raw,
            title,
            run_debug,
            mode,
            visual_mode,
            common,
            launch_error,
        }
    }

    fn new_raw_terminal(
        workspace: &LapceWorkspace,
        term_id: TermId,
        run_debug: Option<&RunDebugProcess>,
        profile: Option<TerminalProfile>,
        common: Rc<CommonData>,
        launch_error: RwSignal<Option<String>>,
    ) -> Arc<RwLock<RawTerminal>> {
        let raw = Arc::new(RwLock::new(RawTerminal::new(
            term_id,
            common.proxy.clone(),
            common.term_notification_tx.clone(),
        )));

        let mut profile = profile.unwrap_or_default();

        if profile.workdir.is_none() {
            profile.workdir = url::Url::from_file_path(
                workspace.path.as_ref().cloned().unwrap_or_default(),
            )
            // No folder is open: the terminal starts where the proxy runs.
            .ok();
        }

        let exp_run_debug = run_debug
            .as_ref()
            .map(|run_debug| {
                ExpandedRunDebug::expand(
                    workspace,
                    &run_debug.config,
                    run_debug.is_prelaunch,
                )
            })
            .transpose();

        let exp_run_debug = exp_run_debug.unwrap_or_else(|e| {
            let r_name = run_debug
                .as_ref()
                .map(|r| r.config.name.as_str())
                .unwrap_or("Unknown");
            launch_error.set(Some(format!(
                "Failed to expand variables in run debug definition {r_name}: {e}"
            )));
            None
        });

        if let Some(run_debug) = exp_run_debug {
            if let Some(work_dir) = run_debug.work_dir {
                profile.workdir = Some(work_dir);
            }

            profile.environment = run_debug.env;

            profile.command = Some(run_debug.program);
            profile.arguments = run_debug.args;
        }

        {
            let raw = raw.clone();
            if let Err(err) =
                common.term_tx.send((term_id, TermEvent::NewTerminal(raw)))
            {
                tracing::error!(
                    "the terminal {term_id:?} will show nothing, the thread that \
                     updates terminals has ended: {err}"
                );
            }
            common.proxy.new_terminal(term_id, profile);
        }

        raw
    }

    pub(crate) fn send_keypress(&self, key: &KeyEvent) -> bool {
        if key.modifiers.is_empty()
            && matches!(&key.key, Key::Named(NamedKey::Backspace | NamedKey::Delete))
            && self.delete_input_selection()
        {
            return true;
        }
        if let Some(command) = Self::resolve_key_event(key) {
            self.receive_char(command);
            true
        } else if key.modifiers == Modifiers::ALT
            && matches!(&key.key, Key::Character(_))
        {
            if let Key::Character(c) = &key.key {
                // In terminal emulators, when the Alt key is combined with another character
                // (such as Alt+a), a leading ESC (Escape, ASCII code 0x1B) character is usually
                // sent followed by a sequence of that character. For example,
                // Alt+a sends \x1Ba.
                self.receive_char("\x1b");
                self.receive_char(c.as_str());
            }
            true
        } else {
            false
        }
    }

    /// The keys that delete the selection, when all of it is in the row of the shell's cursor.
    fn input_selection_keys(&self) -> Option<String> {
        if self.mode.get_untracked() != Mode::Terminal {
            return None;
        }
        let raw = self.raw.get_untracked();
        let raw = raw.read();
        let term = &raw.term;
        if !shell_reads_input(term) {
            return None;
        }
        let range = term.selection.as_ref()?.to_range(term)?;
        let cursor = term.grid().cursor.point;
        if range.start.line != cursor.line || range.end.line != cursor.line {
            return None;
        }
        delete_keys(
            cursor.column.0,
            range.start.column.0,
            range.end.column.0,
            input_row_end(term),
        )
    }

    /// Deletes the selection from the shell's input. Returns false when there is none there.
    fn delete_input_selection(&self) -> bool {
        let Some(keys) = self.input_selection_keys() else {
            return false;
        };
        self.raw.get_untracked().write().term.selection = None;
        self.receive_char(&keys);
        true
    }

    pub(crate) fn resolve_key_event(key: &KeyEvent) -> Option<&str> {
        let key = key.clone();

        // Generates a `Modifiers` value to check against.
        macro_rules! modifiers {
            (ctrl) => {
                Modifiers::CONTROL
            };

            (alt) => {
                Modifiers::ALT
            };

            (shift) => {
                Modifiers::SHIFT
            };

            ($mod:ident $(| $($mods:ident)|+)?) => {
                modifiers!($mod) $(| modifiers!($($mods)|+) )?
            };
        }

        // Generates modifier values for ANSI sequences.
        macro_rules! modval {
            (shift) => {
                // 1
                "2"
            };
            (alt) => {
                // 2
                "3"
            };
            (alt | shift) => {
                // 1 + 2
                "4"
            };
            (ctrl) => {
                // 4
                "5"
            };
            (ctrl | shift) => {
                // 1 + 4
                "6"
            };
            (alt | ctrl) => {
                // 2 + 4
                "7"
            };
            (alt | ctrl | shift) => {
                // 1 + 2 + 4
                "8"
            };
        }

        // Generates ANSI sequences to move the cursor by one position.
        macro_rules! term_sequence {
            // Generate every modifier combination (except meta)
            ([all], $evt:ident, $no_mod:literal, $pre:literal, $post:literal) => {
                {
                    term_sequence!([], $evt, $no_mod);
                    term_sequence!([shift, alt, ctrl], $evt, $pre, $post);
                    term_sequence!([alt | shift, ctrl | shift, alt | ctrl], $evt, $pre, $post);
                    term_sequence!([alt | ctrl | shift], $evt, $pre, $post);
                    return None;
                }
            };
            // No modifiers
            ([], $evt:ident, $no_mod:literal) => {
                if $evt.modifiers.is_empty() {
                    return Some($no_mod);
                }
            };
            // A single modifier combination
            ([$($mod:ident)|+], $evt:ident, $pre:literal, $post:literal) => {
                if $evt.modifiers == modifiers!($($mod)|+) {
                    return Some(concat!($pre, modval!($($mod)|+), $post));
                }
            };
            // Break down multiple modifiers into a series of single combination branches
            ([$($($mod:ident)|+),+], $evt:ident, $pre:literal, $post:literal) => {
                $(
                    term_sequence!([$($mod)|+], $evt, $pre, $post);
                )+
            };
        }

        if cfg!(target_os = "macos")
            && let Key::Named(named) = &key.key
            && let Some(keys) = macos_edit_keys(named, key.modifiers)
        {
            return Some(keys);
        }

        match &key.key {
            Key::Character(c) => {
                if key.modifiers == Modifiers::CONTROL {
                    // Convert the character into its index (into a control character).
                    // In essence, this turns `ctrl+h` into `^h`
                    let str = match c.as_str() {
                        "@" => "\x00",
                        "a" => "\x01",
                        "b" => "\x02",
                        "c" => "\x03",
                        "d" => "\x04",
                        "e" => "\x05",
                        "f" => "\x06",
                        "g" => "\x07",
                        "h" => "\x08",
                        "i" => "\x09",
                        "j" => "\x0a",
                        "k" => "\x0b",
                        "l" => "\x0c",
                        "m" => "\x0d",
                        "n" => "\x0e",
                        "o" => "\x0f",
                        "p" => "\x10",
                        "q" => "\x11",
                        "r" => "\x12",
                        "s" => "\x13",
                        "t" => "\x14",
                        "u" => "\x15",
                        "v" => "\x16",
                        "w" => "\x17",
                        "x" => "\x18",
                        "y" => "\x19",
                        "z" => "\x1a",
                        "[" => "\x1b",
                        "\\" => "\x1c",
                        "]" => "\x1d",
                        "^" => "\x1e",
                        "_" => "\x1f",
                        _ => return None,
                    };

                    Some(str)
                } else {
                    None
                }
            }
            Key::Named(NamedKey::Backspace) => {
                Some(if key.modifiers.ctrl() {
                    "\x08" // backspace
                } else if key.modifiers.alt() {
                    "\x1b\x7f"
                } else {
                    "\x7f"
                })
            }

            Key::Named(NamedKey::Tab) => Some("\x09"),
            Key::Named(NamedKey::Enter) => Some("\r"),
            Key::Named(NamedKey::Escape) => Some("\x1b"),

            // The following either expands to `\x1b[X` or `\x1b[1;NX` where N is a modifier value
            Key::Named(NamedKey::ArrowUp) => {
                term_sequence!([all], key, "\x1b[A", "\x1b[1;", "A")
            }
            Key::Named(NamedKey::ArrowDown) => {
                term_sequence!([all], key, "\x1b[B", "\x1b[1;", "B")
            }
            Key::Named(NamedKey::ArrowRight) => {
                term_sequence!([all], key, "\x1b[C", "\x1b[1;", "C")
            }
            Key::Named(NamedKey::ArrowLeft) => {
                term_sequence!([all], key, "\x1b[D", "\x1b[1;", "D")
            }
            Key::Named(NamedKey::Home) => {
                term_sequence!([all], key, "\x1bOH", "\x1b[1;", "H")
            }
            Key::Named(NamedKey::End) => {
                term_sequence!([all], key, "\x1bOF", "\x1b[1;", "F")
            }
            Key::Named(NamedKey::Insert) => {
                term_sequence!([all], key, "\x1b[2~", "\x1b[2;", "~")
            }
            Key::Named(NamedKey::Delete) => {
                term_sequence!([all], key, "\x1b[3~", "\x1b[3;", "~")
            }
            Key::Named(NamedKey::PageUp) => {
                term_sequence!([all], key, "\x1b[5~", "\x1b[5;", "~")
            }
            Key::Named(NamedKey::PageDown) => {
                term_sequence!([all], key, "\x1b[6~", "\x1b[6;", "~")
            }
            _ => None,
        }
    }

    /// Scrolls as far as `event` says. A line of it is a row.
    pub fn wheel_scroll(&self, event: &PointerWheelEvent) {
        let config = self.common.config.get_untracked();
        let step = config.terminal_line_height() as f64;
        let delta = event.scroll_delta(Some(Size::new(step, step)), None).y;
        let raw = self.raw.get_untracked();
        let mut raw = raw.write();
        raw.scroll_delta -= delta;
        let delta = (raw.scroll_delta / step) as i32;
        raw.scroll_delta -= delta as f64 * step;
        if delta != 0 {
            let scroll = alacritty_terminal::grid::Scroll::Delta(delta);
            raw.term.scroll_display(scroll);
        }
    }

    fn toggle_visual(&self, visual_mode: VisualMode) {
        let config = self.common.config.get_untracked();
        if !config.core.modal {
            return;
        }

        match self.mode.get_untracked() {
            Mode::Normal => {
                self.mode.set(Mode::Visual(visual_mode));
                self.visual_mode.set(visual_mode);
            }
            Mode::Visual(_) => {
                if self.visual_mode.get_untracked() == visual_mode {
                    self.mode.set(Mode::Normal);
                } else {
                    self.visual_mode.set(visual_mode);
                }
            }
            _ => (),
        }

        let raw = self.raw.get_untracked();
        let mut raw = raw.write();
        let term = &mut raw.term;
        if !term.mode().contains(TermMode::VI) {
            term.toggle_vi_mode();
        }
        let ty = match visual_mode {
            VisualMode::Normal => SelectionType::Simple,
            VisualMode::Linewise => SelectionType::Lines,
            VisualMode::Blockwise => SelectionType::Block,
        };
        let point = term.renderable_content().cursor.point;
        self.toggle_selection(
            term,
            ty,
            point,
            alacritty_terminal::index::Side::Left,
        );
        if let Some(selection) = term.selection.as_mut() {
            selection.include_all();
        }
    }

    pub(crate) fn toggle_selection(
        &self,
        term: &mut Term<EventProxy>,
        ty: SelectionType,
        point: alacritty_terminal::index::Point,
        side: alacritty_terminal::index::Side,
    ) {
        match &mut term.selection {
            Some(selection) if selection.ty == ty && !selection.is_empty() => {
                term.selection = None;
            }
            Some(selection) if !selection.is_empty() => {
                selection.ty = ty;
            }
            _ => self.start_selection(term, ty, point, side),
        }
    }

    fn start_selection(
        &self,
        term: &mut Term<EventProxy>,
        ty: SelectionType,
        point: alacritty_terminal::index::Point,
        side: alacritty_terminal::index::Side,
    ) {
        term.selection = Some(Selection::new(ty, point, side));
    }

    pub fn new_process(&self, run_debug: Option<RunDebugProcess>) {
        let (width, height) = {
            let raw = self.raw.get_untracked();
            let raw = raw.read();
            let width = raw.term.columns();
            let height = raw.term.screen_lines();
            (width, height)
        };

        let raw = Self::new_raw_terminal(
            &self.workspace,
            self.term_id,
            run_debug.as_ref(),
            None,
            self.common.clone(),
            self.launch_error,
        );

        self.raw.set(raw);
        self.run_debug.set(run_debug);

        let term_size = TermSize::new(width, height);
        self.raw.get_untracked().write().term.resize(term_size);
        self.common
            .proxy
            .terminal_resize(self.term_id, width, height);
    }

    pub fn stop(&self) {
        if let Some(dap_id) = self.run_debug.with_untracked(|x| {
            if let Some(process) = x
                && !process.is_prelaunch
                && process.mode == RunDebugMode::Debug
            {
                return Some(process.config.dap_id);
            }
            None
        }) {
            self.common.proxy.dap_stop(dap_id);
        }
        self.common.proxy.terminal_close(self.term_id);
    }
}

/// [`RunDebugConfig`] with expanded out program/arguments/etc. Used for creating the terminal.
#[derive(Debug, Clone)]
pub(crate) struct ExpandedRunDebug {
    pub work_dir: Option<Url>,
    pub env: Option<HashMap<String, String>>,
    pub program: String,
    pub args: Option<Vec<String>>,
}
impl ExpandedRunDebug {
    pub fn expand(
        workspace: &LapceWorkspace,
        run_debug: &RunDebugConfig,
        is_prelaunch: bool,
    ) -> anyhow::Result<Self> {
        // Get the current working directory variable, which can container ${workspace}
        let work_dir = Self::expand_work_dir(workspace, run_debug);

        let prelaunch = is_prelaunch
            .then_some(run_debug.prelaunch.as_ref())
            .flatten();

        let env = run_debug.env.clone();

        // TODO: replace some variables in the args
        let (program, mut args) =
            if let Some(debug_command) = run_debug.debug_command.as_ref() {
                let mut args = debug_command.to_owned();
                let command = args.first().cloned().unwrap_or_default();
                if !args.is_empty() {
                    args.remove(0);
                }

                let args = if !args.is_empty() { Some(args) } else { None };
                (command, args)
            } else if let Some(prelaunch) = prelaunch {
                (prelaunch.program.clone(), prelaunch.args.clone())
            } else {
                (run_debug.program.clone(), run_debug.args.clone())
            };
        let mut program = if program == "${lapce}" {
            std::env::current_exe()
                .map_err(|e| {
                    anyhow!(
                        "Failed to get current exe for ${{lapce}} run and debug: {e}"
                    )
                })?
                .to_str()
                .ok_or_else(|| anyhow!("Failed to convert ${{lapce}} path to str"))?
                .to_string()
        } else {
            program
        };

        if program.contains("${workspace}")
            && let Some(workspace) = workspace.path.as_ref().and_then(|x| x.to_str())
        {
            program = program.replace("${workspace}", workspace);
        }

        if let Some(args) = &mut args {
            for arg in args {
                // Replace all mentions of ${workspace} with the current workspace path
                if arg.contains("${workspace}")
                    && let Some(workspace) =
                        workspace.path.as_ref().and_then(|x| x.to_str())
                {
                    *arg = arg.replace("${workspace}", workspace);
                }
            }
        }

        Ok(ExpandedRunDebug {
            work_dir,
            env,
            program,
            args,
        })
    }

    fn expand_work_dir(
        workspace: &LapceWorkspace,
        run_debug: &RunDebugConfig,
    ) -> Option<Url> {
        let mut path = run_debug.cwd.clone()?;

        if path.contains("${workspace}")
            && let Some(workspace) = workspace.path.as_ref().and_then(|x| x.to_str())
        {
            path = path.replace("${workspace}", workspace);
        }

        match Url::from_file_path(&path) {
            Ok(url) => Some(url),
            // The error carries nothing.
            Err(()) => {
                tracing::warn!(
                    "the working folder {path:?} of the run configuration {:?} is \
                     not an absolute path and is not used",
                    run_debug.name
                );
                None
            }
        }
    }
}

const ARROW_LEFT: &str = "\x1b[D";
const ARROW_RIGHT: &str = "\x1b[C";
const DELETE_BACKWARD: &str = "\x7f";

/// What macOS text fields do with option and command, as the keys a shell's line editor
/// understands: by word with option, to the end of the line with command.
fn macos_edit_keys(key: &NamedKey, modifiers: Modifiers) -> Option<&'static str> {
    let by_word = modifiers == Modifiers::ALT;
    let by_line = modifiers == Modifiers::META;
    match key {
        NamedKey::ArrowLeft if by_word => Some("\x1bb"),
        NamedKey::ArrowRight if by_word => Some("\x1bf"),
        NamedKey::Delete if by_word => Some("\x1bd"),
        NamedKey::ArrowLeft if by_line => Some("\x01"),
        NamedKey::ArrowRight if by_line => Some("\x05"),
        NamedKey::Backspace if by_line => Some("\x15"),
        NamedKey::Delete if by_line => Some("\x0b"),
        _ => None,
    }
}

/// Whether the shell reads what is typed, and not a program that takes the whole screen or
/// the mouse.
pub(super) fn shell_reads_input(term: &Term<EventProxy>) -> bool {
    !term
        .mode()
        .intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE | TermMode::VI)
}

/// The column after the last one of the cursor's row that the input can reach: after its
/// last character, or the cursor when it is further.
pub(super) fn input_row_end(term: &Term<EventProxy>) -> usize {
    let cursor = term.grid().cursor.point;
    let row = &term.grid()[cursor.line];
    let text_end = (0..term.columns())
        .rev()
        .find(|column| row[Column(*column)].c != ' ')
        .map_or(0, |column| column + 1);
    text_end.max(cursor.column.0)
}

/// The arrow keys that take the shell's cursor from column `from` to column `to` of its row.
pub(super) fn cursor_keys(from: usize, to: usize) -> String {
    if to < from {
        ARROW_LEFT.repeat(from - to)
    } else {
        ARROW_RIGHT.repeat(to - from)
    }
}

/// The keys that delete columns `start..=end` of the cursor's row: the cursor goes after the
/// last of them, then deletes backward once for each. Columns from `row_end` on are left out,
/// and `None` means none is left.
fn delete_keys(
    cursor: usize,
    start: usize,
    end: usize,
    row_end: usize,
) -> Option<String> {
    let after = (end + 1).min(row_end);
    if after <= start {
        return None;
    }
    let mut keys = cursor_keys(cursor, after);
    keys.push_str(&DELETE_BACKWARD.repeat(after - start));
    Some(keys)
}

#[cfg(test)]
mod tests {
    use floem::ui_events::keyboard::{Modifiers, NamedKey};

    use super::{cursor_keys, delete_keys, macos_edit_keys};

    #[test]
    fn option_moves_and_deletes_by_word() {
        let alt = Modifiers::ALT;
        assert_eq!(macos_edit_keys(&NamedKey::ArrowLeft, alt), Some("\x1bb"));
        assert_eq!(macos_edit_keys(&NamedKey::ArrowRight, alt), Some("\x1bf"));
        assert_eq!(macos_edit_keys(&NamedKey::Delete, alt), Some("\x1bd"));
    }

    #[test]
    fn command_moves_and_deletes_to_the_end_of_the_line() {
        let meta = Modifiers::META;
        assert_eq!(macos_edit_keys(&NamedKey::ArrowLeft, meta), Some("\x01"));
        assert_eq!(macos_edit_keys(&NamedKey::ArrowRight, meta), Some("\x05"));
        assert_eq!(macos_edit_keys(&NamedKey::Backspace, meta), Some("\x15"));
        assert_eq!(macos_edit_keys(&NamedKey::Delete, meta), Some("\x0b"));
    }

    #[test]
    fn other_keys_and_modifiers_are_left_to_the_terminal() {
        let none = Modifiers::empty();
        assert_eq!(macos_edit_keys(&NamedKey::ArrowLeft, none), None);
        assert_eq!(macos_edit_keys(&NamedKey::ArrowUp, Modifiers::ALT), None);
        assert_eq!(macos_edit_keys(&NamedKey::Backspace, Modifiers::ALT), None);
        assert_eq!(
            macos_edit_keys(&NamedKey::ArrowLeft, Modifiers::ALT | Modifiers::SHIFT),
            None
        );
    }

    #[test]
    fn the_cursor_goes_left_or_right_one_key_for_each_column() {
        assert_eq!(cursor_keys(5, 2), "\x1b[D\x1b[D\x1b[D");
        assert_eq!(cursor_keys(2, 4), "\x1b[C\x1b[C");
        assert_eq!(cursor_keys(3, 3), "");
    }

    #[test]
    fn a_selection_is_deleted_backward_from_its_end() {
        // `echo hello` with the cursor after it, `hello` (columns 5 to 9) selected.
        assert_eq!(
            delete_keys(10, 5, 9, 10).as_deref(),
            Some("\x7f\x7f\x7f\x7f\x7f")
        );
        // The cursor before the selection goes right first.
        assert_eq!(
            delete_keys(0, 2, 3, 10).as_deref(),
            Some("\x1b[C\x1b[C\x1b[C\x1b[C\x7f\x7f")
        );
        // The cursor after it goes left first.
        assert_eq!(
            delete_keys(10, 2, 3, 10).as_deref(),
            Some("\x1b[D\x1b[D\x1b[D\x1b[D\x1b[D\x1b[D\x7f\x7f")
        );
    }

    #[test]
    fn a_selection_past_the_end_of_the_input_deletes_only_what_is_there() {
        assert_eq!(delete_keys(4, 2, 30, 4).as_deref(), Some("\x7f\x7f"));
        assert_eq!(delete_keys(4, 10, 30, 4), None);
    }
}
