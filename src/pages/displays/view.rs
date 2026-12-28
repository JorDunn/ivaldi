//! How the [page](super) looks.

use std::hash::{DefaultHasher, Hash, Hasher};

use iced::keyboard::key::Named;
use iced::widget::text_input::Status;
use iced::widget::{Column, Space, column, container, keyed_column, pick_list, row, text_input};
use iced::{Element, Fill, Padding};
use ivaldi::niri::{Midgard, State};
use ivaldi::page::Reading;
use midgard::convert::ui_font;
use midgard::theme::{PADDINGS, TypeRole};
use midgard::widget::{self, BannerStatus, SettingsRow, text};
use midgard::{Chrome, Theme, style};
use midgard_config::niri::Mode;

use super::check::{Check, End, Phase};
use super::keep::keep;
use super::{Block, Control, Displays, Draft, Key, Message, Monitor, QUESTION};
use crate::focus::{on_leave, on_vanish};
use crate::notice;
use crate::pages::form::Offer;
use crate::pages::form::view::{padding, press, sized, wrapped};
use crate::pages::{clip, niri};

const CHROME: Chrome = Chrome::Window;

/// The most letters of a name that comes from a monitor or from the user's file.
const NAME: usize = 80;

pub fn page<'a>(page: &'a Displays, theme: &'a Theme) -> Element<'a, Message> {
    // Each part keeps its place, because iced knows the widgets by it.
    let whole = column![
        notice::failure(theme, page.table.error(), Message::Dismiss),
        question(page, theme),
        outcome(page, theme),
        config(page, theme),
        unreachable(page, theme),
        monitors(page, theme),
    ];
    on_vanish(whole, Message::Vanished)
}

/// `part` with the gap to the next one under it.
fn spaced<'a>(theme: &Theme, part: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(part)
        .padding(Padding::ZERO.bottom(theme.sizes.island_gap))
        .into()
}

fn banner<'a>(theme: &Theme, status: BannerStatus, words: String) -> Element<'a, Message> {
    spaced(theme, notice::banner(theme, status, words))
}

fn quiet<'a>(theme: &Theme, words: String) -> Element<'a, Message> {
    wrapped(text::secondary(theme, CHROME, words)).into()
}

/// Whether to keep the changes. Revert is first, so that a key that is pressed once too often
/// takes the safe way.
fn question<'a>(page: &Displays, theme: &Theme) -> Element<'a, Message> {
    let Some(check) = &page.check else {
        return Space::new().into();
    };
    let (status, words, revert) = ask(page, check);
    let buttons = row![
        press(theme, revert, Some(Message::Revert)),
        keep(
            press(theme, "Keep", Some(Message::Keep(page.changes))),
            page.changes
        ),
    ]
    .spacing(theme.sizes.pill_gap);
    // The banner has no button of its own: a new text would take the focus from that.
    let whole =
        column![notice::banner(theme, status, words), buttons].spacing(theme.sizes.pill_gap);
    container(spaced(theme, whole)).id(QUESTION).into()
}

fn ask(page: &Displays, check: &Check) -> (BannerStatus, String, &'static str) {
    match check.phase {
        Phase::Counting { end } => {
            let left = end.saturating_duration_since(page.clock.now());
            let seconds = left.as_millis().div_ceil(1000);
            let unit = if seconds == 1 { "second" } else { "seconds" };
            let more = if check.more {
                "Another change was made as you chose Keep, so nothing is kept yet. "
            } else {
                ""
            };
            let words = format!(
                "{more}Keep the new display settings? Without an answer, the previous ones are put \
                 back in {seconds} {unit}, and also when you leave this page or close the window."
            );
            (BannerStatus::Warning, words, "Revert")
        }
        Phase::Undoing => {
            let words = "The previous display settings are being put back.".to_owned();
            (BannerStatus::Info, words, "Revert")
        }
        Phase::Failed { .. } => {
            let words = "The previous display settings could not be put back, so the new ones are \
                         still saved. This page tries again every few seconds."
                .to_owned();
            (BannerStatus::Danger, words, "Try again")
        }
    }
}

