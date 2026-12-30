//! The bars on the time axis, common to the Observatory and the detail of an agent.

use crate::tools::tool_color;
use std::time::Duration;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnyElement, App, Div, Hsla, InteractiveElement, IntoElement,
    StatefulInteractiveElement, Styled, div, px, relative,
};
use ui::{dollars, seconds};
use workflow::Call;

/// The part of the run the axis shows.
#[derive(Clone, Copy)]
pub struct Range {
    pub start: Duration,
    pub length: Duration,
}

impl Range {
    /// Where on the axis a time lies, 0 is the start and 1 the end.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "it is a place on the screen, from zero to one"
    )]
    pub fn position(&self, time: Duration) -> f32 {
        if self.length.is_zero() {
            return 0.;
        }
        ((time.as_secs_f64() - self.start.as_secs_f64()) / self.length.as_secs_f64())
            as f32
    }

    /// Round times for the labels of the axis, at most six.
    pub(crate) fn ticks(&self) -> Vec<Duration> {
        const NICE: [u32; 11] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800];
        let length = self.length.as_secs_f64();
        let every = NICE
            .into_iter()
            .find(|every| length / f64::from(*every) <= 6.)
            .unwrap_or(3600);
        let every = u64::from(every);
        let end = self.start + self.length;

        let first = self.start.as_secs().div_ceil(every);
        (first..=end.as_secs() / every)
            .map(|ix| Duration::from_secs(ix * every))
            // A label at the right edge would overflow.
            .filter(|tick| *tick < end)
            .collect()
    }

    /// An element from `from` to `to`, even the shortest can be seen.
    pub fn bar(&self, from: Duration, to: Duration) -> Div {
        let (from, to) = (self.position(from), self.position(to));
        div()
            .absolute()
            .left(relative(from))
            .w(relative((to - from).max(0.)))
            .min_w(px(2.))
    }
}

/// A call of an agent: a coloured bar and below it a strip of tools.
pub(crate) fn call_bar(
    call: &Call,
    range: Range,
    color: Hsla,
    cx: &App,
) -> Vec<AnyElement> {
    let (start, end) = (call.start, call.end());
    let tip = format!(
        "{} · {} · {} tools",
        seconds(call.elapsed),
        dollars(call.cost_usd),
        call.tools.len()
    );

    let bar = range
        .bar(start, end)
        .id(("call", start.as_micros() as usize))
        .top(px(4.))
        .h(px(12.))
        .rounded(px(2.))
        .bg(color)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));

    let tools = call.tools.iter().map(|tool| {
        range
            .bar(tool.start, tool.start + tool.elapsed)
            .top(px(18.))
            .h(px(3.))
            .bg(tool_color(tool.tool, cx))
            .into_any_element()
    });

    std::iter::once(bar.into_any_element())
        .chain(tools)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::Range;
    use std::time::Duration;

    #[test]
    fn ticks_are_round_and_inside_the_range() {
        let ticks = |start, length| -> Vec<u64> {
            Range {
                start: Duration::from_secs(start),
                length: Duration::from_secs(length),
            }
            .ticks()
            .iter()
            .map(Duration::as_secs)
            .collect()
        };

        assert_eq!(ticks(0, 21), [0, 5, 10, 15, 20]);
        assert_eq!(ticks(6, 4), [6, 7, 8, 9]);
        assert_eq!(ticks(0, 2052), [0, 600, 1200, 1800]);
    }
}
