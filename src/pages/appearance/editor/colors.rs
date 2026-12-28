//! The colors of the user's theme: a section for each ground and each terminal palette,
//! with a row for each color. [`values`](super::values) saves what a row changes.
//!
//! A theme has some fifty colors for each ground, so a section starts closed, and its rows
//! stand under headings, with a plain name beside the key that the theme file has.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use iced::keyboard::key::Named;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Space, column, container, keyed_column, row, slider};
use iced::{Center, Element, Fill};
use ivaldi::store::{Error, From, Key, Written};
use midgard::theme::{Color, Ground, Mode, Terminal, TypeRole, Unit, Warning};
use midgard::widget::text::TextTier;
use midgard::widget::{self, text};
use midgard::{Theme, style};
use toml::Value;

use super::super::CHROME;
use super::values::Values;
use super::{Message, words};
use crate::focus::focusable;
use crate::notice;

/// The id of the message about a failed save.
pub const FAILURE: &str = "theme-color-failure";

/// A part of the theme that has colors.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Ground(String),
    Terminal(String),
}

/// A color role of a ground, or an alpha of its scrim.
struct Role {
    /// The key under the ground or terminal palette, as the theme file has it.
    key: &'static str,
    name: &'static str,
    kind: Kind,
}

enum Kind {
    Color(fn(&Ground) -> Color),
    Terminal(fn(&Terminal) -> Color),
    /// An alpha: the color of the scrim that has it, and the value that the file writes.
    Alpha(fn(&Ground) -> Color),
    /// One of the three alphas of the gradient on the lock screen, which one key holds.
    Stop(usize),
}

macro_rules! roles {
    ($kind:ident: $($group:ident . $field:ident $name:literal,)*) => {
        &[$(Role {
            key: concat!(stringify!($group), ".", stringify!($field)),
            name: $name,
            kind: Kind::$kind(|ground| ground.$group.$field),
        },)*]
    };
}

macro_rules! terminal_roles {
    ($($field:ident $(. $ansi:ident)? $name:literal,)*) => {
        &[$(Role {
            key: concat!(stringify!($field) $(, ".", stringify!($ansi))?),
            name: $name,
            kind: Kind::Terminal(|terminal| terminal.$field $(.$ansi)?),
        },)*]
    };
}

/// The colors of a ground, under their headings. The names of the roles are those of the
/// library.
const GROUND: &[(&str, &[Role])] = &[
    (
        "Surfaces",
        roles!(Color:
            surface.base "Background",
            surface.raised "Raised surface",
            surface.sunken "Sunken surface",
        ),
    ),
    (
        "Text",
        roles!(Color:
            text.primary "Text",
            text.secondary "Secondary text",
            text.tertiary "Tertiary text",
            text.placeholder "Placeholder text",
            text.disabled "Disabled text",
        ),
    ),
    (
        "Rules",
        roles!(Color:
            rule.hairline "Hairline rule",
            rule.strong "Strong rule",
        ),
    ),
    (
        "Fills",
        roles!(Color:
            fill.subtle "Subtle fill",
            fill.default "Default fill",
            fill.strong "Strong fill",
            fill.track "Track",
        ),
    ),
    (
        "Controls",
        roles!(Color:
            control.rest "Control",
            control.rest_text "Control text",
            control.rest_hover "Control under the pointer",
            control.rest_pressed "Pressed control",
            control.border "Control border",
        ),
    ),
    (
        "Interaction",
        roles!(Color:
            interaction.focus "Focus ring",
            interaction.active "Active",
            interaction.on_active "Text on active",
            interaction.active_hover "Active under the pointer",
            interaction.active_pressed "Pressed active",
            interaction.selection "Selection",
            interaction.on_selection "Text on selection",
            interaction.text_highlight "Highlight behind selected text",
            interaction.on_text_highlight "Selected text",
            interaction.accent_text "Accent text",
        ),
    ),
    (
        "Status",
        roles!(Color:
            status.info "Information",
            status.success "Success",
            status.warning "Warning",
            status.danger "Danger",
            status.on_info "Text on information",
            status.on_success "Text on success",
            status.on_warning "Text on warning",
            status.on_danger "Text on danger",
        ),
    ),
    (
        "Categories",
        roles!(Color:
            category.c1 "First category",
            category.c2 "Second category",
            category.c3 "Third category",
        ),
    ),
    ("Scrim", SCRIM),
];

