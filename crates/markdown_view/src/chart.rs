//! Bar and line charts.

use std::{any::Any, rc::Rc};

use floem::{
    AnyView, IntoView, ParentView, View, ViewId, accesskit,
    context::{EventCx, PaintCx, UpdateCx},
    event::{Event, EventPropagation, listener},
    kurbo::{
        BezPath, Cap, Circle, Join, Line, Point, Rect, RoundedRect, Size, Stroke,
    },
    peniko::Color,
    prelude::Renderer,
    reactive::{RwSignal, SignalGet, SignalUpdate, UpdaterEffect},
    taffy::FlexWrap,
    text::{Attrs, AttrsList, TextLayout},
    ui_events::pointer::PointerEvent,
    views::{Decorators, Empty, Label, Stack},
};
use markdown::{Chart, ChartKind};

use crate::{
    chart_scale::{Axis, number, places, values_text},
    ctx::{Ctx, Resolved},
    inline::InlineText,
    styled::{TextKind, plain_text_label, text_view},
};

/// The widest a bar is.
const BAR_WIDTH: f64 = 24.0;
/// The space between two bars of one place.
const BAR_GAP: f64 = 2.0;
/// The part of its place that bars take at most.
const BARS_SHARE: f64 = 0.8;
/// Rounding of the end of a bar.
const BAR_RADIUS: f64 = 4.0;
const LINE_WIDTH: f64 = 2.0;
const DOT_RADIUS: f64 = 4.0;
/// With more places than this, a line has dots only where it is pointed at.
const MOST_DOTS: usize = 12;
/// Space between the text of an axis and the plot.
const LABEL_GAP: f64 = 8.0;
/// Text size relative to body text.
const TEXT_SCALE: f32 = 0.8;
/// Height of the plot in lines of text.
const HEIGHT: f32 = 14.0;
/// Width at which a chart stops growing, in ems.
const MAX_WIDTH: f32 = 50.0;

/// A chart with its title, legend and plot. The values at the pointer are
/// written out above the plot.
pub(crate) fn chart_view(ctx: &Ctx, chart: &Chart) -> AnyView {
    let theme = ctx.theme;
    let chart = Rc::new(chart.clone());
    let pointed: RwSignal<Option<usize>> = RwSignal::new(None);

    let mut children: Vec<AnyView> = Vec::new();
    if let Some(title) = &chart.title {
        children.push(text_view(
            ctx,
            InlineText::plain(title.clone()),
            TextKind::ChartTitle,
            None,
            true,
        ));
    }
    if chart.series.len() > 1 {
        children.push(legend(ctx, &chart));
    }
    let values = {
        let chart = chart.clone();
        Label::new(move || match pointed.get() {
            Some(index) => values_text(&chart, index),
            None => chart.unit.clone().unwrap_or_default(),
        })
        .style(move |s| {
            let theme = theme.get();
            let theme = &theme.theme;
            let size = theme.font_size * TEXT_SCALE;
            s.font_size(size)
                .min_height(size * theme.line_height)
                .max_width_full()
                .text_ellipsis()
                .color(if pointed.get().is_some() {
                    theme.text
                } else {
                    theme.dim_text
                })
        })
        .debug_name("MarkdownChartValues")
    };
    children.push(values.into_any());
    children.push(
        Plot::new(chart.clone(), pointed, move || theme.get())
            .style(move |s| {
                s.width_full().height(theme.get().theme.font_size * HEIGHT)
            })
            .on_event_cont(listener::PointerLeave, move |_, _| {
                if pointed.get_untracked().is_some() {
                    pointed.set(None);
                }
            })
            .into_any(),
    );

    let name = chart.title.clone().unwrap_or_else(|| "Chart".to_string());
    let data: Vec<String> = (0..places(&chart))
        .map(|index| values_text(&chart, index))
        .collect();
    let data = data.join("; ");
    Stack::vertical()
        .children(children)
        .style(move |s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .max_width(theme.get().theme.font_size * MAX_WIDTH)
                .gap(4.0)
        })
        .semantics(move |node| {
            node.set_role(accesskit::Role::Figure);
            node.set_label(name.as_str());
            node.set_value(data.as_str());
        })
        .debug_name("MarkdownChart")
        .into_any()
}

/// The name of every series next to its colour.
fn legend(ctx: &Ctx, chart: &Chart) -> AnyView {
    let theme = ctx.theme;
    let entries: Vec<AnyView> = chart
        .series
        .iter()
        .enumerate()
        .map(|(index, series)| {
            let mark = Empty::new().style(move |s| {
                let color = theme.get().theme.series_color(index);
                s.size(10.0, 10.0)
                    .border_radius(3.0)
                    .flex_shrink(0.0)
                    .background(color)
            });
            Stack::horizontal()
                .children((mark, plain_text_label(ctx, series.name.clone())))
                .style(|s| s.flex_row().items_center().gap(5.0))
                .into_any()
        })
        .collect();
    Stack::horizontal()
        .children(entries)
        .style(|s| {
            s.flex_row()
                .flex_wrap(FlexWrap::Wrap)
                .width_full()
                .min_width(0.0)
                .column_gap(14.0)
                .row_gap(2.0)
        })
        .debug_name("MarkdownChartLegend")
        .into_any()
}

