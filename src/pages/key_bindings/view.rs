//! How the page looks.

use iced::widget::{Column, Space, column, container, row};
use iced::{Center, Element, Fill, Padding};
use midgard::theme::PADDINGS;
use midgard::widget::{self, BannerStatus, SettingsRow, text};
use midgard::{Chrome, Theme, style};
use toml::Value;

use super::super::clip;
use super::super::form::view::{menu, press, sized, text_field, wrapped};
use super::super::niri::unfollowed;
use super::capture::capture;
use super::editor::Editor;
use super::{
    ADD, CAPTURE, EDITOR, EDITOR_NOTE, KeyBindings, Message, Note, Place, Row, arguments, note_id,
    row_id,
};
use crate::focus::on_vanish;
use crate::notice;

const CHROME: Chrome = Chrome::Window;

/// The most letters of a text from a file on one line.
const LINE: usize = 200;

pub fn page<'a>(page: &'a KeyBindings, theme: &'a Theme) -> Element<'a, Message> {
    let failure = notice::failure(theme, page.table.error(), Message::Dismiss);
    let failure = on_vanish(failure, Message::Vanished { top: true });
    // Nothing to show until the file was read.
    let body = if page.table.value().is_none() {
        Space::new().into()
    } else {
        body(page, theme)
    };
    // Each keeps its place, so that the rest keeps its widgets' state.
    column![failure, notices(page, theme), body].into()
}

/// What stops all bindings of the page, or leaves them unchecked.
fn notices<'a>(page: &KeyBindings, theme: &Theme) -> Element<'a, Message> {
    let unfollowed = page.found.as_deref().and_then(unfollowed);
    let unchecked = page.unanswered.as_ref().map(|reason| {
        let words = format!(
            "The names of the keys are not checked, because {reason}. A binding of a key that \
             niri does not know has no effect."
        );
        (BannerStatus::Info, words)
    });
    let banners = [unfollowed, unchecked];
    let banners = banners.into_iter().flatten().map(|(status, words)| {
        container(notice::banner(theme, status, words))
            .padding(Padding::ZERO.bottom(theme.sizes.island_gap))
            .into()
    });
    Column::with_children(banners).into()
}

fn body<'a>(page: &'a KeyBindings, theme: &'a Theme) -> Element<'a, Message> {
    let words = SettingsRow {
        label: "Bindings of Midgard".into(),
        help: Some(
            "They are added to those of your niri config, which stay as they are. niri's options \
             of a binding, such as allow-when-locked, cannot be set here."
                .into(),
        ),
        ..SettingsRow::default()
    };
    let add = press(theme, "Add binding", Some(Message::Edit(Place::Add)));
    let add = container(add).id(ADD);
    let none = page
        .rows
        .is_empty()
        .then_some("No key bindings are set here, so only those of your niri config apply.");
    let removal = page.removal.as_ref().map(|removal| removal.said.as_str());
    let status = removal.or(none);
    let status = status.map(|status| {
        container(wrapped(text::secondary(theme, CHROME, status)))
            .padding(Padding::ZERO.bottom(theme.sizes.gap_tight))
    });
    // The editor of an entry that went away meanwhile makes a new one.
    let is_listed = |editor: &Editor| {
        let mut rows = page.rows.iter();
        rows.any(|row| editor.place == Place::Entry(row.written.clone()))
    };
    let adding = page.editor.as_ref().filter(|editor| !is_listed(editor));
    let gone = page
        .failed
        .as_ref()
        .is_some_and(|place| page.unsaved(place) && page.stop_of(place) == ADD);
    let head = column![
        widget::settings_row(theme, CHROME, words, add),
        slot(status),
        notes(theme, ADD, &[], gone),
        slot(adding.map(|editor| draft(page, theme, editor))),
    ];
    let mut rows = Column::new().push(head);
    for (at, entry) in page.rows.iter().enumerate() {
        rows = rows.push(binding(page, theme, at, entry));
    }
    on_vanish(rows, Message::Vanished { top: false })
}

/// Something that is not always there, in a place that is.
fn slot<'a>(content: Option<impl Into<Element<'a, Message>>>) -> Element<'a, Message> {
    content.map_or_else(|| Space::new().into(), Into::into)
}

fn binding<'a>(
    page: &'a KeyBindings,
    theme: &'a Theme,
    at: usize,
    entry: &'a Row,
) -> Element<'a, Message> {
    let id = row_id(at);
    let place = Place::Entry(entry.written.clone());
    let help = match &entry.wrong {
        Some(reason) => format!("Not a binding that can be used: {reason}"),
        None => entry.does.clone(),
    };
    let words = SettingsRow {
        label: clip(&entry.written, LINE).into(),
        help: Some(clip(&help, LINE).into()),
        ..SettingsRow::default()
    };
    let buttons = row![
        press(theme, "Change", Some(Message::Edit(place.clone()))),
        press(
            theme,
            "Remove",
            Some(Message::Remove(entry.written.clone()))
        ),
    ]
    .spacing(theme.sizes.gap_tight)
    .align_y(Center);
    let editor = page.editor.as_ref().filter(|editor| editor.place == place);
    column![
        widget::hairline(theme, CHROME),
        widget::settings_row(theme, CHROME, words, container(buttons).id(id.clone())),
        notes(theme, &id, &entry.notes, page.unsaved(&place)),
        slot(editor.map(|editor| draft(page, theme, editor))),
    ]
    .into()
}