macro_rules! alpha {
    ($field:ident, $name:literal) => {
        Role {
            key: concat!("scrim.", stringify!($field)),
            name: $name,
            kind: Kind::Alpha(|ground| ground.scrim.$field),
        }
    };
}

const SCRIM: &[Role] = &[
    Role {
        key: "scrim.tint",
        name: "Tint",
        kind: Kind::Color(|ground| ground.scrim.tint),
    },
    alpha!(boot, "Starting up"),
    alpha!(shutdown, "Shutting down"),
    alpha!(lock_awake, "Lock screen, awake"),
    alpha!(launcher, "Launcher"),
    alpha!(overview, "Overview"),
    alpha!(capture, "Screen capture"),
    alpha!(modal, "Dialogs"),
    alpha!(canvas, "Canvas"),
    alpha!(translucent_panel, "See-through panel"),
    Role {
        key: "scrim.lock_rest",
        name: "Lock screen at rest, top",
        kind: Kind::Stop(0),
    },
    Role {
        key: "scrim.lock_rest",
        name: "Lock screen at rest, middle",
        kind: Kind::Stop(1),
    },
    Role {
        key: "scrim.lock_rest",
        name: "Lock screen at rest, bottom",
        kind: Kind::Stop(2),
    },
];

const TERMINAL: &[(&str, &[Role])] = &[
    (
        "Screen",
        terminal_roles!(
            background "Background",
            foreground "Text",
            cursor "Cursor",
            cursor_text "Text under the cursor",
            selection "Selection",
        ),
    ),
    (
        "Normal colors",
        terminal_roles!(
            normal.black "Black",
            normal.red "Red",
            normal.green "Green",
            normal.yellow "Yellow",
            normal.blue "Blue",
            normal.magenta "Magenta",
            normal.cyan "Cyan",
            normal.white "White",
        ),
    ),
    (
        "Bright colors",
        terminal_roles!(
            bright.black "Bright black",
            bright.red "Bright red",
            bright.green "Bright green",
            bright.yellow "Bright yellow",
            bright.blue "Bright blue",
            bright.magenta "Bright magenta",
            bright.cyan "Bright cyan",
            bright.white "Bright white",
        ),
    ),
];

/// The keys that a theme file may leave out, so that they can be taken out of a theme that
/// is built on no other.
const OPTIONAL: &[&str] = &[
    "surface.raised",
    "surface.sunken",
    "text.placeholder",
    "control.rest_hover",
    "control.rest_pressed",
    "interaction.active_hover",
    "interaction.active_pressed",
    "interaction.selection",
    "interaction.on_selection",
    "interaction.text_highlight",
    "interaction.on_text_highlight",
    "status.on_info",
    "status.on_success",
    "status.on_warning",
    "status.on_danger",
];

impl Section {
    fn groups(&self) -> &'static [(&'static str, &'static [Role])] {
        match self {
            Self::Ground(_) => GROUND,
            Self::Terminal(_) => TERMINAL,
        }
    }

    fn table(&self) -> [&str; 2] {
        match self {
            Self::Ground(name) => ["grounds", name],
            Self::Terminal(name) => ["terminals", name],
        }
    }

    fn key(&self, role: &str) -> Key {
        Key::new(self.table().into_iter().chain(role.split('.')))
    }

    fn title(&self) -> String {
        match self {
            Self::Ground(name) => format!("Colors of the ground {name}"),
            Self::Terminal(name) => format!("Terminal colors {name}"),
        }
    }
}

/// The sections of a theme: what the light mode uses, then what the dark mode adds, then
/// what no mode uses.
fn sections(written: &Written) -> Vec<Section> {
    let file = written.file();
    let modes = [&file.modes.light, &file.modes.dark];
    let used = modes.iter().flat_map(|mode| [&mode.shell, &mode.window]);
    let grounds = used
        .chain(file.grounds.keys())
        .cloned()
        .map(Section::Ground);
    let used = modes.iter().map(|mode| &mode.terminal);
    let terminals = used.chain(file.terminals.keys()).cloned();
    let mut seen = BTreeSet::new();
    grounds
        .chain(terminals.map(Section::Terminal))
        .filter(|section| seen.insert(section.clone()))
        .collect()
}

