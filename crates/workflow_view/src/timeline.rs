//! The bars on the time axis, common to the Observatory and the detail of an agent.

use std::time::Duration;

use domain::Call;
use gpui_kit::component::{ActiveTheme, tooltip::Tooltip};
use gpui_kit::*;
use ui::{dollars, seconds, tool_color, verdict};

/// The part of the run the axis shows.
#[derive(Clone, Copy)]
pub struct Range {
    pub start: Duration,
    pub length: Duration,
}

impl Range {
    /// Where on the axis a time lies, 0 is the start and 1 the end.
    pub fn position(&self, time: Duration) -> f32 {
        if self.length.is_zero() {
            return 0.;
        }
        ((time.as_secs_f64() - self.start.as_secs_f64()) / self.length.as_secs_f64())
            as f32
    }

    /// Round times for the labels of the axis, at most six.
    pub(crate) fn ticks(&self) -> Vec<Duration> {
        const NICE: [u64; 11] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800];
        let length = self.length.as_secs_f64();
        let every = NICE
            .into_iter()
            .find(|every| length / *every as f64 <= 6.)
            .unwrap_or(3600);
        let end = self.start + self.length;

        (self.start.as_secs().div_ceil(every)..)
            .map(|ix| Duration::from_secs(ix * every))
            // A label at the right edge would overflow.
            .take_while(|tick| *tick < end)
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
    // The text does not fit into a shorter bar, the verdict is then seen in the detail of the
    // agent.
    let is_wide = range.position(end) - range.position(start) > 0.06;
    let label = if is_wide {
        verdict(call.verdict)
    } else {
        String::new()
    };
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
        .px_1()
        .rounded(px(2.))
        .overflow_hidden()
        .bg(color)
        .text_size(px(10.))
        .line_height(px(12.))
        .text_color(cx.theme().background)
        .whitespace_nowrap()
        .child(label)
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
