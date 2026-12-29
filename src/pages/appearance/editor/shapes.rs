//! The corners, strokes and shadows of the user's theme: each corner radius, each stroke,
//! and for each ground the shadow and the outline of the three elevation levels.
//! [`values`](super::values) saves what a row changes. Layout sizes and the focus ring's
//! visibility are not the theme's to change, so nothing here has them.
//!
//! A shadow is one value in the theme file, `"none"` or a table of color, offset and blur,
//! so it is chosen, written and reset as one.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use iced::widget::text::Wrapping;
use iced::widget::{Column, Space, column, keyed_column};
use iced::{Element, Fill};
use ivaldi::store::{Key, Written};
use midgard::Theme;
use midgard::theme::{Color, ElevationLevel, Geometry, Mode, Shadow, TypeRole};
use midgard::widget::text::TextTier;
use midgard::widget::{self, text};
use toml::Value;

use super::super::{CHROME, segments};
use super::{
    Message, Range, Row, Shown, as_number, exact, limited, line, named, noted, number_control,
    opener, shown_key,
};

/// A part of the section that opens and closes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Corners,
    Strokes,
    /// The shadows and outlines of the ground with this name.
    Ground(String),
}

/// The corner radii, by their key in `[geometry.radius]` and a plain name.
const RADII: [(&str, &str); 13] = [
    ("control", "Controls"),
    ("row", "Rows"),
    ("checkbox", "Checkboxes"),
    ("knob", "Knobs"),
    ("tile", "Tiles"),
    ("inset", "Inset panels"),
    ("card", "Cards"),
    ("popover", "Popovers"),
    ("popover_wide", "Wide popovers"),
    ("window", "Windows"),
    ("selection", "Selection rectangle"),
    ("indicator", "Indicator dots"),
    ("avatar", "Avatars"),
];

/// The strokes, by their key in `[geometry.stroke]` and a plain name.
const STROKES: [(&str, &str); 8] = [
    ("hairline", "Hairline rules"),
    ("rule_strong", "Strong rules"),
    ("ring", "Focus ring"),
    ("ring_offset", "Gap of the focus ring"),
    ("window_border", "Border of the focused window"),
    ("control_border", "Control border"),
    ("checkbox_border", "Checkbox border"),
    ("icon", "Icon lines"),
];

const LEVELS: [(&str, &str); 3] = [
    ("popover", "Popovers"),
    ("overlay", "Overlays"),
    ("window", "Windows"),
];

const SHADOWS: &[(bool, &str)] = &[(false, "None"), (true, "Shadow")];

// The limits of what this editor writes. libmidgard 2.7.0 exports none of them, so they
// are here until it does, and this repo has no other copy:
//
// - `RING_FLOOR` is its private `RING_MIN_PX`: it warns about a ring under it.
// - `MAX_BLUR` is its private `MAX_SHADOW_BLUR`: it refuses a theme over it.
// - `PILL` is what its themes write for a pill. It has no largest radius.
//
// The others are this editor's own, well inside the 1000 that the library refuses over.
const RING_FLOOR: f64 = 2.0;
const MAX_BLUR: f64 = 200.0;
const PILL: f64 = 999.0;
/// Where the pixels of a radius end on its slider. One more step is the pill, so that a
/// pointer can choose the usual radii.
const MAX_RADIUS: f64 = 64.0;
const MAX_STROKE: f64 = 8.0;
const MAX_OFFSET: f64 = 64.0;

const BLUR: Range = Range {
    min: 0.0,
    max: MAX_BLUR,
    step: 1.0,
    beyond: None,
};
const OFFSET: Range = Range {
    min: -MAX_OFFSET,
    max: MAX_OFFSET,
    step: 1.0,
    beyond: None,
};

/// The limits of the radius or stroke under `key`. `None` for another key.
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
        ["geometry", "radius", _] => Some(Range {
            min: 0.0,
            max: MAX_RADIUS,
            step: 1.0,
            beyond: Some(PILL),
        }),
        ["geometry", "stroke", "ring" | "window_border"] => range(RING_FLOOR, MAX_STROKE, 0.5),
        ["geometry", "stroke", "ring_offset"] => range(-MAX_STROKE, MAX_STROKE, 0.5),
        ["geometry", "stroke", "icon"] => range(0.5, 4.0, 0.25),
        ["geometry", "stroke", _] => range(0.0, MAX_STROKE, 0.5),
        _ => None,
    }
}