/// Which modes and contexts use a section.
fn uses(written: &Written, section: &Section) -> String {
    let file = written.file();
    let modes = [("light", &file.modes.light), ("dark", &file.modes.dark)];
    let mut says = match section {
        Section::Ground(name) => {
            let used: Vec<String> = modes
                .iter()
                .filter_map(|(mode, map)| {
                    let contexts = match (map.shell == *name, map.window == *name) {
                        (true, true) => "the shell and the windows",
                        (true, false) => "the shell",
                        (false, true) => "the windows",
                        (false, false) => return None,
                    };
                    Some(format!("in {mode} mode for {contexts}"))
                })
                .collect();
            match used.is_empty() {
                true => "No mode uses this ground.".to_owned(),
                false => format!("Used {}.", used.join(", and ")),
            }
        }
        Section::Terminal(name) => {
            let used: Vec<&str> = modes
                .iter()
                .filter(|(_, map)| map.terminal == *name)
                .map(|(mode, _)| *mode)
                .collect();
            match used.is_empty() {
                true => "No mode uses these terminal colors.".to_owned(),
                false => format!("Used in {} mode.", used.join(" and ")),
            }
        }
    };
    if let Section::Ground(name) = section {
        if let Some(other) = written.extended(name) {
            says.push_str(&format!(" It builds on the ground {other}."));
        }
        for other in file.grounds.keys() {
            if written.extended(other) == Some(name) {
                says.push_str(&format!(" The ground {other} builds on it."));
            }
        }
    }
    says
}

/// The alpha of the scrim color, as a theme file would write it.
fn alpha_of(color: Color) -> f64 {
    (f64::from(color.a) / 2.55).round() / 100.0
}

/// An alpha that the theme writes, as the file has it, and not widened from `f32`.
fn exact(alpha: f32) -> f64 {
    alpha.to_string().parse().unwrap_or(f64::from(alpha))
}

/// The value that the apps draw for a role. `None` when the section does not resolve.
fn drawn(written: &Written, section: &Section, role: &Role) -> Option<Value> {
    let color = |color: Color| Value::String(color.to_string());
    Some(match (&role.kind, section) {
        (Kind::Color(get), Section::Ground(name)) => color(get(written.ground(name)?)),
        (Kind::Terminal(get), Section::Terminal(name)) => color(get(written.terminal(name)?)),
        (Kind::Alpha(get), Section::Ground(name)) => {
            let scrim = &written.file().grounds.get(name)?.scrim;
            let wrote = match role.key {
                "scrim.boot" => scrim.boot,
                "scrim.shutdown" => scrim.shutdown,
                "scrim.lock_awake" => scrim.lock_awake,
                "scrim.launcher" => scrim.launcher,
                "scrim.overview" => scrim.overview,
                "scrim.capture" => scrim.capture,
                "scrim.modal" => scrim.modal,
                "scrim.canvas" => scrim.canvas,
                _ => scrim.translucent_panel,
            };
            let resolved = alpha_of(get(written.ground(name)?));
            Value::Float(wrote.map_or(resolved, exact))
        }
        (Kind::Stop(_), Section::Ground(name)) => {
            let wrote = written.file().grounds.get(name)?.scrim.lock_rest;
            let stops = written.ground(name)?.scrim.lock_rest.stops;
            let stops = (0..3).map(|at| {
                Value::Float(wrote.map_or_else(|| alpha_of(stops[at].color), |w| exact(w[at])))
            });
            Value::Array(stops.collect())
        }
        _ => return None,
    })
}

/// What a row needs to know about its value.
pub struct Row {
    pub key: Key,
    /// Whether the user's file writes the key.
    pub in_file: bool,
    /// What the apps draw.
    pub drawn: Value,
    /// Whether the theme still loads without what the user's file writes for the key.
    pub resettable: bool,
}

/// What the row of `key` knows, if a row of a section has that key.
pub fn row_of(written: &Written, key: &Key) -> Option<Row> {
    let section = &section_of(key);
    let mut roles = section.groups().iter().flat_map(|(_, roles)| roles.iter());
    let role = roles.find(|role| section.key(role.key) == *key)?;
    row_for(written, section, role)
}

