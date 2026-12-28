//! The threads of the project, over the transcript, to open one, rename it or archive it.

use chrono::{DateTime, Utc};
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    peniko::Color,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    taffy::FlexWrap,
    views::{Decorators, Label, Scroll, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, dim_label, text_button, wrap},
};
use crate::{
    input::InputHandle,
    theme::AgentTheme,
    threads::{ThreadInfo, ThreadState},
};

/// The width a title has at least before the rest of its row goes under it.
const TITLE: f32 = 130.0;

pub(crate) fn thread_menu(
    cx: &Cx,
    title_input: InputHandle,
) -> impl IntoView + use<> {
    let data = cx.data.clone();
    let theme = cx.theme.clone();
    let is_open = data.menu_open;
    let project = {
        let data = data.clone();
        move || data.threads.project(data.cwd())
    };

    let list = {
        let data = data.clone();
        let cx = cx.clone();
        Stack::vertical()
            .keyed_children(
                move || {
                    // Nothing is built for a menu nobody sees.
                    let infos =
                        is_open.get().then(|| data.threads.infos(data.cwd()));
                    let renaming = data.renaming.get().map(|renaming| renaming.id);
                    let row = |info: ThreadInfo| {
                        let renames = renaming.as_ref() == Some(&info.thread.id);
                        (info, renames)
                    };
                    infos
                        .unwrap_or_default()
                        .into_iter()
                        .map(row)
                        .collect::<Vec<_>>()
                },
                // A row that changes is built again, there are few of them.
                |(info, renames)| format!("{info:?} {renames}"),
                move |(info, renames)| match renames {
                    true => rename_row(&title_input, &cx),
                    false => row(info, &cx),
                },
            )
            .style(|s| s.flex_col().width_full().min_width(0.0))
    };

    let note = {
        let project = project.clone();
        let theme = theme.clone();
        Label::new(move || {
            let project = project();
            match project.error {
                Some(error) => error,
                None if project.loading => "Loading…".to_string(),
                None if project.threads.is_empty() => "No threads yet.".to_string(),
                None => String::new(),
            }
        })
        .style(move |s| {
            let theme = theme();
            s.color(theme.dim_text)
                .padding(10.0)
                .text_wrap()
                .min_width(0.0)
        })
    };
    let more = {
        let data = data.clone();
        let more = text_button(
            "Show More",
            "Show older threads",
            &theme,
            ButtonKind::Plain,
            || false,
            move || data.list_threads(data.cwd(), true),
        );
        let has_more = move || {
            let project = project();
            project.next.is_some() && !project.loading
        };
        wrap(more)
            .style(move |s| s.padding(10.0).apply_if(!has_more(), |s| s.hide()))
    };

    let content = Stack::vertical()
        .children((list, note, more))
        .style(|s| s.flex_col().width_full().min_width(0.0));
    Scroll::new(content)
        .accessible_label("Threads")
        .style(move |s| {
            let theme = theme();
            s.absolute()
                .inset(0.0)
                .size_full()
                .background(theme.panel_background)
                .apply_if(!is_open.get(), |s| s.hide())
        })
}

/// What the list says about a thread, as a word and as a sign.
fn state(
    info: &ThreadInfo,
    theme: &AgentTheme,
) -> (&'static str, &'static str, Color) {
    match info.state() {
        ThreadState::Failed => ("failed", "●", theme.error),
        ThreadState::Waiting => ("waiting", "●", theme.warning),
        ThreadState::Working => ("working", "●", theme.accent),
        ThreadState::Unread => ("unread", "●", theme.success),
        ThreadState::Idle => ("idle", "", theme.dim_text),
    }
}

