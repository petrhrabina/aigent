//! The state of a thread as an icon, for each list of threads in the window.

use gpui_kit::component::{ActiveTheme, Icon, IconName};
use gpui_kit::{App, Styled, assets};
use thread::ThreadStatus;

pub fn thread_icon(status: ThreadStatus, cx: &App) -> Icon {
    let theme = cx.theme();
    match status {
        ThreadStatus::Idle => Icon::new(IconName::SquareTerminal),
        ThreadStatus::Working => {
            Icon::new(assets::IconName::LoaderCircle).text_color(theme.info)
        }
        ThreadStatus::Waiting => {
            Icon::new(assets::IconName::MessageCircleQuestionMark)
                .text_color(theme.warning)
        }
        ThreadStatus::Failed => {
            Icon::new(IconName::CircleX).text_color(theme.danger)
        }
    }
}
