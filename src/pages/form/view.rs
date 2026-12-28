//! How a [`Form`] looks.

use iced::keyboard::key::Named;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::text_input::Status;
use iced::widget::{Column, Space, column, container, pick_list, row, text_input, toggler};
use iced::{Center, Element, Fill, Padding};
use ivaldi::page::{Kind, Reading};
use midgard::convert::{ColorExt, ui_font};
use midgard::theme::{PADDINGS, TypeRole};
use midgard::widget::{self, SettingsRow, text};
use midgard::{Chrome, Icon, Theme, style};
use toml::Value;

use super::{DOWN, Field, Form, ListEntry, Message, Offer, UP, button_id, note_id, row_id, unset};
use crate::focus::{on_leave, on_vanish};
use crate::notice;

const CHROME: Chrome = Chrome::Window;

pub fn page<'a>(form: &'a Form, theme: &'a Theme) -> Element<'a, Message> {
    let failure = notice::failure(theme, form.table.error(), Message::Dismiss);
    let failure = on_vanish(failure, Message::Vanished(None));
    // Nothing to show until the file was read.
    if form.table.value().is_none() {
        return column![failure, Space::new()].into();
    }
    let mut body = Column::new()
        .push(help(theme, form.model.help.as_deref()))
        .spacing(theme.sizes.island_gap);
    let mut fields = form.fields.iter().enumerate();
    for section in &form.model.sections {
        let mut rows = Column::new();
        for (at, (index, field)) in fields.by_ref().take(section.controls.len()).enumerate() {
            if at > 0 {
                rows = rows.push(widget::hairline(theme, CHROME));
            }
            rows = rows.push(control(theme, index, field, form.note(index)));
        }
        // `widget::settings_group` needs a title, and does not break a long one.
        let heading = section.title.as_deref().map(|title| {
            let tier = text::TextTier::Primary;
            wrapped(text::role(theme, CHROME, TypeRole::Section, tier, title))
        });
        let group = Column::new()
            .push(heading)
            .push(help(theme, section.help.as_deref()))
            .push(rows)
            .spacing(theme.sizes.pill_gap);
        body = body.push(group);
    }
    column![failure, body].into()
}

fn help<'a>(theme: &Theme, help: Option<&'a str>) -> Option<Element<'a, Message>> {
    help.map(|help| wrapped(text::secondary(theme, CHROME, help)).into())
}

/// A line that also breaks inside a word that is too long for it.
pub fn wrapped(line: iced::widget::Text<'_>) -> iced::widget::Text<'_> {
    line.width(Fill).wrapping(Wrapping::WordOrGlyph)
}

/// A control with its label, and what is wrong with its value under it.
fn control<'a>(
    theme: &'a Theme,
    index: usize,
    field: &'a Field,
    note: Option<String>,
) -> Element<'a, Message> {
    let default = |default: &'a Option<String>| {
        let default = default.as_deref();
        default.unwrap_or_else(|| unset(&field.control)).to_owned()
    };
    let is_list = matches!(field.control.kind, Kind::List { .. });
    let is_menu = !field.offers.is_empty();
    let is_switch = matches!(field.control.kind, Kind::Toggle { .. }) && !is_menu;
    let input: Element<'a, Message> = match &field.control.kind {
        // A menu, after `Form::offer_off`.
        Kind::Toggle { .. } if is_menu => sized(theme, field_menu(theme, index, field)),
        Kind::Toggle { default } => toggle(theme, index, field, *default),
        Kind::Choice { custom, .. } => {
            let other = custom.then(|| input(theme, index, field, "Other value"));
            let both = column![field_menu(theme, index, field)]
                .push(other)
                .spacing(theme.sizes.gap_tight);
            sized(theme, both)
        }
        Kind::Integer {
            default: number,
            unit,
            ..
        } => {
            let shown = default(&None);
            let shown = number.map_or(shown, |number| number.to_string());
            stepper(theme, index, field, &shown, unit.as_deref())
        }
        Kind::Decimal {
            default: number,
            unit,
            ..
        } => {
            let shown = default(&None);
            let shown = number.map_or(shown, |number| number.to_string());
            stepper(theme, index, field, &shown, unit.as_deref())
        }
        Kind::Text { default: text } => sized(theme, input(theme, index, field, &default(text))),
        Kind::File { default: path, .. } | Kind::Folder { default: path } => {
            let both = row![
                input(theme, index, field, &default(path)),
                press(theme, "Browse", Some(Message::Browse(index))),
            ];
            sized(theme, both.spacing(theme.sizes.gap_tight).align_y(Center))
        }
        // Its entries are under the words.
        Kind::List { .. } => Space::new().into(),
    };
    // Toggles and lists have no other way back to unset. The place before the control is
    // always there, because iced knows the control by its place.
    let resets = (is_list || is_switch) && matches!(field.reading, Reading::Fits(_));
    let line = row![
        reset(theme, index, resets),
        container(input).id(field.id.clone()),
    ]
    .spacing(theme.sizes.gap_tight)
    .align_y(Center);
    let words = SettingsRow {
        label: field.control.label.as_str().into(),
        help: field.control.help.as_deref().map(Into::into),
        ..SettingsRow::default()
    };
    let bottom = Padding::ZERO.bottom(PADDINGS.strip[0]);
    let list = is_list.then(|| container(list(theme, index, field)).padding(bottom));
    let note = note.map(|note| {
        let misfit = matches!(field.reading, Reading::Misfit { .. });
        let line = row![
            wrapped(text::error(theme, CHROME, note)),
            reset(theme, index, misfit)
        ];
        let line = line.spacing(theme.sizes.pill_gap).align_y(Center);
        container(line).padding(bottom).id(note_id(&field.id))
    });
    // The note is last, so that it moves no other widget to another place.
    let whole = column![widget::settings_row(theme, CHROME, words, line)]
        .push(list)
        .push(note);
    // A change from outside can take a button away that has the focus.
    on_vanish(whole, Message::Vanished(Some(index)))
}