fn outcome<'a>(page: &Displays, theme: &Theme) -> Element<'a, Message> {
    let Some(undone) = page.undone else {
        return Space::new().into();
    };
    let nobody = "Nobody confirmed the new display settings";
    let why = if undone.unasked {
        format!("{nobody}. ")
    } else {
        String::new()
    };
    let words = match undone.end {
        End::All => format!("{nobody}, so the previous ones were put back."),
        End::Some => format!(
            "{why}The previous display settings were put back, except where the settings file \
             was changed by something else meanwhile. That was left as it is."
        ),
        End::None => format!(
            "{why}None of the previous display settings were put back, because the settings file \
             was changed by something else meanwhile. That was left as it is."
        ),
    };
    banner(theme, BannerStatus::Info, words)
}

/// What is wrong with the line that includes Midgard's file, for all monitors.
fn config<'a>(page: &Displays, theme: &Theme) -> Element<'a, Message> {
    let name = Midgard::Outputs.file_name();
    let state = page.config.as_deref();
    match state.map(|found| found.state(Midgard::Outputs)) {
        Some(State::NotIncluded) => {
            let words = format!(
                "niri does not include {name}, so changes on this page have no effect. The niri \
                 page shows the line to add."
            );
            banner(theme, BannerStatus::Warning, words)
        }
        Some(State::Unknown(_)) => {
            let words = format!(
                "It cannot be told whether niri includes {name}, so changes on this page may \
                 have no effect, or take the place of settings in your niri config. The niri \
                 page says why."
            );
            banner(theme, BannerStatus::Info, words)
        }
        // At the monitors that it is about.
        Some(State::Included | State::Misplaced(_)) | None => Space::new().into(),
    }
}

fn unreachable<'a>(page: &Displays, theme: &Theme) -> Element<'a, Message> {
    let Some(Err(reason)) = &page.asked else {
        return Space::new().into();
    };
    let mut words = format!(
        "niri cannot be asked for the monitors: {}.",
        clip(reason, 200)
    );
    if !page.monitors.is_empty() {
        words.push_str(" These are the ones that it had last.");
    }
    banner(theme, BannerStatus::Warning, words)
}

fn monitors<'a>(page: &'a Displays, theme: &'a Theme) -> Element<'a, Message> {
    // What a change takes away has to be said before the first one can be made.
    if page.table.value().is_none() || page.asked.is_none() || page.config.is_none() {
        return quiet(theme, "Looking for the monitors.".to_owned());
    }
    // A monitor that comes or goes takes nothing from the others.
    let groups = page.monitors.iter().map(|monitor| {
        let mut key = DefaultHasher::new();
        monitor.output.connector.hash(&mut key);
        (key.finish(), group(page, theme, monitor))
    });
    let none = (page.asked == Some(Ok(())) && page.monitors.is_empty())
        .then(|| quiet(theme, "niri reports no monitor.".to_owned()));
    let away = (!page.away.is_empty() && page.asked == Some(Ok(()))).then(|| {
        let words = format!(
            "Settings are also saved for monitors that are not connected, and stay: {}.",
            niri::list(&page.away)
        );
        quiet(theme, words)
    });
    column![keyed_column(groups).spacing(theme.sizes.island_gap)]
        .push(none)
        .push(away)
        .spacing(theme.sizes.island_gap)
        .into()
}

/// A monitor: its name, how it is now, what niri makes of its settings, and the settings.
fn group<'a>(page: &'a Displays, theme: &'a Theme, monitor: &'a Monitor) -> Element<'a, Message> {
    let output = &monitor.output;
    let name = format!("{} ({} {})", output.connector, output.make, output.model);
    let tier = text::TextTier::Primary;
    let heading = text::role(theme, CHROME, TypeRole::Section, tier, clip(&name, NAME));
    let block: Element<'a, Message> = match words_about_block(page, monitor) {
        Some((status, words)) => notice::banner(theme, status, words),
        None => Space::new().into(),
    };
    let mut rows = Column::new();
    for (at, key) in Key::ALL.into_iter().enumerate() {
        if at > 0 {
            rows = rows.push(widget::hairline(theme, CHROME));
        }
        rows = rows.push(control(page, theme, monitor, key));
    }
    column![wrapped(heading), quiet(theme, now(monitor)), block, rows]
        .spacing(theme.sizes.pill_gap)
        .into()
}

/// What niri says about the monitor, which need not be what the settings say.
fn now(monitor: &Monitor) -> String {
    let Some(shown) = &monitor.output.shown else {
        return "niri reports it as off.".to_owned();
    };
    let mode = monitor.output.mode.as_ref().map(super::mode_label);
    format!(
        "niri reports {}, scale {}, position {}, {}.",
        mode.as_deref().unwrap_or("a mode of its own"),
        shown.scale,
        shown.x,
        shown.y
    )
}