/// Whether `key` belongs to this editor.
pub fn is_shape(key: &Key) -> bool {
    let mut names = key.names();
    match names.next() {
        Some("geometry") => true,
        Some("grounds") => names.nth(1) == Some("elevation"),
        _ => false,
    }
}

pub fn is_shadow(key: &Key) -> bool {
    is_shape(key) && key.names().last() == Some("shadow")
}

/// The value to save for `key`, where `now` is the value in force: the offset or the blur
/// that a change of a shadow gives is brought inside its limits. What the change leaves
/// alone stays as it is, also past the limits, and so does a shadow that is given back.
/// `None` for a shadow that is neither `"none"` nor a whole one. Other keys keep their
/// value.
pub fn limited_shadow(key: &Key, value: Value, now: &Value) -> Option<Value> {
    if !is_shadow(key) || value.as_str() == Some("none") {
        return Some(value);
    }
    let Value::Table(mut shadow) = value else {
        return None;
    };
    shadow.get("color")?.as_str()?;
    for (name, range) in [("y", OFFSET), ("blur", BLUR)] {
        let chosen = shadow.get(name)?;
        let was = now.as_table();
        if was.is_some_and(|was| was.get(name) != Some(chosen)) {
            let value = limited(range, chosen)?;
            shadow.insert(name.to_owned(), value);
        }
    }
    Some(Value::Table(shadow))
}

/// A shadow as a theme file would have it.
fn shadow_value(color: String, y: Value, blur: Value) -> Value {
    let entries = [("color", Value::String(color)), ("y", y), ("blur", blur)];
    Value::Table(
        entries
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

/// The elevation level of a ground, if the ground resolves.
fn level<'a>(written: &'a Written, ground: &str, level: &str) -> Option<&'a ElevationLevel> {
    let elevation = &written.ground(ground)?.elevation;
    match level {
        "popover" => Some(&elevation.popover),
        "overlay" => Some(&elevation.overlay),
        "window" => Some(&elevation.window),
        _ => None,
    }
}

fn level_key(ground: &str, level: &str, of: &str) -> Key {
    Key::new(["grounds", ground, "elevation", level, of])
}

/// The shadow that the apps draw for a level, with each part as a file writes it, so that
/// a reference to the palette stays one and a number keeps all its places.
fn shadow_of(written: &Written, ground: &str, name: &str) -> Option<Value> {
    let Some(Shadow { color, y, blur }) = level(written, ground, name)?.shadow else {
        return Some(Value::String("none".to_owned()));
    };
    let shadow = level_key(ground, name, "shadow");
    let wrote = |part: &str| {
        let key = Key::new(shadow.names().chain([part]));
        written.source(&key).1.cloned()
    };
    let color = match wrote("color") {
        Some(Value::String(color)) => color,
        _ => color.to_string(),
    };
    let y = wrote("y").unwrap_or_else(|| exact(y));
    let blur = wrote("blur").unwrap_or_else(|| exact(blur));
    Some(shadow_value(color, y, blur))
}

/// What the apps draw for `key`.
fn drawn(written: &Written, key: &Key) -> Option<Value> {
    let Geometry { radius, stroke } = *written.geometry();
    let names: Vec<&str> = key.names().collect();
    Some(match names.as_slice() {
        ["geometry", "radius", name] => exact(match *name {
            "control" => radius.control,
            "row" => radius.row,
            "checkbox" => radius.checkbox,
            "knob" => radius.knob,
            "tile" => radius.tile,
            "inset" => radius.inset,
            "card" => radius.card,
            "popover" => radius.popover,
            "popover_wide" => radius.popover_wide,
            "window" => radius.window,
            "selection" => radius.selection,
            "indicator" => radius.indicator,
            "avatar" => radius.avatar,
            _ => return None,
        }),
        ["geometry", "stroke", name] => exact(match *name {
            "hairline" => stroke.hairline,
            "rule_strong" => stroke.rule_strong,
            "ring" => stroke.ring,
            "ring_offset" => stroke.ring_offset,
            "window_border" => stroke.window_border,
            "control_border" => stroke.control_border,
            "checkbox_border" => stroke.checkbox_border,
            "icon" => stroke.icon,
            _ => return None,
        }),
        ["grounds", ground, "elevation", name, "shadow"] => shadow_of(written, ground, name)?,
        ["grounds", ground, "elevation", name, "outline"] => {
            Value::String(level(written, ground, name)?.outline.to_string())
        }
        _ => return None,
    })
}

