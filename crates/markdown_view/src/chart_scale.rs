//! The numbers of a chart: its axis, and how they are written.

use markdown::{Chart, ChartKind};

/// The axis the values of a chart are measured on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Axis {
    /// The marks from the lowest to the highest, at least two.
    pub ticks: Vec<f64>,
    step: f64,
}

/// About how many steps an axis has.
const STEPS: f64 = 4.0;

/// Values further from zero than this are at the end of the axis.
const LARGEST: f64 = 1e300;

impl Axis {
    /// The axis for all values of `chart`. Bars are measured from zero. Lines
    /// are too, unless their changes would hardly show.
    pub(crate) fn of(chart: &Chart) -> Self {
        let values = || {
            let all = chart.series.iter().flat_map(|series| &series.values);
            all.copied().filter(|value| value.is_finite())
        };
        let low = values().fold(f64::INFINITY, f64::min);
        let high = values().fold(f64::NEG_INFINITY, f64::max);
        if low > high {
            return Self::over(0.0, 1.0);
        }
        let is_far_from_zero = low.signum() == high.signum()
            && high - low < 0.5 * low.abs().max(high.abs());
        if chart.kind == ChartKind::Line && is_far_from_zero && high > low {
            Self::over(low, high)
        } else {
            Self::over(low.min(0.0), high.max(0.0))
        }
    }

    /// An axis with round marks from `low` or lower to `high` or higher.
    fn over(low: f64, high: f64) -> Self {
        let (low, high) = (low.max(-LARGEST), high.min(LARGEST));
        let is_flat = high - low < 1.0 / LARGEST;
        let high = if is_flat {
            low + low.abs().max(1.0)
        } else {
            high
        };
        let rough = (high - low) / STEPS;
        let unit = 10f64.powf(rough.log10().floor());
        let step = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|factor| factor * unit)
            .find(|step| *step >= rough * 0.999)
            .unwrap_or(10.0 * unit);
        let first = (low / step + 1e-9).floor();
        let last = (high / step - 1e-9).ceil().max(first + 1.0);
        let count = (last - first).min(4.0 * STEPS) as usize;
        let ticks = (0..=count)
            // Adding zero makes a zero of a negative zero.
            .map(|index| (first + index as f64) * step + 0.0)
            .collect();
        Self { ticks, step }
    }

    /// Where a value is between the lowest mark (0) and the highest (1).
    pub(crate) fn position(&self, value: f64) -> f64 {
        let (low, high) = (self.ticks[0], self.ticks[self.ticks.len() - 1]);
        ((value - low) / (high - low)).clamp(0.0, 1.0)
    }

    /// The text of a mark.
    pub(crate) fn label(&self, tick: f64) -> String {
        let highest = self
            .ticks
            .iter()
            .fold(0f64, |high, tick| high.max(tick.abs()));
        let (divisor, suffix) = match highest {
            high if high >= 1e15 => return format!("{tick:e}"),
            high if high >= 1e9 => (1e9, "B"),
            high if high >= 1e6 => (1e6, "M"),
            high if high >= 1e4 => (1e3, "K"),
            _ => (1.0, ""),
        };
        let step = self.step / divisor;
        let decimals = (-step.log10().floor()).clamp(0.0, 12.0) as usize;
        let number = grouped(&format!("{:.decimals$}", tick / divisor));
        if tick == 0.0 {
            "0".to_string()
        } else {
            format!("{number}{suffix}")
        }
    }
}

/// A value as it is written in full: `1,234.5`.
pub(crate) fn number(value: f64) -> String {
    if !value.is_finite() {
        return "\u{2013}".to_string();
    }
    if value.abs() >= 1e15 || (value != 0.0 && value.abs() < 1e-4) {
        return format!("{value:e}");
    }
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    grouped(if text == "-0" { "0" } else { text })
}

/// Commas between the thousands of a number.
fn grouped(number: &str) -> String {
    let (sign, digits) = match number.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", number),
    };
    let (whole, fraction) = match digits.find('.') {
        Some(point) => digits.split_at(point),
        None => (digits, ""),
    };
    let mut out = String::from(sign);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out + fraction
}