/// A text at its place.
struct Written {
    layout: TextLayout,
    at: Point,
}

/// Where everything in the plot is, for one size and look.
struct Drawn {
    size: Size,
    /// The part of the view the marks are in.
    area: Rect,
    /// Width of one place on the horizontal axis.
    place: f64,
    texts: Vec<Written>,
    grid: Vec<f64>,
    baseline: f64,
    /// The bars with the colour of each and whether it reaches upwards.
    bars: Vec<(Rect, Color, bool)>,
    /// The points of each line, `None` where a value is missing.
    lines: Vec<(Vec<Option<Point>>, Color)>,
}

/// The axes and marks of a chart.
struct Plot {
    id: ViewId,
    chart: Rc<Chart>,
    look: Rc<Resolved>,
    pointed: RwSignal<Option<usize>>,
    drawn: Option<Drawn>,
}

impl Plot {
    fn new(
        chart: Rc<Chart>,
        pointed: RwSignal<Option<usize>>,
        look: impl Fn() -> Rc<Resolved> + 'static,
    ) -> Self {
        let id = ViewId::new();
        let look = UpdaterEffect::new(look, move |look| id.update_state(look));
        Self {
            id,
            chart,
            look,
            pointed,
            drawn: None,
        }
    }

    fn text(&self, text: &str, color: Color) -> TextLayout {
        let mut attrs = Attrs::new()
            .color(color)
            .font_size(self.look.theme.font_size * TEXT_SCALE);
        if !self.look.prose.is_empty() {
            attrs = attrs.family(&self.look.prose);
        }
        TextLayout::new_with_text(text, AttrsList::new(attrs), None)
    }

    fn draw(&self, size: Size) -> Drawn {
        let theme = &self.look.theme;
        let chart = &*self.chart;
        let axis = Axis::of(chart);
        let places = places(chart);
        let mut texts = Vec::new();

        let marks: Vec<(f64, TextLayout)> = axis
            .ticks
            .iter()
            .map(|tick| (*tick, self.text(&axis.label(*tick), theme.dim_text)))
            .collect();
        let line = marks.first().map_or(0.0, |(_, text)| text.size().height);
        let widest = marks
            .iter()
            .map(|(_, text)| text.size().width)
            .fold(0.0, f64::max);
        // Above the plot is room for the value of the highest bar.
        let top = line + 2.0;
        let area = Rect::new(
            widest + LABEL_GAP,
            top,
            size.width.max(widest + LABEL_GAP + 1.0),
            (size.height - line - LABEL_GAP).max(top + 1.0),
        );
        let y = |value: f64| area.y1 - axis.position(value) * area.height();
        let grid: Vec<f64> = marks.iter().map(|(tick, _)| y(*tick)).collect();
        for ((_, layout), y) in marks.into_iter().zip(&grid) {
            let size = layout.size();
            texts.push(Written {
                layout,
                at: Point::new(widest - size.width, y - size.height / 2.0),
            });
        }

        let place = area.width() / places.max(1) as f64;
        let middle = |index: usize| area.x0 + (index as f64 + 0.5) * place;
        let labels: Vec<TextLayout> = chart
            .labels
            .iter()
            .map(|label| self.text(label, theme.dim_text))
            .collect();
        let widest = labels
            .iter()
            .map(|text| text.size().width)
            .fold(0.0, f64::max);
        // When they do not fit next to each other, only some are there.
        let every = ((widest + LABEL_GAP) / place).ceil().max(1.0) as usize;
        for (index, layout) in labels.into_iter().enumerate().step_by(every) {
            let width = layout.size().width;
            let x = (middle(index) - width / 2.0)
                .min(size.width - width)
                .max(0.0);
            texts.push(Written {
                layout,
                at: Point::new(x, area.y1 + LABEL_GAP),
            });
        }

        let baseline = y(0.0);
        let mut bars = Vec::new();
        let mut lines = Vec::new();
        match chart.kind {
            ChartKind::Bar => {
                let count = chart.series.len().max(1) as f64;
                let gaps = BAR_GAP * (count - 1.0);
                let width =
                    ((place * BARS_SHARE - gaps) / count).clamp(1.0, BAR_WIDTH);
                let all = width * count + gaps;
                let mut values = Vec::new();
                for (series_index, series) in chart.series.iter().enumerate() {
                    let color = theme.series_color(series_index);
                    for (index, value) in series.values.iter().enumerate() {
                        if !value.is_finite() {
                            continue;
                        }
                        let x = middle(index) - all / 2.0
                            + series_index as f64 * (width + BAR_GAP);
                        let tip = y(*value);
                        let rect = Rect::new(
                            x,
                            tip.min(baseline),
                            x + width,
                            tip.max(baseline),
                        );
                        bars.push((rect, color, *value >= 0.0));
                        values.push((rect, *value));
                    }
                }
                // Values are written at the bars when all of them fit.
                let room = if chart.series.len() == 1 {
                    place - 4.0
                } else {
                    width + BAR_GAP
                };
                // The smallest text is wider than this.
                if room > line / 2.0 {
                    let written: Vec<Written> = values
                        .into_iter()
                        .map(|(bar, value)| {
                            let layout = self.text(&number(value), theme.text);
                            let size = layout.size();
                            let x = bar.center().x - size.width / 2.0;
                            let y = if value >= 0.0 {
                                bar.y0 - size.height - 1.0
                            } else {
                                bar.y1 + 1.0
                            };
                            Written {
                                layout,
                                at: Point::new(x, y),
                            }
                        })
                        .collect();
                    if written.iter().all(|text| text.layout.size().width <= room) {
                        texts.extend(written);
                    }
                }
            }
            ChartKind::Line => {
                for (series_index, series) in chart.series.iter().enumerate() {
                    let points = series
                        .values
                        .iter()
                        .enumerate()
                        .map(|(index, value)| {
                            let is_there = value.is_finite();
                            is_there.then(|| Point::new(middle(index), y(*value)))
                        })
                        .collect();
                    lines.push((points, theme.series_color(series_index)));
                }
            }
        }
        Drawn {
            size,
            area,
            place,
            texts,
            grid,
            baseline,
            bars,
            lines,
        }
    }

