//! The fonts and type sizes of the user's theme: the three families, the line height, the
//! case of labels, and a part for each type role. [`values`](super::values) saves what a
//! row changes.
//!
//! A role has five values, so its part starts closed. Every number is chosen with a
//! slider between fixed limits, and [`limited`] holds what comes in to the same limits.

use std::collections::HashSet;

use iced::keyboard::key::Named;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Space, column, container, row, slider};
use iced::{Center, Element, Fill};
use ivaldi::store::{Error, Key, Written};
use midgard::fonts::FontFamilies;
use midgard::theme::schema::{Case, FamilyRole};
use midgard::theme::{MAX_TEXT_SIZE, TypeRole};
use midgard::widget::text::TextTier;
use midgard::widget::{self, SettingsRow, text};
use midgard::{Theme, style};
use toml::Value;

use super::super::{CHROME, segments};
use super::values::Values;
use super::{FAILURE, Message, Row, origin, words};
use crate::focus::focusable;
use crate::notice;

/// The families, by their key in `[families]` and a plain name.
const FAMILIES: [(&str, &str); 3] = [
    ("ui", "Interface font"),
    ("display", "Display font"),
    ("mono", "Fixed-width font"),
];

/// The choices of a role's family.
const ROLE_FAMILIES: &[(&str, &str)] = &[("ui", "UI"), ("display", "Display"), ("mono", "Mono")];

const CASES: &[(&str, &str)] = &[("none", "As written"), ("upper", "Upper")];

/// The fields of a type role, with a plain name.
const FIELDS: [(&str, &str); 5] = [
    ("family", "Family"),
    ("size", "Size"),
    ("weight", "Weight"),
    ("tracking", "Tracking"),
    ("case", "Case"),
];

/// The smallest size of text in the bar that Midgard allows.
const BAR_FLOOR: f64 = 13.0;

/// The limits of a number, and what one press of an arrow key changes.
#[derive(Clone, Copy)]
struct Range {
    min: f64,
    max: f64,
    step: f64,
}

/// The limits of the number under `key`. `None` for a key that holds no number.
fn range(key: &Key) -> Option<Range> {
    let names: Vec<&str> = key.names().collect();
    let range = |min, max, step| Some(Range { min, max, step });
    let largest = f64::from(MAX_TEXT_SIZE);
    match names.as_slice() {
        // The library refuses a size under 1 and over `MAX_TEXT_SIZE`.
        ["type", "bar", "size"] => range(BAR_FLOOR, largest, 0.5),
        ["type", "metrics", "line_height"] => range(0.5, 3.0, 0.05),
        ["type", _, "size"] => range(1.0, largest, 0.5),
        ["type", _, "weight"] => range(100.0, 900.0, 100.0),
        ["type", _, "tracking"] => range(-0.2, 0.5, 0.005),
        _ => None,
    }
}

/// A number as a theme file would have it: a whole one without a point.
fn number(value: f64) -> Value {
    // Takes off what the steps of a slider add in the last places.
    let value = (value * 10_000.0).round() / 10_000.0;
    if value.fract() == 0.0 {
        Value::Integer(value as i64)
    } else {
        Value::Float(value)
    }
}

fn as_number(value: &Value) -> Option<f64> {
    value
        .as_float()
        .or_else(|| value.as_integer().map(|whole| whole as f64))
}

/// The value to save for `key` when `value` is chosen: a number inside its limits. `None`
/// for what is no number where one is needed. Other keys keep their value.
pub fn limited(key: &Key, value: Value) -> Option<Value> {
    let Some(Range { min, max, .. }) = range(key) else {
        return Some(value);
    };
    let chosen = as_number(&value).filter(|chosen| !chosen.is_nan())?;
    Some(number(chosen.clamp(min, max)))
}

/// Whether `key` belongs to this editor.
pub fn is_type(key: &Key) -> bool {
    matches!(key.names().next(), Some("families" | "type" | "motifs"))
}

fn role_of(name: &str) -> Option<TypeRole> {
    TypeRole::ALL.into_iter().find(|role| role.key() == name)
}

fn family_key(family: FamilyRole) -> &'static str {
    match family {
        FamilyRole::Ui => "ui",
        FamilyRole::Display => "display",
        FamilyRole::Mono => "mono",
    }
}

fn case_key(case: Case) -> &'static str {
    match case {
        Case::None => "none",
        Case::Upper => "upper",
    }
}

/// A number of the theme, without the places that widening from `f32` adds.
fn exact(value: f32) -> Value {
    number(value.to_string().parse().unwrap_or(f64::from(value)))
}

