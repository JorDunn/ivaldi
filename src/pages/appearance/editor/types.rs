//! The fonts and type sizes of the user's theme: the three families, the line height, the
//! case of labels, and a part for each type role. [`values`](super::values) saves what a
//! row changes.
//!
//! A role has five values, so its part starts closed. Every number is chosen with a
//! slider between fixed limits, and what comes in is held to the same [`range`].

use std::collections::HashSet;

use iced::widget::text::Wrapping;
use iced::widget::{Column, Space, column};
use iced::{Element, Fill};
use ivaldi::store::{Key, Written};
use midgard::fonts::FontFamilies;
use midgard::theme::schema::{Case, FamilyRole};
use midgard::theme::{MAX_TEXT_SIZE, TypeRole};
use midgard::widget::text::TextTier;
use midgard::widget::{self, text};
use toml::Value;

use super::super::{CHROME, segments};
use super::{
    Message, Range, Row, Shown, as_number, exact, line, noted, number_control, opener, words,
};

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

/// The limits of the number under `key`. `None` for a key that holds no number.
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
    pub(super) shown: Shown<'a>,
    pub open: &'a HashSet<TypeRole>,
    pub fonts: Option<&'a FontFamilies>,
}

/// The section of the user's theme, or nothing for another one.
pub fn all<'a>(view: Option<View<'a>>) -> Element<'a, Message> {
    let Some(view) = view else {
        return Space::new().into();
    };
    let theme = view.shown.theme;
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
    let theme = view.shown.theme;
    let heading = format!("{} ({})", role_name(role), role.key());
    let open = view.open.contains(&role);
    opener(theme, heading, open, Message::ToggleRole(role), || {
        let mut rows = Column::new().spacing(theme.sizes.pill_gap);
        for (field, name) in FIELDS {
            let key = Key::new(["type", role.key(), field]);
            rows = rows.push(row_view(view, key, name));
        }
        rows.into()
    })
}

fn row_view(view: &View, key: Key, name: &'static str) -> Element<'static, Message> {
    let shown = view.shown;
    let Some(row) = row_of(shown.written, &key) else {
        return Space::new().into();
    };
    let value = shown.values.shown(shown.id, &key).unwrap_or(&row.drawn);
    let control = control(view, &key, value, shown.set(&key));
    // A slider takes the width that is left.
    let content = line(shown, &row, name, control, range(&key).is_some());
    noted(shown, &key, row_id(&key), content)
}

/// The control for the value of `key`.
fn control(
    view: &View,
    key: &Key,
    value: &Value,
    set: impl Fn(Value) -> Message + Clone + 'static,
) -> Element<'static, Message> {
    let theme = view.shown.theme;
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