fn row(info: ThreadInfo, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    let data = cx.data.clone();
    let thread = info.thread.clone();
    let title = thread.title.clone();
    let (word, sign, _) = state(&info, &theme());

    let sign = {
        let theme = theme.clone();
        let info = info.clone();
        Label::new(sign).style(move |s| {
            let color = state(&info, &theme()).2;
            s.width(16.0).color(color).selectable(false)
        })
    };
    let open = {
        let data = data.clone();
        let (cwd, id) = (thread.cwd.clone(), thread.id.clone());
        text_button(
            &title,
            format!("Open {title}"),
            &theme,
            ButtonKind::Ghost,
            || false,
            move || {
                data.open_thread(&cwd, &id);
                data.menu_open.set(false);
            },
        )
        .style(move |s| {
            // In a narrow column what is after it goes under it.
            s.flex_grow(1.0)
                .flex_basis(TITLE)
                .min_width(0.0)
                .justify_start()
                .text_ellipsis()
                .apply_if(info.unread, |s| s.font_bold())
        })
    };
    let time = dim_label(thread_age(&thread.updated_at, Utc::now()), &theme)
        .style(|s| s.selectable(false).flex_shrink(0.0));
    let small = |name: &str, does: &str, action: Box<dyn Fn()>| {
        let dim = theme.clone();
        text_button(name, does, &theme, ButtonKind::Ghost, || false, action)
            .accessible_label(format!("{name} {title}"))
            .style(move |s| {
                let theme = dim();
                s.padding_horiz(4.0)
                    .flex_shrink(0.0)
                    .color(theme.dim_text)
                    .font_size(theme.small_font_size)
            })
    };
    let rename = {
        let (data, thread) = (data.clone(), thread.clone());
        small(
            "Rename",
            "Give the thread another name",
            Box::new(move || data.start_rename(&thread)),
        )
    };
    let archive = {
        let (cwd, id) = (thread.cwd.clone(), thread.id.clone());
        let data = data.clone();
        small(
            "Archive",
            "Take the thread off the list",
            Box::new(move || data.archive_thread(&cwd, &id)),
        )
    };
    let about = Stack::horizontal()
        .children((time, rename, archive))
        .style(|s| {
            s.flex_row()
                .flex_wrap(FlexWrap::Wrap)
                .items_center()
                .min_width(0.0)
                .gap(4.0)
        });
    let active = data.active;
    let row_theme = theme.clone();
    Stack::horizontal()
        .children((sign, open, about))
        .accessible_role(Role::Group)
        .accessible_label(format!("{title} ({word})"))
        .style(move |s| {
            let theme = row_theme();
            let is_active =
                active.get().id.with(|id| *id == Some(thread.id.clone()));
            s.flex_row()
                .flex_wrap(FlexWrap::Wrap)
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(4.0)
                .padding_horiz(10.0)
                .padding_vert(2.0)
                .apply_if(is_active, |s| s.background(theme.active_background))
                .hover(|s| s.background(theme.hover_background))
        })
        .into_any()
}

fn rename_row(input: &InputHandle, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    wrap((input.view)())
        .style(move |s| {
            let theme = theme();
            s.width_full()
                .margin_vert(2.0)
                .border(1.0)
                .border_radius(4.0)
                .border_color(theme.accent)
                .background(theme.input_background)
        })
        .into_any()
}

/// How long before `now` a thread did something at `time`, in a few characters.
pub fn thread_age(time: &str, now: DateTime<Utc>) -> String {
    let Ok(time) = DateTime::parse_from_rfc3339(time) else {
        return String::new();
    };
    let ago = now.signed_duration_since(time);
    match (ago.num_minutes(), ago.num_hours(), ago.num_days()) {
        (..1, _, _) => "now".to_string(),
        (minutes, 0, _) => format!("{minutes} min"),
        (_, hours, 0) => format!("{hours} h"),
        (_, _, days @ ..30) => format!("{days} d"),
        _ => time.format("%Y-%m-%d").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};

    use super::thread_age;

    #[test]
    fn the_age_of_a_thread_is_short() {
        let now: DateTime<Utc> = "2026-07-31T12:00:00Z".parse().unwrap();
        let ages = [
            ("2026-07-31T11:59:40.123Z", "now"),
            // The clocks may differ.
            ("2026-07-31T12:01:00.000Z", "now"),
            ("2026-07-31T11:15:00.000Z", "45 min"),
            ("2026-07-31T02:00:00.000Z", "10 h"),
            ("2026-07-29T02:00:00.000Z", "2 d"),
            ("2026-01-02T02:00:00.000Z", "2026-01-02"),
            ("soon", ""),
        ];
        for (time, expected) in ages {
            assert_eq!(thread_age(time, now), expected, "{time}");
        }
    }
}