/// The values at one label: `June: plan 1.5, review 0.5 USD`.
pub(crate) fn values_text(chart: &Chart, index: usize) -> String {
    let is_only = chart.series.len() == 1;
    let values: Vec<String> = chart
        .series
        .iter()
        .map(|series| {
            let value = series.values.get(index).copied().unwrap_or(f64::NAN);
            let name = if is_only { "" } else { &series.name };
            format!("{name} {}", number(value)).trim().to_string()
        })
        .collect();
    let label = chart.labels.get(index).map_or("", String::as_str);
    let unit = chart.unit.as_deref().unwrap_or_default();
    let text = format!("{label}: {} {unit}", values.join(", "));
    text.trim_end().to_string()
}

/// How many places along the horizontal axis a chart has.
pub(crate) fn places(chart: &Chart) -> usize {
    let values = chart.series.iter().map(|series| series.values.len());
    values.chain([chart.labels.len()]).max().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use markdown::ChartSeries;

    use super::*;

    fn chart(kind: ChartKind, values: &[f64]) -> Chart {
        Chart {
            kind,
            title: None,
            unit: Some("USD".into()),
            labels: vec!["June".into(), "July".into()],
            series: vec![ChartSeries {
                name: "plan".into(),
                values: values.to_vec(),
            }],
        }
    }

    fn labels(kind: ChartKind, values: &[f64]) -> Vec<String> {
        let axis = Axis::of(&chart(kind, values));
        axis.ticks.iter().map(|tick| axis.label(*tick)).collect()
    }

    #[test]
    fn an_axis_has_round_marks_around_the_values() {
        let bar = |values: &[f64]| labels(ChartKind::Bar, values);
        assert_eq!(bar(&[1.5, 2.25]), ["0", "1", "2", "3"]);
        assert_eq!(bar(&[0.1, 0.35]), ["0", "0.1", "0.2", "0.3", "0.4"]);
        assert_eq!(bar(&[-3.0, 8.0]), ["-5", "0", "5", "10"]);
        assert_eq!(bar(&[3000.0]), ["0", "1,000", "2,000", "3,000"]);
        assert_eq!(bar(&[45_000.0]), ["0", "20K", "40K", "60K"]);
        assert_eq!(bar(&[]), ["0", "0.5", "1.0"]);
        assert_eq!(bar(&[0.0, 0.0]), bar(&[]));
    }

    #[test]
    fn a_line_far_from_zero_does_not_start_there() {
        assert_eq!(
            labels(ChartKind::Line, &[101.0, 108.0]),
            ["100", "102", "104", "106", "108"]
        );
        assert_eq!(labels(ChartKind::Line, &[1.0, 8.0])[0], "0");
        assert_eq!(labels(ChartKind::Bar, &[101.0, 108.0])[0], "0");
    }

    #[test]
    fn no_values_break_the_axis() {
        for values in [
            &[f64::NAN, f64::INFINITY][..],
            &[f64::MAX, f64::MIN],
            &[f64::MIN_POSITIVE],
            &[1e300, 1e-300],
            &[-5.0],
            &[7.0, 7.0],
        ] {
            for kind in [ChartKind::Bar, ChartKind::Line] {
                let axis = Axis::of(&chart(kind, values));
                assert!(
                    (2..=17).contains(&axis.ticks.len()),
                    "{values:?}: {axis:?}"
                );
                assert!(
                    axis.ticks.windows(2).all(|pair| pair[0] < pair[1]),
                    "{values:?}: {axis:?}"
                );
                for value in values.iter().filter(|value| value.is_finite()) {
                    let position = axis.position(*value);
                    assert!((0.0..=1.0).contains(&position), "{value} {axis:?}");
                }
                axis.ticks.iter().for_each(|tick| {
                    axis.label(*tick);
                });
            }
        }
    }

    #[test]
    fn numbers_are_written_in_full() {
        assert_eq!(number(1234.5), "1,234.5");
        assert_eq!(number(-1_000_000.0), "-1,000,000");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(f64::NAN), "\u{2013}");
        let mut chart = chart(ChartKind::Bar, &[1.5]);
        assert_eq!(values_text(&chart, 0), "June: 1.5 USD");
        chart.series.push(ChartSeries {
            name: "review".into(),
            values: vec![2.0, 3.0],
        });
        assert_eq!(values_text(&chart, 1), "July: plan \u{2013}, review 3 USD");
        assert_eq!(places(&chart), 2);
    }
}