/// The width of a control with a field. In a narrow page the row puts it under the words.
pub fn sized<'a, M: 'a>(theme: &Theme, input: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(input).width(theme.sizes.menu_width).into()
}

/// A button that is a stop of the Tab key, also while it does nothing: the press before can
/// be the reason for that, and the focus must not be lost then.
pub fn press<'a, M: Clone + 'a>(
    theme: &Theme,
    label: &'a str,
    message: Option<M>,
) -> Element<'a, M> {
    let button = widget::pill_button(theme, CHROME, label, message.clone(), false);
    stop(theme, button, message)
}

/// As [`press`], with an icon.
fn icon<'a>(theme: &Theme, icon: Icon, message: Option<Message>) -> Element<'a, Message> {
    let text = &theme.ground(CHROME).text;
    let tint = match message {
        Some(_) => text.primary,
        None => text.disabled,
    };
    let tint = tint.into_iced();
    let button = widget::icon_button(theme, CHROME, icon, None, tint, message.clone());
    stop(theme, button, message)
}

/// Enter or Space sends `message`.
fn stop<'a, M: Clone + 'a>(
    theme: &Theme,
    control: Element<'a, M>,
    message: Option<M>,
) -> Element<'a, M> {
    widget::focus_stop(theme, CHROME, control, move |key| match key {
        Named::Enter | Named::Space => message.clone(),
        _ => None,
    })
}

/// The button that makes the key unset, where it `shows`.
fn reset<'a>(theme: &Theme, index: usize, shows: bool) -> Element<'a, Message> {
    if shows {
        press(theme, "Reset", Some(Message::Reset(index)))
    } else {
        Space::new().into()
    }
}

fn toggle<'a>(
    theme: &Theme,
    index: usize,
    field: &'a Field,
    default: bool,
) -> Element<'a, Message> {
    let on = match &field.reading {
        Reading::Fits(Value::Boolean(on)) => *on,
        _ => default,
    };
    let set = move |on| Message::Set(index, Some(Value::Boolean(on)));
    let control = toggler(on)
        .style(style::toggles::toggler(theme, CHROME))
        .on_toggle(set);
    stop(theme, control.into(), Some(set(!on)))
}

/// The menu of the control `index`.
fn field_menu<'a>(theme: &'a Theme, index: usize, field: &'a Field) -> Element<'a, Message> {
    // For a value in the file that is not in the menu.
    let other = match field.text() {
        text if text.is_empty() => "Not in the list".to_owned(),
        text => text,
    };
    menu(theme, &field.offers, field.offer(), other, move |value| {
        Message::Set(index, value)
    })
}

/// A menu of `offers` with the one at `at` chosen, or else `other` as its words. `send`
/// gets the value of the line that is chosen. The arrow keys choose the one before or
/// after.
pub fn menu<'a, M: Clone + 'a>(
    theme: &'a Theme,
    offers: &'a [Offer],
    at: Option<usize>,
    other: String,
    send: impl Fn(Option<Value>) -> M + Clone + 'a,
) -> Element<'a, M> {
    let chosen = send.clone();
    let menu = pick_list(offers, at.map(|at| &offers[at]), move |offer| {
        chosen(offer.value)
    })
    .placeholder(other)
    .font(ui_font(theme))
    .text_size(theme.typography.role(TypeRole::Body).size)
    .padding(padding(theme))
    .width(Fill)
    .style(style::pick_list::field(theme, CHROME))
    .menu_style(style::pick_list::menu(theme, CHROME));
    widget::focus_stop(theme, CHROME, menu, move |key| {
        let next = match (key, at) {
            (Named::ArrowUp | Named::ArrowLeft, Some(at)) => at.checked_sub(1)?,
            (Named::ArrowDown | Named::ArrowRight, Some(at)) => at + 1,
            // The first line that is a value, after the one for "unset" where there is one.
            (Named::ArrowDown | Named::ArrowRight, None) => {
                offers.iter().position(|offer| offer.value.is_some())?
            }
            _ => return None,
        };
        Some(send(offers.get(next)?.value.clone()))
    })
}