fn row_for(written: &Written, section: &Section, role: &Role) -> Option<Row> {
    let key = section.key(role.key);
    // What the user's file writes can go if something is under it: a theme of the base
    // that has this ground or palette, or a ground that this one builds on. Without that,
    // only what the library can work out can go.
    let extends = match section {
        Section::Ground(name) => written.extended(name).is_some(),
        Section::Terminal(_) => false,
    };
    let resettable = written.base_has(section.table())
        || extends
        || OPTIONAL.contains(&role.key)
        || matches!(role.kind, Kind::Alpha(_) | Kind::Stop(_));
    Some(Row {
        in_file: written.own(&key).is_some(),
        drawn: drawn(written, section, role)?,
        key,
        resettable,
    })
}

/// The id of the part of the page with the row of `key`.
pub fn row_id(key: &Key, stop: Option<usize>) -> String {
    match stop {
        Some(stop) => format!("theme-color:{key}[{stop}]"),
        None => format!("theme-color:{key}"),
    }
}

/// The row that a failed save of `key` shows at.
pub fn first_row_id(key: &Key) -> String {
    let stops = key.names().last() == Some("lock_rest");
    row_id(key, stops.then_some(0))
}

/// Whether `key` is a row of one of the `open` sections of this theme.
pub fn is_shown(written: &Written, open: &BTreeSet<Section>, key: &Key) -> bool {
    open.contains(&section_of(key)) && row_of(written, key).is_some()
}

/// A warning of the theme: the section and row that it is about, and what it says without
/// the mode.
struct About {
    section: Section,
    row: String,
    says: String,
    mode: Mode,
}

fn role_name(section: &Section, key: &str) -> String {
    let mut roles = section.groups().iter().flat_map(|(_, roles)| roles.iter());
    match roles.find(|role| role.key == key) {
        Some(role) => format!("{} ({key})", role.name),
        None => key.to_owned(),
    }
}

/// Where a warning of the library belongs, in plain words.
fn about(written: &Written, warning: &Warning) -> Option<About> {
    let Warning::Rule {
        mode,
        context,
        subject,
        measured,
        minimum,
        unit,
        ..
    } = warning
    else {
        return None;
    };
    let map = written.file().modes.get(*mode);
    let ground = Section::Ground(match *context {
        "window" => map.window.clone(),
        _ => map.shell.clone(),
    });
    let terminal = Section::Terminal(map.terminal.clone());
    // The library names what it measured as "a on b", "a and b" or "text over scrim".
    let (section, row, says) = if let Some((_, scrim)) = subject.split_once(" over ") {
        let scrim = scrim.split(' ').next()?;
        let says = format!(
            "The text is hard to read over this scrim on a bright or dark wallpaper: \
             contrast {measured:.2}:1, at least {minimum}:1 is advised."
        );
        (ground, scrim.to_owned(), says)
    } else {
        let (first, second, alike) = match subject.split_once(" on ") {
            Some((first, second)) => (first, second, false),
            None => {
                let (first, second) = subject.split_once(" and ")?;
                (first, second, true)
            }
        };
        let (section, first, second) = match first.strip_prefix("terminal.") {
            Some(first) => {
                let second = second.strip_prefix("terminal.").unwrap_or(second);
                (terminal, first, second)
            }
            None => (ground, first, second),
        };
        let other = role_name(&section, second);
        let says = match (alike, unit) {
            (true, _) => format!(
                "Looks too much like {other}: color difference {measured:.0}, at least \
                 {minimum} is advised."
            ),
            (false, Unit::Contrast) => format!(
                "Hard to tell from {other}: contrast {measured:.2}:1, at least {minimum}:1 \
                 is advised."
            ),
            (false, _) => return None,
        };
        (section, first.to_owned(), says)
    };
    Some(About {
        section,
        row,
        says,
        mode: *mode,
    })
}

/// The warnings, one for each thing said, with the modes that it is said for.
fn warnings(written: &Written) -> Vec<(Section, String, String)> {
    let mut merged: Vec<(About, bool)> = Vec::new();
    for new in written.warnings().iter().filter_map(|w| about(written, w)) {
        let same = merged.iter_mut().find(|(old, _)| {
            old.section == new.section && old.row == new.row && old.says == new.says
        });
        match same {
            Some((old, both)) => *both |= old.mode != new.mode,
            None => merged.push((new, false)),
        }
    }
    let say = |(about, both): (About, bool)| {
        let mode = match (both, about.mode) {
            (true, _) => "Light and dark mode",
            (false, Mode::Light) => "Light mode",
            (false, Mode::Dark) => "Dark mode",
        };
        (about.section, about.row, format!("{mode}: {}", about.says))
    };
    merged.into_iter().map(say).collect()
}