/// What the apps draw for `key`.
fn drawn(written: &Written, key: &Key) -> Option<Value> {
    let typography = written.typography();
    let names: Vec<&str> = key.names().collect();
    let text = |value: &str| Value::String(value.to_owned());
    Some(match names.as_slice() {
        ["families", "ui"] => text(&typography.families.ui),
        ["families", "display"] => text(&typography.families.display),
        ["families", "mono"] => text(&typography.families.mono),
        ["motifs", "label_case"] => text(case_key(written.label_case())),
        ["type", "metrics", "line_height"] => exact(typography.line_height),
        ["type", role, field] => {
            let style = typography.role(role_of(role)?);
            match *field {
                "family" => text(family_key(style.family)),
                "size" => exact(style.size),
                "weight" => Value::Integer(style.weight.into()),
                "tracking" => exact(style.tracking),
                "case" => text(case_key(style.case)),
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// What the row of `key` knows, if this editor has a row for it.
pub fn row_of(written: &Written, key: &Key) -> Option<Row> {
    let drawn = drawn(written, key)?;
    let names: Vec<&str> = key.names().collect();
    // What the user's file writes can go if the base theme has it, or if the theme may
    // leave it out.
    let optional = matches!(names.last(), Some(&("tracking" | "case" | "label_case")));
    let resettable = optional || written.base_has([names[0], names[1]]);
    Some(Row {
        in_file: written.own(key).is_some(),
        drawn,
        key: key.clone(),
        resettable,
    })
}

/// The id of the part of the page with the row of `key`.
pub fn row_id(key: &Key) -> String {
    format!("theme-type:{key}")
}

/// Whether the row of `key` is on the page.
pub fn is_shown(written: &Written, open: &HashSet<TypeRole>, key: &Key) -> bool {
    let mut names = key.names();
    let closed = names.next() == Some("type")
        && names
            .next()
            .and_then(role_of)
            .is_some_and(|role| !open.contains(&role));
    is_type(key) && !closed && row_of(written, key).is_some()
}

fn role_name(role: TypeRole) -> &'static str {
    match role {
        TypeRole::Clock => "Clock",
        TypeRole::Title => "Title",
        TypeRole::Heading => "Heading",
        TypeRole::DialogTitle => "Dialog title",
        TypeRole::Section => "Section heading",
        TypeRole::InputLarge => "Large input",
        TypeRole::Body => "Body",
        TypeRole::BodyStrong => "Strong body",
        TypeRole::Bar => "Bar",
        TypeRole::Secondary => "Secondary",
        TypeRole::Meta => "Details",
        TypeRole::Label => "Label",
        TypeRole::Keycap => "Key cap",
        TypeRole::Code => "Code",
        TypeRole::Date => "Date",
    }
}

/// What the rows are drawn from.
pub struct View<'a> {
    pub theme: &'a Theme,
    pub id: &'a str,
    pub written: &'a Written,
    pub values: &'a Values,
    pub open: &'a HashSet<TypeRole>,
    pub fonts: Option<&'a FontFamilies>,
    /// The failed save, and the key to show it at.
    pub failure: Option<(&'a Error, &'a Key)>,
}

/// The section of the user's theme, or nothing for another one.
pub fn all<'a>(view: Option<View<'a>>) -> Element<'a, Message> {
    let Some(view) = view else {
        return Space::new().into();
    };
    let theme = view.theme;
    let title = |says: &'static str| {
        text::role(theme, CHROME, TypeRole::Section, TextTier::Primary, says)
            .width(Fill)
            .wrapping(Wrapping::WordOrGlyph)
    };
    let mut list = column![
        title("Fonts and type sizes"),
        words(
            theme,
            "Tracking is saved, but the apps do not draw it yet.".to_owned()
        ),
    ]
    .spacing(theme.sizes.pill_gap);
    for (family, name) in FAMILIES {
        list = list.push(row_view(&view, Key::new(["families", family]), name));
    }
    let line = Key::new(["type", "metrics", "line_height"]);
    list = list.push(row_view(&view, line, "Line height"));
    let case = Key::new(["motifs", "label_case"]);
    list = list.push(row_view(&view, case, "Case of section labels"));
    for role in TypeRole::ALL {
        list = list.push(role_view(&view, role));
    }
    list.into()
}

fn role_view(view: &View, role: TypeRole) -> Element<'static, Message> {
    let theme = view.theme;
    let open = view.open.contains(&role);
    let name = role_name(role);
    let toggle = Message::ToggleRole(role);
    let label = if open { "Hide" } else { "Show" };
    let button = widget::pill_button(theme, CHROME, label, Some(toggle.clone()), false);
    let heading = text::role(
        theme,
        CHROME,
        TypeRole::BodyStrong,
        TextTier::Primary,
        format!("{name} ({})", role.key()),
    )
    .width(Fill)
    .wrapping(Wrapping::WordOrGlyph);
    let line = row![heading, focusable(theme, CHROME, toggle, button)]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center);
    let rows: Element<'static, Message> = if open {
        let mut rows = Column::new().spacing(theme.sizes.pill_gap);
        for (field, name) in FIELDS {
            let key = Key::new(["type", role.key(), field]);
            rows = rows.push(row_view(view, key, name));
        }
        rows.into()
    } else {
        Space::new().into()
    };
    column![line, rows].spacing(theme.sizes.pill_gap).into()
}

