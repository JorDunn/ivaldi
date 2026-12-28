//! The rules of `integer` and `decimal`, which share their range and step.

use std::fmt::Display;

use toml::de::DeValue;

use super::super::Kind;
use super::super::table::{Report, Table, integer};

pub(super) const STEP_START: &str = "step-start";
/// The first schema that has [`STEP_START`].
pub(super) const STEP_START_SCHEMA: i64 = 2;

/// The keys that both number types have.
struct Numbers<T> {
    default: Option<T>,
    min: Option<T>,
    max: Option<T>,
    step: T,
    step_start: Option<T>,
    unit: Option<String>,
}

/// Reads the keys with `convert`, and checks how the numbers fit each other.
fn read_numbers<T: Copy + Default + PartialOrd + Display>(
    report: &mut Report,
    table: &Table,
    expected: &str,
    convert: fn(&DeValue) -> Option<T>,
    default_step: T,
) -> Numbers<T> {
    let mut number = |key| table.read(report, key, expected, convert);
    let (min, max) = (number("min"), number("max"));
    let (step, default) = (number("step"), number("default"));
    // In an older schema it is an unknown key, which says all there is to say.
    let step_start = (report.schema >= STEP_START_SCHEMA)
        .then(|| table.read(report, STEP_START, expected, convert))
        .flatten();
    let unit = table.text(report, "unit");

    let empty_range = matches!((min, max), (Some(min), Some(max)) if min >= max);
    if empty_range {
        report.add(table.offset_of("min"), "`min` must be lower than `max`");
    }
    if step.is_some_and(|step| step <= T::default()) {
        report.add(table.offset_of("step"), "`step` must be above 0");
    }
    if table.get("default").is_some() && step_start.is_some() {
        report.add(
            table.offset_of(STEP_START),
            "`step-start` cannot be used together with `default`",
        );
    }
    // Neither is compared with a range that is itself wrong.
    for (key, value) in [("default", default), (STEP_START, step_start)] {
        let Some(value) = value.filter(|_| !empty_range) else {
            continue;
        };
        if let Some(min) = min.filter(|&min| value < min) {
            report.add(
                table.offset_of(key),
                format!("`{key}` is below `min`, which is {min}"),
            );
        } else if let Some(max) = max.filter(|&max| value > max) {
            report.add(
                table.offset_of(key),
                format!("`{key}` is above `max`, which is {max}"),
            );
        }
    }
    Numbers {
        default,
        min,
        max,
        step: step.unwrap_or(default_step),
        step_start,
        unit,
    }
}

fn whole(value: &DeValue) -> Option<i64> {
    value.as_integer().and_then(integer)
}

/// An integer or a float, but not `inf` or `nan`.
fn finite(value: &DeValue) -> Option<f64> {
    let number = match value {
        // An integer beyond 2^53 is rounded, which no setting comes near.
        DeValue::Integer(number) => integer(number)? as f64,
        DeValue::Float(number) => number.as_str().parse().ok()?,
        _ => return None,
    };
    number.is_finite().then_some(number)
}

pub(super) fn read_integer(report: &mut Report, table: &Table) -> Option<Kind> {
    let Numbers {
        default,
        min,
        max,
        step,
        step_start,
        unit,
    } = read_numbers(report, table, "an integer", whole, 1);
    Some(Kind::Integer {
        default,
        min,
        max,
        step,
        step_start,
        unit,
    })
}

pub(super) fn read_decimal(report: &mut Report, table: &Table) -> Option<Kind> {
    let Numbers {
        default,
        min,
        max,
        step,
        step_start,
        unit,
    } = read_numbers(report, table, "a finite number", finite, 0.1);
    Some(Kind::Decimal {
        default,
        min,
        max,
        step,
        step_start,
        unit,
    })
}
