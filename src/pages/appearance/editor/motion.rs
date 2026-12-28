//! The motion of the user's theme: the duration and the easing of each transition that a
//! theme has, the travel and scale of popovers, and the scale of the wake.
//! [`values`](super::values) saves what a row changes. What may animate, the behaviour
//! timings, the semaphore's breathing and the popover rules are Midgard's, so nothing here
//! has them.
//!
//! The rows show what the theme files say, also while reduced motion is on: apps then play
//! none of it, which the section says.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use iced::widget::text::Wrapping;
use iced::widget::{Column, Space, column};
use iced::{Element, Fill};
use ivaldi::store::{Key, Written};
use midgard::theme::schema::Easing;
use midgard::theme::{Motion, Transition, TypeRole};
use midgard::widget::text;
use midgard::widget::text::TextTier;
use toml::Value;

use super::super::CHROME;
use super::{
    Message, Range, Row, Shown, as_number, exact, line, noted, number_control, opener, or_space,
    words,
};
use crate::pages::form::Offer;
use crate::pages::form::view::menu;

const DURATION_AND_EASING: &[&str] = &["duration", "easing"];

/// The transitions of `[motion]`, with a plain name and the values that each one has.
const TRANSITIONS: [(&str, &str, &[&str]); 6] = [
    ("hover", "Hover color changes", DURATION_AND_EASING),
    (
        "popover",
        "Popovers and the launcher",
        &["duration", "easing", "travel", "scale"],
    ),
    (
        "wake",
        "Waking the lock and login screens",
        &["duration", "easing", "scale"],
    ),
    ("toast_in", "Notifications arriving", DURATION_AND_EASING),
    ("toast_out", "Notifications leaving", DURATION_AND_EASING),
    ("flash", "Flashes", DURATION_AND_EASING),
];

/// The values that a theme file accepts for an easing, with a plain name.
static EASINGS: LazyLock<[Offer; 5]> = LazyLock::new(|| {
    [
        (Easing::Linear, "Linear"),
        (Easing::Ease, "Ease"),
        (Easing::EaseIn, "Ease in"),
        (Easing::EaseOut, "Ease out"),
        (Easing::EaseInOut, "Ease in and out"),
    ]
    .map(|(easing, label)| Offer {
        value: Some(Value::String(easing_key(easing).to_owned())),
        label: label.to_owned(),
    })
});

// The limits of the sliders. libmidgard 2.7.0 exports none: a duration has none, and it
// refuses a travel past its private `MAX_LENGTH` (1000) and a scale past its private
// `MAX_SCALE` (10). These are narrower, so that a pointer can choose the usual values. A
// value that the file has past them stays until the user changes that value.
const MAX_DURATION: f64 = 2000.0;
const MAX_TRAVEL: f64 = 32.0;
const MIN_SCALE: f64 = 0.5;
const MAX_SCALE: f64 = 1.5;

/// The limits of the number under `key`. `None` for a key that holds no number here.
pub(super) fn range(key: &Key) -> Option<Range> {
    let names: Vec<&str> = key.names().collect();
    let range = |min, max, step| {
        Some(Range {
            min,
            max,
            step,
            beyond: None,
        })
    };
    match names.as_slice() {
        ["motion", _, "duration"] => range(0.0, MAX_DURATION, 10.0),
        ["motion", _, "travel"] => range(0.0, MAX_TRAVEL, 1.0),
        ["motion", _, "scale"] => range(MIN_SCALE, MAX_SCALE, 0.01),
        _ => None,
    }
}

/// Whether `key` belongs to this editor.
pub fn is_motion(key: &Key) -> bool {
    key.names().next() == Some("motion")
}

fn easing_key(easing: Easing) -> &'static str {
    match easing {
        Easing::Linear => "linear",
        Easing::Ease => "ease",
        Easing::EaseIn => "ease-in",
        Easing::EaseOut => "ease-out",
        Easing::EaseInOut => "ease-in-out",
    }
}

fn transition<'a>(motion: &'a Motion, name: &str) -> Option<&'a Transition> {
    Some(match name {
        "hover" => &motion.hover,
        "popover" => &motion.popover,
        "wake" => &motion.wake,
        "toast_in" => &motion.toast_in,
        "toast_out" => &motion.toast_out,
        "flash" => &motion.flash,
        _ => return None,
    })
}