/// The space in a field or a menu, which makes it as tall as a button.
pub fn padding(theme: &Theme) -> [f32; 2] {
    let body = theme.typography.role(TypeRole::Body).size;
    let line = LineHeight::default().to_absolute(body.into()).0;
    let above = (theme.sizes.hit_target_bar - line) / 2.0;
    [above.max(0.0), PADDINGS.strip[1]]
}

/// The field of the control `index`.
fn input<'a>(
    theme: &Theme,
    index: usize,
    field: &Field,
    placeholder: &str,
) -> Element<'a, Message> {
    let text = field.draft.clone().unwrap_or_else(|| field.text());
    let wrong = match &field.draft {
        Some(_) => field.trouble.is_some(),
        None => matches!(field.reading, Reading::Misfit { .. }),
    };
    let typed = move |text| Message::Typed(index, text);
    text_field(
        theme,
        &text,
        placeholder,
        wrong,
        typed,
        Message::Commit(index),
    )
}

/// A field to type in, which shows `placeholder` while it is empty. `commit` is sent when
/// the user presses Enter in it or leaves it.
pub fn text_field<'a, M: Clone + 'a>(
    theme: &Theme,
    text: &str,
    placeholder: &str,
    wrong: bool,
    typed: impl Fn(String) -> M + 'a,
    commit: M,
) -> Element<'a, M> {
    let rest = style::text_input::rest(theme, CHROME);
    let rejected = style::text_input::rejected(theme, CHROME);
    let input = text_input(placeholder, text)
        .on_input(typed)
        .on_submit(commit.clone())
        .font(ui_font(theme))
        .size(theme.typography.role(TypeRole::Body).size)
        .padding(padding(theme))
        .width(Fill)
        .style(move |look, status| match status {
            // The ring of a wrong value would hide that of the focus.
            Status::Active | Status::Hovered if wrong => rejected(look, status),
            _ => rest(look, status),
        });
    on_leave(input, commit)
}

/// A field for a number, with buttons for one step down and up.
fn stepper<'a>(
    theme: &Theme,
    index: usize,
    field: &Field,
    placeholder: &str,
    unit: Option<&'a str>,
) -> Element<'a, Message> {
    let step = |up| {
        let next = field.stepped(up);
        next.map(|_| Message::Step(index, up))
    };
    let line = row![input(theme, index, field, placeholder)]
        .push(unit.map(|unit| text::secondary(theme, CHROME, unit)))
        .push(press(theme, "\u{2212}", step(false)))
        .push(press(theme, "+", step(true)));
    sized(theme, line.spacing(theme.sizes.gap_tight).align_y(Center))
}

/// The entries of a `list`, then the choices that it does not have.
fn list<'a>(theme: &'a Theme, index: usize, field: &'a Field) -> Element<'a, Message> {
    let count = field.entries.len();
    let mut rows = Column::new();
    for (at, ListEntry { label, known, .. }) in field.entries.iter().enumerate() {
        let words = column![wrapped(text::body(theme, CHROME, label.as_str()))]
            .push((!known).then(|| text::secondary(theme, CHROME, "Not one of the choices")));
        let shift = |button, kind, up, can: bool| {
            let message = can.then_some(Message::Move(index, at, up));
            container(icon(theme, kind, message)).id(button_id(&field.id, at, button))
        };
        let line = row![
            words,
            shift(UP, Icon::ArrowUp, true, at > 0),
            shift(DOWN, Icon::ArrowDown, false, at + 1 < count),
            icon(theme, Icon::X, Some(Message::Remove(index, at))),
        ];
        rows = rows.push(entry(theme, line, row_id(&field.id, at)));
    }
    if let Kind::List { choices, .. } = &field.control.kind {
        for (after, &choice) in field.others.iter().enumerate() {
            let label = choices[choice].label.as_str();
            let line = row![
                wrapped(text::secondary(theme, CHROME, label)),
                icon(theme, Icon::Plus, Some(Message::Add(index, choice))),
            ];
            rows = rows.push(entry(theme, line, row_id(&field.id, count + after)));
        }
    }
    rows.into()
}

fn entry<'a>(
    theme: &Theme,
    line: iced::widget::Row<'a, Message>,
    id: String,
) -> Element<'a, Message> {
    container(line.spacing(theme.sizes.gap_tight).align_y(Center))
        .width(Fill)
        .padding(Padding::ZERO.left(theme.sizes.island_gap))
        .id(id)
        .into()
}