fn words_about_block(page: &Displays, monitor: &Monitor) -> Option<(BannerStatus, String)> {
    let name = Midgard::Outputs.file_name();
    match page.block(&monitor.output) {
        Block::None => None,
        Block::Wins => {
            let words = format!(
                "Your niri config has an output block for this monitor before the line that \
                 includes {name}. niri takes that one, so changes here have no effect. The niri \
                 page says where the line belongs."
            );
            Some((BannerStatus::Warning, words))
        }
        Block::Loses if monitor.is_set() => {
            let words = "These settings take the place of the whole output block that your niri \
                         config has for this monitor, also of values that this page does not \
                         offer. What is not set here is as niri has it by default. With nothing \
                         set here, your block counts again.";
            Some((BannerStatus::Info, words.to_owned()))
        }
        Block::Loses => {
            let words = "Your niri config has an output block for this monitor. Once a value is \
                         set here, Midgard's settings take the place of that whole block, also of \
                         values that this page does not offer. What is not set here is then as \
                         niri has it by default.";
            Some((BannerStatus::Info, words.to_owned()))
        }
    }
}

fn control<'a>(
    page: &'a Displays,
    theme: &'a Theme,
    monitor: &'a Monitor,
    key: Key,
) -> Element<'a, Message> {
    let control = monitor.control(key);
    let (label, help) = match key {
        Key::Off if !page.can_turn_off(&control) => (
            "On or off",
            Some("No other monitor is on, so this one cannot be turned off here."),
        ),
        Key::Off => ("On or off", None),
        Key::Mode => (
            "Resolution and refresh rate",
            Some("The modes that the monitor reports."),
        ),
        Key::Scale => ("Scale", Some("From 0 to 10, such as 1.5.")),
        Key::Position => (
            "Position",
            Some(
                "Where the top left corner is, across and down, in pixels after scaling. If you \
                 fill in only one, the other stays where the monitor is now.",
            ),
        ),
        Key::Transform => ("Rotation", Some("Counter-clockwise.")),
    };
    let input = match key {
        Key::Scale => field(page, theme, monitor, &control, 0, "Not set"),
        Key::Position => row![
            field(page, theme, monitor, &control, 0, "Not set"),
            field(page, theme, monitor, &control, 1, "Not set"),
        ]
        .spacing(theme.sizes.gap_tight)
        .into(),
        Key::Off | Key::Mode | Key::Transform => menu(page, theme, monitor, &control),
    };
    // Both numbers of a position are one change, so only leaving both of them saves it. A
    // line of a menu that was not confirmed is dropped: Tab is no answer.
    let left = match key {
        Key::Scale | Key::Position => Message::Commit(control.clone()),
        _ => Message::Forget(control.clone()),
    };
    let input = container(sized(theme, on_leave(input, left))).id(control.id());
    let words = SettingsRow {
        label: label.into(),
        help: help.map(Into::into),
        ..SettingsRow::default()
    };
    let bottom = Padding::ZERO.bottom(PADDINGS.strip[0]);
    let note = note(page, monitor, &control).map(|(wrong, note)| {
        let line = if wrong {
            text::error(theme, CHROME, note)
        } else {
            text::secondary(theme, CHROME, note)
        };
        container(wrapped(line))
            .padding(bottom)
            .id(control.note_id())
    });
    // The note is last, so that it moves no other widget to another place.
    column![widget::settings_row(theme, CHROME, words, input)]
        .push(note)
        .into()
}

/// The line under a control, and whether it is about something wrong.
fn note(page: &Displays, monitor: &Monitor, control: &Control) -> Option<(bool, String)> {
    if let Some(trouble) = page.troubles.get(control) {
        return Some((true, trouble.clone()));
    }
    if let Some(Draft::Pick(_)) = page.drafts.get(control) {
        let words = "Press Enter to use it, or Escape to go back.";
        return Some((false, words.to_owned()));
    }
    match monitor.reading(control.key) {
        Reading::Misfit { value, reason } => {
            let value = clip(&ivaldi::page::shown(value), NAME);
            let words = format!(
                "The settings file has a value that does not fit, {value}: it {reason}. It stays \
                 there until you change it."
            );
            Some((true, words))
        }
        Reading::Fits(value) if control.key == Key::Mode => {
            let mode: Mode = value.as_str()?.parse().ok()?;
            let has = monitor.output.modes.iter().any(|other| {
                let any = mode.refresh_millihertz.is_none();
                let size = (mode.width, mode.height) == (other.width, other.height);
                size && (any || mode == *other)
            });
            let words = "The monitor does not report this mode, so niri chooses one itself.";
            (!has).then(|| (false, words.to_owned()))
        }
        _ => None,
    }
}