/// What is said under the control in `id`.
fn notes<'a>(theme: &Theme, id: &str, notes: &'a [Note], unsaved: bool) -> Element<'a, Message> {
    if notes.is_empty() && !unsaved {
        return Space::new().into();
    }
    // The top of a long page is out of view.
    let unsaved = unsaved.then(|| {
        let words = "Not saved. The top of the page says why.";
        wrapped(text::error(theme, CHROME, words))
    });
    let lines = Column::with_children(notes.iter().map(|note| line(theme, note)));
    container(lines.push(unsaved))
        .padding(Padding::ZERO.bottom(PADDINGS.strip[0]))
        .id(note_id(id))
        .into()
}

fn line<'a>(theme: &Theme, note: &'a Note) -> Element<'a, Message> {
    let words = note.words.as_str();
    let line = if note.lost {
        text::error(theme, CHROME, words)
    } else {
        text::secondary(theme, CHROME, words)
    };
    wrapped(line).into()
}

fn draft<'a>(page: &'a KeyBindings, theme: &'a Theme, editor: &'a Editor) -> Element<'a, Message> {
    let words = |label: &'static str, help: String| SettingsRow {
        label: label.into(),
        help: Some(help.into()),
        ..SettingsRow::default()
    };
    let gap = theme.sizes.gap_tight;

    let wrong = editor.trouble.is_some() && editor.keys().is_err();
    let field = text_field(
        theme,
        &editor.keys,
        "Mod+Shift+Slash",
        wrong,
        Message::Keys,
        Message::Commit,
    );
    let waiting = editor.capturing;
    let label = if waiting {
        "Press the keys now"
    } else {
        "Press keys"
    };
    let button = press(theme, label, Some(Message::Capture(!waiting)));
    let button = capture(button, waiting, Message::Pressed, Message::Capture(false));
    let keys = column![field, container(button).id(CAPTURE)].spacing(gap);
    let help = if waiting {
        "Waiting for a key. Escape, Tab or a click stops it. Type keys that are bound \
         already: if you press them, niri runs their binding, which can also close this window."
            .to_owned()
    } else if editor.nameless {
        "The name of that key cannot be told. Type it, as wev or xkbcli shows it.".to_owned()
    } else {
        format!(
            "As niri writes them, with + between them. Mod is {} here.",
            page.config.modifier().as_str()
        )
    };
    let keys = widget::settings_row(theme, CHROME, words("Keys", help), sized(theme, keys));

    let mut offers = page.actions.iter();
    let name = editor.action.trim();
    let at = offers.position(|offer| offer.label == name);
    let choose = menu(
        theme,
        &page.actions,
        at,
        "Choose an action".to_owned(),
        |value| match value {
            Some(Value::String(name)) => Message::Action(name),
            _ => Message::Action(String::new()),
        },
    );
    let wrong = editor.trouble.is_some() && !arguments::is_action(name);
    let typed = text_field(
        theme,
        &editor.action,
        "close-window",
        wrong,
        Message::Action,
        Message::Commit,
    );
    let action = column![choose, typed].spacing(gap);
    let help = "What niri does, by niri's own name. Choose it or type it.".to_owned();
    let action = widget::settings_row(theme, CHROME, words("Action", help), sized(theme, action));

    let args = arguments::wants(name).map(|wants| {
        let mut help = format!("{}.", capital(&wants));
        if arguments::is_words(name) {
            help.push_str(
                " Put double quotes around a part with spaces. No shell reads it; spawn-sh is \
                 for that.",
            );
        }
        let wrong = editor.trouble.is_some() && editor.action().is_err();
        let field = text_field(
            theme,
            &editor.args,
            "",
            wrong,
            Message::Args,
            Message::Commit,
        );
        widget::settings_row(theme, CHROME, words("Arguments", help), sized(theme, field))
    });

    let trouble = editor.trouble.as_deref();
    let trouble = trouble.map(|trouble| wrapped(text::error(theme, CHROME, trouble)));
    let checking = editor.saving.then(|| {
        let words = "Asking niri about these keys.";
        wrapped(text::secondary(theme, CHROME, words))
    });
    // A reason that is the same as a note is said once.
    let shown = editor.notes.iter().filter(|note| {
        let trouble = editor.trouble.as_deref().unwrap_or_default();
        !trouble.contains(&note.words)
    });
    let said = Column::with_children(shown.map(|note| line(theme, note)))
        .push(trouble)
        .push(checking);
    let buttons = row![
        press(theme, "Save", Some(Message::Save)),
        press(theme, "Cancel", Some(Message::Cancel)),
    ]
    .spacing(gap);
    let whole = column![
        keys,
        action,
        slot(args),
        container(said).id(EDITOR_NOTE),
        buttons
    ]
    .spacing(theme.sizes.pill_gap);
    container(whole)
        .width(Fill)
        .padding(theme.sizes.pill_gap)
        .style(style::container::inset(theme, CHROME))
        .id(EDITOR)
        .into()
}

/// `text` with a capital first letter.
fn capital(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}