/// What the rows are drawn from.
pub struct View<'a> {
    pub theme: &'a Theme,
    pub id: &'a str,
    pub written: &'a Written,
    pub values: &'a Values,
    pub open: &'a BTreeSet<Section>,
    /// The failed save, and the key to show it at.
    pub failure: Option<(&'a Error, &'a Key)>,
}

/// The sections. Each is known by its name, so that one that comes or goes by an outside
/// change does not move the focus of the others.
pub fn view(view: &View) -> Vec<(u64, Element<'static, Message>)> {
    let warnings = warnings(view.written);
    let keyed = |section: Section| {
        let mut key = DefaultHasher::new();
        section.hash(&mut key);
        (key.finish(), section_view(view, section, &warnings))
    };
    sections(view.written).into_iter().map(keyed).collect()
}

/// The sections of the user's theme, or nothing for another one.
pub fn all<'a>(view_of: Option<View<'a>>, spacing: f32) -> Element<'a, Message> {
    let sections = view_of.map(|view_of| view(&view_of)).unwrap_or_default();
    keyed_column(sections).spacing(spacing).into()
}

fn section_view(
    view: &View,
    section: Section,
    warnings: &[(Section, String, String)],
) -> Element<'static, Message> {
    let theme = view.theme;
    let open = view.open.contains(&section);
    let count = warnings.iter().filter(|w| w.0 == section).count();
    let count = match count {
        0 => None,
        1 => Some("1 contrast warning.".to_owned()),
        count => Some(format!("{count} contrast warnings.")),
    };
    let toggle = Message::Toggle(section.clone());
    let label = if open { "Hide colors" } else { "Show colors" };
    let button = widget::pill_button(theme, CHROME, label, Some(toggle.clone()), false);
    let rows = open.then(|| rows(view, &section, warnings));
    column![
        text::role(
            theme,
            CHROME,
            TypeRole::Section,
            TextTier::Primary,
            section.title(),
        )
        .width(Fill)
        .wrapping(Wrapping::WordOrGlyph),
        words(theme, uses(view.written, &section)),
        count.map_or_else(|| Element::from(Space::new()), |c| words(theme, c).into()),
        focusable(theme, CHROME, toggle, button),
        rows.unwrap_or_else(|| Space::new().into()),
    ]
    .spacing(theme.sizes.pill_gap)
    .into()
}

fn rows(
    view: &View,
    section: &Section,
    warnings: &[(Section, String, String)],
) -> Element<'static, Message> {
    let theme = view.theme;
    let mut list = Column::new().spacing(theme.sizes.pill_gap);
    for (heading, roles) in section.groups() {
        let heading = text::role(
            theme,
            CHROME,
            TypeRole::BodyStrong,
            TextTier::Primary,
            *heading,
        );
        let mut group = Column::new().spacing(theme.sizes.pill_gap);
        for role in *roles {
            let Some(row) = row_for(view.written, section, role) else {
                continue;
            };
            group = group.push(row_view(view, section, role, row, warnings));
        }
        list = list.push(heading).push(group);
    }
    let resolves = match section {
        Section::Ground(name) => view.written.ground(name).is_some(),
        Section::Terminal(name) => view.written.terminal(name).is_some(),
    };
    if resolves {
        list.into()
    } else {
        let says = "This has too few colors to be used on its own, so it is not edited here.";
        words(theme, says.to_owned()).into()
    }
}

/// Where the color in force comes from, in words.
pub(super) fn origin(
    written: &Written,
    key: &Key,
    mine: Option<bool>,
    has_default: bool,
) -> String {
    let (from, value) = written.source(key);
    let palette = value
        .and_then(Value::as_str)
        .filter(|value| value.starts_with('@'))
        .map(|name| format!(", the palette color {name}"));
    let from = match (mine, from) {
        // What waits to be saved.
        (Some(true), _) => return "Set in your theme".to_owned(),
        (_, From::Own) => "Set in your theme".to_owned(),
        (_, From::Base(base)) => format!("From {base}"),
        (_, From::Ground { ground, base: None }) => {
            format!("From the ground {ground} in your theme")
        }
        (
            _,
            From::Ground {
                ground,
                base: Some(base),
            },
        ) => format!("From the ground {ground} of {base}"),
        (_, From::Derived) if has_default => "Midgard's own value".to_owned(),
        (_, From::Derived) => "Worked out from other colors".to_owned(),
    };
    from + palette.as_deref().unwrap_or_default()
}