/// The values of a menu. The arrow keys only go to a line, and Enter chooses it: each line on
/// the way would otherwise change the display.
fn menu<'a>(
    page: &'a Displays,
    theme: &'a Theme,
    monitor: &'a Monitor,
    control: &Control,
) -> Element<'a, Message> {
    let offers = page.offers(control);
    let at = |value: Option<&toml::Value>| {
        let mut offers = offers.iter();
        offers.position(|offer| offer.value.as_ref() == value)
    };
    let saved = match monitor.reading(control.key) {
        Reading::Unset => at(None),
        Reading::Fits(value) => at(Some(value)),
        Reading::Misfit { .. } => None,
    };
    let picked = match page.drafts.get(control) {
        Some(Draft::Pick(value)) => at(value.as_ref()),
        _ => None,
    };
    let shown = picked.or(saved);
    // For a value in the file that is not in the menu.
    let other = page.texts(control)[0].clone();
    let (choose, keys) = (control.clone(), control.clone());
    let selected: Option<Offer> = shown.map(|at| offers[at].clone());
    let values: Vec<_> = offers.iter().map(|offer| offer.value.clone()).collect();
    let menu = pick_list(offers, selected, move |offer: Offer| {
        Message::Set(choose.clone(), offer.value)
    })
    .placeholder(other)
    .font(ui_font(theme))
    .text_size(theme.typography.role(TypeRole::Body).size)
    .padding(padding(theme))
    .width(Fill)
    .style(style::pick_list::field(theme, CHROME))
    .menu_style(style::pick_list::menu(theme, CHROME));
    widget::focus_stop(theme, CHROME, menu, move |key| {
        let next = match (key, shown) {
            (Named::ArrowUp | Named::ArrowLeft, Some(at)) => at.checked_sub(1)?,
            (Named::ArrowDown | Named::ArrowRight, Some(at)) => at + 1,
            // After the entry for "unset".
            (Named::ArrowDown | Named::ArrowRight, None) => 1,
            (Named::Enter | Named::Space, _) => {
                return picked.map(|_| Message::Commit(keys.clone()));
            }
            (Named::Escape, _) => return picked.map(|_| Message::Forget(keys.clone())),
            _ => return None,
        };
        if Some(next) == saved {
            return Some(Message::Forget(keys.clone()));
        }
        Some(Message::Pick(keys.clone(), values.get(next)?.clone()))
    })
}

/// A field for a number. A position has two, `at` 0 and 1.
fn field<'a>(
    page: &Displays,
    theme: &Theme,
    monitor: &Monitor,
    control: &Control,
    at: usize,
    placeholder: &str,
) -> Element<'a, Message> {
    let draft = match page.drafts.get(control) {
        Some(Draft::Text(texts)) => texts[at].clone(),
        _ => None,
    };
    let text = draft.unwrap_or_else(|| page.texts(control)[at].clone());
    let misfit = matches!(monitor.reading(control.key), Reading::Misfit { .. });
    let wrong = match page.drafts.get(control) {
        Some(_) => page.troubles.contains_key(control),
        None => misfit,
    };
    let rest = style::text_input::rest(theme, CHROME);
    let rejected = style::text_input::rejected(theme, CHROME);
    let typed = control.clone();
    text_input(placeholder, &text)
        .on_input(move |text| Message::Typed(typed.clone(), at, text))
        .on_submit(Message::Commit(control.clone()))
        .font(ui_font(theme))
        .size(theme.typography.role(TypeRole::Body).size)
        .padding(padding(theme))
        .width(Fill)
        .style(move |look, status| match status {
            // The ring of a wrong value would hide that of the focus.
            Status::Active | Status::Hovered if wrong => rejected(look, status),
            _ => rest(look, status),
        })
        .into()
}