    /// The place on the horizontal axis at `point`.
    fn place_at(&self, point: Point) -> Option<usize> {
        let drawn = self.drawn.as_ref()?;
        let index = (point.x - drawn.area.x0) / drawn.place;
        (index >= 0.0 && index < places(&self.chart) as f64)
            .then_some(index as usize)
    }
}

/// A bar with the end that is not at the baseline rounded.
fn bar_shape(bar: Rect, upwards: bool) -> RoundedRect {
    let radius = BAR_RADIUS.min(bar.width() / 2.0).min(bar.height());
    if upwards {
        bar.to_rounded_rect((radius, radius, 0.0, 0.0))
    } else {
        bar.to_rounded_rect((0.0, 0.0, radius, radius))
    }
}

/// The path through the points, broken where one is missing.
fn line_shape(points: &[Option<Point>]) -> BezPath {
    let mut path = BezPath::new();
    let mut is_open = false;
    for point in points {
        match point {
            Some(point) if is_open => path.line_to(*point),
            Some(point) => path.move_to(*point),
            None => {}
        }
        is_open = point.is_some();
    }
    path
}

impl View for Plot {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "MarkdownChartPlot".into()
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        if let Ok(look) = state.downcast::<Rc<Resolved>>() {
            self.look = *look;
            self.drawn = None;
            self.id.request_paint();
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if let Event::Pointer(PointerEvent::Move(update)) = &cx.event {
            let place = self.place_at(update.current.logical_point());
            if self.pointed.get_untracked() != place {
                self.pointed.set(place);
                self.id.request_paint();
            }
        }
        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let size = self.id.layout_rect_in_parent().size();
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        if self.drawn.as_ref().is_none_or(|drawn| drawn.size != size) {
            self.drawn = Some(self.draw(size));
        }
        let Some(drawn) = &self.drawn else {
            return;
        };
        let theme = &self.look.theme;
        let pointed = self.pointed.get_untracked();
        let Rect { x0, y0, x1, y1 } = drawn.area;

        if let Some(index) = pointed {
            let left = x0 + index as f64 * drawn.place;
            let band = Rect::new(left, y0, left + drawn.place, y1);
            cx.fill(&band, theme.inline_code_background, 0.0);
        }
        let hairline = Stroke::new(1.0);
        for y in &drawn.grid {
            cx.stroke(&Line::new((x0, *y), (x1, *y)), theme.rule, &hairline);
        }
        for (bar, color, upwards) in &drawn.bars {
            if bar.height() > 0.0 {
                cx.fill(&bar_shape(*bar, *upwards), *color, 0.0);
            }
        }
        if !drawn.bars.is_empty() {
            let y = drawn.baseline;
            cx.stroke(&Line::new((x0, y), (x1, y)), theme.dim_text, &hairline);
        }
        let stroke = Stroke::new(LINE_WIDTH)
            .with_caps(Cap::Round)
            .with_join(Join::Round);
        for (points, color) in &drawn.lines {
            cx.stroke(&line_shape(points), *color, &stroke);
        }
        for (points, color) in &drawn.lines {
            for (index, point) in points.iter().enumerate() {
                let Some(point) = point else {
                    continue;
                };
                if points.len() <= MOST_DOTS || pointed == Some(index) {
                    // The ring keeps dots over each other apart.
                    let ring = Circle::new(*point, DOT_RADIUS + 2.0);
                    cx.fill(&ring, theme.background, 0.0);
                    cx.fill(&Circle::new(*point, DOT_RADIUS), *color, 0.0);
                }
            }
        }
        for text in &drawn.texts {
            text.layout.draw(cx, text.at);
        }
    }
}
