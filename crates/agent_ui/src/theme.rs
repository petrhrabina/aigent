//! Colours and fonts of the panel.

use std::rc::Rc;

use floem::peniko::Color;

/// Everything the panel's views take from the host's theme.
///
/// The views read it through a [`ThemeFn`], inside style closures, so a
/// theme function that reads signals restyles the panel when they change.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentTheme {
    /// Background of the whole panel.
    pub panel_background: Color,
    /// Text of agent messages.
    pub message_foreground: Color,
    /// Text of user messages.
    pub user_message_foreground: Color,
    /// Background of the user message box.
    pub user_message_background: Color,
    /// Border of the user message box.
    pub user_message_border: Color,
    /// Default text (titles, buttons, the input).
    pub text: Color,
    /// Secondary text (thoughts, hints, status).
    pub dim_text: Color,
    /// Borders and separators.
    pub border: Color,
    /// Accent (running state, focus, the primary button).
    pub accent: Color,
    /// Errors and failed tool calls.
    pub error: Color,
    /// Warnings and pending permission requests.
    pub warning: Color,
    /// Completed tool calls and allowed permissions.
    pub success: Color,
    /// Background of tool call, plan and thought cards.
    pub tool_card_background: Color,
    /// Background of code and tool output.
    pub code_background: Color,
    /// Background of the input box.
    pub input_background: Color,
    /// Background of ordinary buttons.
    pub button_background: Color,
    /// Text of ordinary buttons.
    pub button_foreground: Color,
    /// Background of the primary button (Send).
    pub primary_button_background: Color,
    /// Text of the primary button.
    pub primary_button_foreground: Color,
    /// Background of a hovered button or row.
    pub hover_background: Color,
    /// Background of a pressed button or row.
    pub active_background: Color,
    /// Font family list of ordinary text (CSS syntax); `None` for the
    /// toolkit's default.
    pub font_family: Option<String>,
    /// Font family list of code and tool output; `None` for the default.
    pub mono_font_family: Option<String>,
    /// Size of ordinary text.
    pub font_size: f32,
    /// Size of secondary text and code.
    pub small_font_size: f32,
}

/// The reactive source of the theme. Called often: return a shared value.
pub type ThemeFn = Rc<dyn Fn() -> Rc<AgentTheme>>;

fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl AgentTheme {
    /// The dark default (the colours of the "One Dark" based user theme).
    pub fn dark() -> Self {
        Self {
            panel_background: rgb(0x282C34),
            message_foreground: rgb(0xA9AFBC),
            user_message_foreground: rgb(0xE1C65E),
            user_message_background: rgb(0x282C34),
            user_message_border: rgb(0x33373E),
            text: rgb(0xDCE0E5),
            dim_text: rgb(0xA9AFBC),
            border: rgb(0x464B57),
            accent: rgb(0xFCD34D),
            error: rgb(0xD07277),
            warning: rgb(0xDEC184),
            success: rgb(0xA1C181),
            tool_card_background: rgb(0x2F343E),
            code_background: rgb(0x21252B),
            input_background: rgb(0x21252B),
            button_background: rgb(0x363C46),
            button_foreground: rgb(0xDCE0E5),
            primary_button_background: rgb(0xFCD34D),
            primary_button_foreground: rgb(0x282C34),
            hover_background: rgb(0x3B414D),
            active_background: rgb(0x454A56),
            font_family: None,
            mono_font_family: Some("monospace".to_string()),
            font_size: 13.0,
            small_font_size: 12.0,
        }
    }

    /// The light default.
    pub fn light() -> Self {
        Self {
            panel_background: rgb(0xFAFAFA),
            message_foreground: rgb(0x383A41),
            user_message_foreground: rgb(0x8A6A00),
            user_message_background: rgb(0xFFFFFF),
            user_message_border: rgb(0xDCDCDD),
            text: rgb(0x242529),
            dim_text: rgb(0x6A6B73),
            border: rgb(0xC9C9CA),
            accent: rgb(0xB58900),
            error: rgb(0xD36151),
            warning: rgb(0xA48819),
            success: rgb(0x669F59),
            tool_card_background: rgb(0xF0F0F1),
            code_background: rgb(0xEBEBEC),
            input_background: rgb(0xFFFFFF),
            button_background: rgb(0xE6E6E7),
            button_foreground: rgb(0x242529),
            primary_button_background: rgb(0xB58900),
            primary_button_foreground: rgb(0xFFFFFF),
            hover_background: rgb(0xDFDFE0),
            active_background: rgb(0xD3D3D4),
            font_family: None,
            mono_font_family: Some("monospace".to_string()),
            font_size: 13.0,
            small_font_size: 12.0,
        }
    }

    /// A [`ThemeFn`] that always returns this theme.
    pub fn into_fn(self) -> ThemeFn {
        let theme = Rc::new(self);
        Rc::new(move || theme.clone())
    }
}

impl Default for AgentTheme {
    fn default() -> Self {
        Self::dark()
    }
}