/// What the row of `key` knows, if this editor has a row for it.
pub fn row_of(written: &Written, key: &Key) -> Option<Row> {
    let drawn = drawn(written, key)?;
    let names: Vec<&str> = key.names().collect();
    let extends = names[0] == "grounds" && written.extended(names[1]).is_some();
    Some(Row {
        in_file: written.own(key).is_some(),
        drawn,
        key: key.clone(),
        resettable: extends || written.base_has([names[0], names[1]]),
    })
}

/// The id of the part of the page with the row of `key`.
pub fn row_id(key: &Key) -> String {
    format!("theme-shape:{key}")
}

fn part_of(key: &Key) -> Part {
    let mut names = key.names();
    match (names.next(), names.next()) {
        (Some("grounds"), Some(ground)) => Part::Ground(ground.to_owned()),
        (_, Some("radius")) => Part::Corners,
        _ => Part::Strokes,
    }
}

/// Whether the row of `key` is on the page.
pub fn is_shown(written: &Written, open: &BTreeSet<Part>, key: &Key) -> bool {
    is_shape(key) && open.contains(&part_of(key)) && row_of(written, key).is_some()
}

/// What the rows are drawn from.
pub struct View<'a> {
    pub(super) shown: Shown<'a>,
    pub open: &'a BTreeSet<Part>,
    /// The shadows that were taken away, by theme and key.
    pub removed: &'a BTreeMap<(String, Key), Value>,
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
        "Corners, strokes and shadows",
    )
    .width(Fill)
    .wrapping(Wrapping::WordOrGlyph);
    let part = |part: Part, heading: &str, rows: &[(&'static str, &'static str)], table| {
        let open = view.open.contains(&part);
        let toggle = Message::ToggleShapes(part);
        opener(theme, heading.to_owned(), open, toggle, || {
            let mut list = Column::new().spacing(theme.sizes.pill_gap);
            for (name, says) in rows {
                list = list.push(number_row(&view, Key::new(["geometry", table, name]), says));
            }
            list.into()
        })
    };
    // Each ground is known by its name, so that one that comes or goes by an outside
    // change does not move the focus of the others.
    let grounds = view.shown.written.file().grounds.keys();
    let grounds = grounds.filter(|name| view.shown.written.ground(name).is_some());
    let grounds = grounds.map(|name| {
        let mut known = DefaultHasher::new();
        name.hash(&mut known);
        (known.finish(), ground_view(&view, name))
    });
    column![
        title,
        part(Part::Corners, "Corners", &RADII, "radius"),
        part(Part::Strokes, "Strokes", &STROKES, "stroke"),
        keyed_column(grounds).spacing(theme.sizes.pill_gap),
    ]
    .spacing(theme.sizes.pill_gap)
    .into()
}

fn number_row(view: &View, key: Key, name: &'static str) -> Element<'static, Message> {
    let shown = view.shown;
    let (Some(row), Some(range)) = (row_of(shown.written, &key), range(&key)) else {
        return Space::new().into();
    };
    let value = shown.values.shown(shown.id, &key).unwrap_or(&row.drawn);
    let unit = match key.names().last() {
        Some("icon") => "",
        _ => " px",
    };
    let set = shown.set(&key);
    let control = number_control(shown.theme, range, as_number(value), unit, set);
    let content = line(shown, &row, name, control, true);
    noted(shown, &key, row_id(&key), content)
}

fn ground_view(view: &View, ground: &str) -> Element<'static, Message> {
    let theme = view.shown.theme;
    let part = Part::Ground(ground.to_owned());
    let open = view.open.contains(&part);
    let heading = format!("Shadows and outlines of the ground {ground}");
    opener(theme, heading, open, Message::ToggleShapes(part), || {
        let mut list = Column::new().spacing(theme.sizes.pill_gap);
        for (level, name) in LEVELS {
            let heading = text::role(theme, CHROME, TypeRole::BodyStrong, TextTier::Primary, name);
            list = list
                .push(heading)
                .push(shadow_view(view, ground, level))
                .push(outline_view(view, level_key(ground, level, "outline")));
        }
        list.into()
    })
}

fn color_control(
    theme: &Theme,
    value: Option<&str>,
    fallback: Color,
    set: impl Fn(Color) -> Message + 'static,
) -> Element<'static, Message> {
    let color = value.and_then(|value| Color::parse_hex(value).ok());
    widget::color_picker(theme, CHROME, color.unwrap_or(fallback), set)
}