/// What the theme files say for `key`, if this editor offers it.
fn drawn(written: &Written, key: &Key) -> Option<Value> {
    let names: Vec<&str> = key.names().collect();
    let ["motion", name, field] = names.as_slice() else {
        return None;
    };
    let (_, _, fields) = TRANSITIONS.iter().find(|(of, ..)| of == name)?;
    if !fields.contains(field) {
        return None;
    }
    let of = transition(written.motion(), name)?;
    Some(match *field {
        "duration" => Value::Integer(of.duration.into()),
        "easing" => Value::String(easing_key(of.easing).to_owned()),
        "travel" => exact(of.travel),
        "scale" => exact(of.scale),
        _ => return None,
    })
}

/// What the row of `key` knows, if this editor has a row for it.
pub fn row_of(written: &Written, key: &Key) -> Option<Row> {
    let drawn = drawn(written, key)?;
    let names: Vec<&str> = key.names().collect();
    // A theme may leave these out. The others can go only if the base theme has them.
    let optional = matches!(names.last(), Some(&("travel" | "scale")));
    Some(Row {
        in_file: written.own(key).is_some(),
        drawn,
        key: key.clone(),
        resettable: optional || written.base_has([names[0], names[1]]),
    })
}

/// The id of the part of the page with the row of `key`.
pub fn row_id(key: &Key) -> String {
    format!("theme-motion:{key}")
}

/// Whether the row of `key` is on the page.
pub fn is_shown(written: &Written, open: &BTreeSet<&str>, key: &Key) -> bool {
    let name = key.names().nth(1);
    is_motion(key) && name.is_some_and(|name| open.contains(name)) && row_of(written, key).is_some()
}

/// What the rows are drawn from.
pub struct View<'a> {
    pub(super) shown: Shown<'a>,
    pub open: &'a BTreeSet<&'static str>,
}

/// The section of the user's theme, or nothing for another one.
pub fn all<'a>(view: Option<View<'a>>) -> Element<'a, Message> {
    let Some(view) = view else {
        return Space::new().into();
    };
    let theme = view.shown.theme;
    let title = text::role(
        theme,
        CHROME,
        TypeRole::Section,
        TextTier::Primary,
        "Motion",
    )
    .width(Fill)
    .wrapping(Wrapping::WordOrGlyph);
    // The app's own theme follows the choice and the system, so it says what apps do.
    let reduced = theme.reduce_motion.then(|| {
        let says = "Reduced motion is on, so these values are saved but not played.";
        words(theme, says.to_owned())
    });
    let mut list = column![title, or_space(reduced)].spacing(theme.sizes.pill_gap);
    for (name, says, fields) in TRANSITIONS {
        list = list.push(transition_view(&view, name, says, fields));
    }
    list.into()
}

fn transition_view(
    view: &View,
    name: &'static str,
    says: &str,
    fields: &[&str],
) -> Element<'static, Message> {
    let theme = view.shown.theme;
    let heading = format!("{says} ({name})");
    let open = view.open.contains(name);
    opener(theme, heading, open, Message::ToggleMotion(name), || {
        let mut rows = Column::new().spacing(theme.sizes.pill_gap);
        for field in fields {
            rows = rows.push(row_view(view, Key::new(["motion", name, field])));
        }
        rows.into()
    })
}

fn row_view(view: &View, key: Key) -> Element<'static, Message> {
    let shown = view.shown;
    let Some(row) = row_of(shown.written, &key) else {
        return Space::new().into();
    };
    let value = shown.values.shown(shown.id, &key).unwrap_or(&row.drawn);
    let (name, unit) = match key.names().last() {
        Some("duration") => ("Duration", " ms"),
        Some("travel") => ("Travel", " px"),
        Some("scale") => ("Start scale", ""),
        _ => ("Easing", ""),
    };
    let set = shown.set(&key);
    let control = match range(&key) {
        Some(range) => number_control(shown.theme, range, as_number(value), unit, set),
        None => {
            let at = EASINGS
                .iter()
                .position(|offer| offer.value.as_ref() == Some(value));
            let other = value.as_str().unwrap_or_default().to_owned();
            let now = value.clone();
            menu(shown.theme, &*EASINGS, at, other, move |chosen| {
                set(chosen.unwrap_or_else(|| now.clone()))
            })
        }
    };
    // A slider and a menu both take the width that is left, beside Reset.
    let content = line(shown, &row, name, control, true);
    noted(shown, &key, row_id(&key), content)
}