fn row_view(
    view: &View,
    section: &Section,
    role: &'static Role,
    row: Row,
    warnings: &[(Section, String, String)],
) -> Element<'static, Message> {
    let theme = view.theme;
    let Row {
        key,
        in_file,
        drawn,
        resettable,
    } = row;
    let waiting = view.values.shown(view.id, &key);
    let value = waiting.unwrap_or(&drawn);
    let (stop, row_name) = match role.kind {
        Kind::Stop(at) => (Some(at), format!("{}[{at}]", role.key)),
        _ => (None, role.key.to_owned()),
    };
    let set = {
        let (id, key) = (view.id.to_owned(), key.clone());
        move |value: Value| Message::Set {
            theme: id.clone(),
            key: key.clone(),
            value,
        }
    };
    let control: Element<'static, Message> = match role.kind {
        Kind::Color(_) | Kind::Terminal(_) => {
            let color = value
                .as_str()
                .and_then(|value| Color::parse_hex(value).ok())
                .unwrap_or_default();
            widget::color_picker(theme, CHROME, color, move |color| {
                set(Value::String(color.to_string()))
            })
        }
        Kind::Alpha(_) => alpha(theme, value.as_float(), move |alpha| {
            set(Value::Float(alpha))
        }),
        Kind::Stop(at) => {
            let stops = value.as_array().cloned().unwrap_or_default();
            let now = stops.get(at).and_then(Value::as_float);
            alpha(theme, now, move |alpha| {
                let mut stops = stops.clone();
                if let Some(stop) = stops.get_mut(at) {
                    *stop = Value::Float(alpha);
                }
                set(Value::Array(stops))
            })
        }
    };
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
    let alpha_row = matches!(role.kind, Kind::Alpha(_) | Kind::Stop(_));
    let source = origin(view.written, &key, mine, alpha_row);
    let names = column![
        text::body(theme, CHROME, role.name)
            .width(Fill)
            .wrapping(Wrapping::WordOrGlyph),
        words(theme, format!("{} · {source}", role.key)),
    ]
    .spacing(theme.sizes.gap_tight)
    .width(Fill);
    let line = row![names, control, focusable(theme, CHROME, reset, press)]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center);
    let mut says = Column::new().spacing(theme.sizes.gap_tight);
    for (_, _, warning) in warnings
        .iter()
        .filter(|w| w.0 == *section && w.1 == row_name)
    {
        says = says.push(words(theme, warning.clone()));
    }
    let failure = view
        .failure
        .filter(|(_, failed)| **failed == key && stop.is_none_or(|stop| stop == 0));
    let note = notice::failure(theme, failure.map(|f| f.0), Message::DismissFailure);
    let note = match failure {
        Some(_) => container(note).id(FAILURE).into(),
        None => note,
    };
    container(column![line, says, note])
        .id(row_id(&key, stop))
        .into()
}

/// The section of a key.
fn section_of(key: &Key) -> Section {
    let mut names = key.names();
    let table = names.next();
    let name = names.next().unwrap_or_default().to_owned();
    match table {
        Some("terminals") => Section::Terminal(name),
        _ => Section::Ground(name),
    }
}

/// A slider for an alpha, which is one stop of the Tab key, and its value in percent.
fn alpha(
    theme: &Theme,
    now: Option<f64>,
    on_change: impl Fn(f64) -> Message + Clone + 'static,
) -> Element<'static, Message> {
    let percent = (now.unwrap_or_default() * 100.0).round() as u8;
    let to = move |percent: u8| on_change(f64::from(percent) / 100.0);
    let by_key = to.clone();
    let control = slider(0..=100, percent, to)
        .width(Fill)
        .style(style::slider::rest(theme, CHROME));
    let control = widget::focus_stop(theme, CHROME, control, move |key| {
        let next = match key {
            Named::ArrowLeft | Named::ArrowDown => percent.saturating_sub(1),
            Named::ArrowRight | Named::ArrowUp => percent.saturating_add(1),
            Named::PageDown => percent.saturating_sub(10),
            Named::PageUp => percent.saturating_add(10),
            Named::Home => 0,
            Named::End => 100,
            _ => return None,
        };
        Some(by_key(next.min(100)))
    });
    let says = text::secondary(theme, CHROME, format!("{percent} %"));
    row![control, says]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center)
        .into()
}