fn outline_view(view: &View, key: Key) -> Element<'static, Message> {
    let shown = view.shown;
    let Some(row) = row_of(shown.written, &key) else {
        return Space::new().into();
    };
    let value = shown.values.shown(shown.id, &key).unwrap_or(&row.drawn);
    let set = shown.set(&key);
    let control = color_control(
        shown.theme,
        value.as_str(),
        Color::default(),
        move |color| set(Value::String(color.to_string())),
    );
    let content = line(shown, &row, "Outline", control, false);
    noted(shown, &key, row_id(&key), content)
}

/// The shadow that "Shadow" gives a level that has none: the one that was taken away, or
/// else that of another level of the ground, or else the one of Index.
fn restored(view: &View, ground: &str, key: &Key) -> Option<Value> {
    let shown = view.shown;
    let removed = view.removed.get(&(shown.id.to_owned(), key.clone()));
    let other = || {
        let mut levels = ["overlay", "popover", "window"].into_iter();
        levels.find_map(|level| shadow_of(shown.written, ground, level).filter(Value::is_table))
    };
    let index = || {
        let dark = &shown.written.file().modes.dark;
        let mode = match dark.shell == ground || dark.window == ground {
            true => Mode::Dark,
            false => Mode::Light,
        };
        let shadow = Theme::index(mode).shell.elevation.overlay.shadow?;
        Some(shadow_value(
            shadow.color.to_string(),
            exact(shadow.y),
            exact(shadow.blur),
        ))
    };
    removed.cloned().or_else(other).or_else(index)
}

/// The choice between no shadow and one, and under it the color, the offset and the blur
/// of one. Without a shadow a space keeps their place.
fn shadow_view(view: &View, ground: &str, level_name: &str) -> Element<'static, Message> {
    let shown = view.shown;
    let theme = shown.theme;
    let key = level_key(ground, level_name, "shadow");
    let Some(row) = row_of(shown.written, &key) else {
        return Space::new().into();
    };
    let value = shown.values.shown(shown.id, &key).unwrap_or(&row.drawn);
    let shadow = value.as_table().cloned();
    let by_choice = shown.set(&key);
    let back = shadow
        .clone()
        .map(Value::Table)
        .or_else(|| restored(view, ground, &key));
    let choice = segments(theme, SHADOWS, &shadow.is_some(), move |wanted| {
        let value = back.clone().filter(|_| wanted);
        by_choice(value.unwrap_or_else(|| Value::String("none".to_owned())))
    });
    let choice = line(shown, &row, "Shadow", choice, false);
    let parts = match shadow {
        Some(shadow) => shadow_parts(view, ground, level_name, &row, shadow),
        None => Space::new().into(),
    };
    let rows = column![choice, parts].spacing(theme.sizes.pill_gap);
    noted(shown, &key, row_id(&key), rows.into())
}

/// The color, the offset and the blur of the shadow of a level.
fn shadow_parts(
    view: &View,
    ground: &str,
    level_name: &str,
    row: &Row,
    shadow: toml::Table,
) -> Element<'static, Message> {
    let shown = view.shown;
    let theme = shown.theme;
    let key = &row.key;
    let set = shown.set(key);
    let with = {
        let shadow = shadow.clone();
        move |name: &str, value: Value| {
            let mut shadow = shadow.clone();
            shadow.insert(name.to_owned(), value);
            set(Value::Table(shadow))
        }
    };
    let help = |name: &str| shown_key(format!("{key}.{name}"));

    // What the file writes, and the color that it gives.
    let wrote = row.drawn.get("color").and_then(Value::as_str);
    let wrote = wrote.map(str::to_owned);
    let resolved = level(shown.written, ground, level_name)
        .and_then(|level| level.shadow)
        .map(|shadow| shadow.color);
    let now = shadow.get("color").and_then(Value::as_str);
    let by_color = with.clone();
    let color = color_control(theme, now, resolved.unwrap_or_default(), move |color| {
        // The color that was there goes back to how the file wrote it.
        let written = wrote.clone().filter(|_| resolved == Some(color));
        let color = written.unwrap_or_else(|| color.to_string());
        by_color("color", Value::String(color))
    });
    let mut rows =
        column![named(theme, "Shadow color", help("color"), color)].spacing(theme.sizes.pill_gap);

    for (field, name, range) in [
        ("y", "Shadow offset", OFFSET),
        ("blur", "Shadow blur", BLUR),
    ] {
        let now = shadow.get(field).and_then(as_number);
        let with = with.clone();
        let set = move |value| with(field, value);
        let control = number_control(theme, range, now, " px", set);
        rows = rows.push(named(theme, name, help(field), control));
    }
    rows.into()
}