fn row_view(view: &View, key: Key, name: &'static str) -> Element<'static, Message> {
    let theme = view.theme;
    let Some(Row {
        in_file,
        drawn,
        resettable,
        ..
    }) = row_of(view.written, &key)
    else {
        return Space::new().into();
    };
    let value = view.values.shown(view.id, &key).unwrap_or(&drawn);
    let set = {
        let (id, key) = (view.id.to_owned(), key.clone());
        move |value: Value| Message::Set {
            theme: id.clone(),
            key: key.clone(),
            value,
        }
    };
    let control = control(view, &key, value, set);
    let written = view.values.is_written(view.id, &key, in_file);
    let reset = Message::Reset {
        theme: view.id.to_owned(),
        key: key.clone(),
    };
    let press = widget::pill_button(
        theme,
        CHROME,
        "Reset",
        (written && resettable).then(|| reset.clone()),
        false,
    );
    let mine = view.values.is_written(view.id, &key, false).then_some(true);
    let source = origin(view.written, &key, mine, true);
    let controls = row![control, focusable(theme, CHROME, reset, press)]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center);
    // A slider takes the width that is left. The other controls keep their own, so in a
    // narrow window Reset goes under them.
    let controls: Element<'static, Message> = if range(&key).is_some() {
        controls.into()
    } else {
        controls.wrap().into()
    };
    let line = widget::settings_row(
        theme,
        CHROME,
        SettingsRow {
            label: name.into(),
            help: Some(format!("{key} · {source}").into()),
            ..SettingsRow::default()
        },
        controls,
    );
    let failure = view.failure.filter(|(_, failed)| **failed == key);
    let note = notice::failure(theme, failure.map(|f| f.0), Message::DismissFailure);
    let note = match failure {
        Some(_) => container(note).id(FAILURE).into(),
        None => note,
    };
    container(column![line, note]).id(row_id(&key)).into()
}

/// The control for the value of `key`.
fn control(
    view: &View,
    key: &Key,
    value: &Value,
    set: impl Fn(Value) -> Message + Clone + 'static,
) -> Element<'static, Message> {
    let theme = view.theme;
    let text = value.as_str().unwrap_or_default();
    let last = key.names().last().unwrap_or_default();
    if key.names().next() == Some("families") {
        return widget::font_picker(theme, CHROME, text, view.fonts, move |family| {
            set(Value::String(family))
        });
    }
    if let Some(range) = range(key) {
        let unit = if last == "size" { " px" } else { "" };
        let unit = if last == "tracking" { " em" } else { unit };
        return number_control(theme, range, as_number(value), unit, set);
    }
    let options = if last == "family" {
        ROLE_FAMILIES
    } else {
        CASES
    };
    let selected = options.iter().find(|(option, _)| *option == text);
    let selected = selected.map_or("", |(option, _)| option);
    segments(theme, options, &selected, move |chosen: &str| {
        set(Value::String(chosen.to_owned()))
    })
}

/// A slider for a number, which is one stop of the Tab key, and the number beside it.
fn number_control(
    theme: &Theme,
    Range { min, max, step }: Range,
    now: Option<f64>,
    unit: &'static str,
    set: impl Fn(Value) -> Message + Clone + 'static,
) -> Element<'static, Message> {
    let now = now.unwrap_or(min);
    // The slider counts in steps, so that it lands on round numbers.
    let at = move |value: f64| (value / step).round() as i32;
    let by_slider = set.clone();
    let control = slider(at(min)..=at(max), at(now.clamp(min, max)), move |steps| {
        by_slider(number(f64::from(steps) * step))
    })
    .width(Fill)
    .style(style::slider::rest(theme, CHROME));
    let control = widget::focus_stop(theme, CHROME, control, move |key| {
        let next = match key {
            Named::ArrowLeft | Named::ArrowDown => now - step,
            Named::ArrowRight | Named::ArrowUp => now + step,
            Named::PageDown => now - 10.0 * step,
            Named::PageUp => now + 10.0 * step,
            Named::Home => min,
            Named::End => max,
            _ => return None,
        };
        Some(set(number(next.clamp(min, max))))
    });
    let says = match number(now) {
        Value::Integer(whole) => format!("{whole}{unit}"),
        other => format!("{}{unit}", as_number(&other).unwrap_or_default()),
    };
    row![control, text::secondary(theme, CHROME, says)]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center)
        .into()
}
