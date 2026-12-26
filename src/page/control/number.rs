//! The rules of `integer` and `decimal`, which share their range and step.

use std::fmt::Display;

use toml::de::DeValue;

use super::super::Kind;
use super::super::table::{Report, Table, integer};

/// The keys that both number types have.
struct Numbers<T> {
    default: Option<T>,
    min: Option<T>,
    max: Option<T>,
    step: T,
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
    let unit = table.text(report, "unit");

    let empty_range = matches!((min, max), (Some(min), Some(max)) if min >= max);
    if empty_range {
        report.add(table.offset_of("min"), "`min` must be lower than `max`");
    }
    if step.is_some_and(|step| step <= T::default()) {
        report.add(table.offset_of("step"), "`step` must be above 0");
    }
    // A default is not compared with a range that is itself wrong.
    if let Some(default) = default.filter(|_| !empty_range) {
        if let Some(min) = min.filter(|&min| default < min) {
            report.add(
                table.offset_of("default"),
                format!("`default` is below `min`, which is {min}"),
            );
        } else if let Some(max) = max.filter(|&max| default > max) {
            report.add(
                table.offset_of("default"),
                format!("`default` is above `max`, which is {max}"),
            );
        }
    }
    Numbers {
        default,
        min,
        max,
        step: step.unwrap_or(default_step),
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
        unit,
    } = read_numbers(report, table, "an integer", whole, 1);
    Some(Kind::Integer {
        default,
        min,
        max,
        step,
        unit,
    })
}

pub(super) fn read_decimal(report: &mut Report, table: &Table) -> Option<Kind> {
    let Numbers {
        default,
        min,
        max,
        step,
        unit,
    } = read_numbers(report, table, "a finite number", finite, 0.1);
    Some(Kind::Decimal {
        default,
        min,
        max,
        step,
        unit,
    })
}
