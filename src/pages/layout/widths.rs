//! The width of a new window and the preset widths of the Layout page.
//!
//! A width is `{ proportion = 0.5 }`, `{ fixed = 1280 }` or, for a new window,
//! `"window"`. What niri takes is asked of `midgard_config::niri::Layout`, so that the
//! ranges are written down in one place only.

use iced::widget::{Column, Space, column, container, row};
use iced::{Center, Element, Padding, Task};
use ivaldi::page::{self, Control, Kind, Reading};
use ivaldi::store::Event;
use midgard::theme::{PADDINGS, TypeRole};
use midgard::widget::{self, SettingsRow, text};
use midgard::{Chrome, Theme};
use midgard_config::Edit;
use midgard_config::niri::Layout as Shared;
use toml::{Table, Value};

use super::super::form::view::{menu, press, sized, text_field, wrapped};
use super::super::form::{Form, Offer};
use super::{DEFAULT_WIDTH_KEY, Message, PRESETS_KEY};
use crate::focus::{focus_in, on_vanish, restore, reveal};

const CHROME: Chrome = Chrome::Window;

/// The widths that a kind starts with.
const PROPORTION: f64 = 0.5;
const FIXED: i64 = 1280;
/// One step of each kind.
const PROPORTION_STEP: f64 = 0.05;
const FIXED_STEP: i64 = 10;

/// The place in the page that a message is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The width of a new window.
    New,
    /// The list of preset widths as a whole.
    List,
    /// The preset width at this place.
    Preset(usize),
}

impl Target {
    /// The widget id of its controls.
    pub(super) fn id(self) -> String {
        match self {
            Self::New => "layout-new".to_owned(),
            Self::List => "layout-add".to_owned(),
            Self::Preset(at) => format!("layout-width-{at}"),
        }
    }

    /// The widget id of the line that says what is wrong there.
    fn note_id(self) -> String {
        format!("{}-note", self.id())
    }
}

/// What the user can do with the widths.
#[derive(Clone, Debug)]
pub enum Act {
    /// Another line of the menu of a width.
    Kind(Option<Value>),
    /// The text in the field changed.
    Typed(String),
    /// The user pressed Enter in the field or left it.
    Commit,
    /// One step up, or down.
    Step(bool),
    /// A new preset width.
    Add,
    /// Take the preset width out of the list.
    Remove,
    /// Make the key unset.
    Reset,
    /// The control lost the focus because a part of it went away.
    Vanished,
}

/// What kind of width a value is.
#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Proportion,
    Fixed,
    Window,
}

impl Sort {
    fn word(self) -> &'static str {
        match self {
            Self::Proportion => "proportion",
            Self::Fixed => "fixed",
            Self::Window => "window",
        }
    }

    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::String(word) => (word == "window").then_some(Self::Window),
            Value::Table(table) => match (table.get("proportion"), table.get("fixed")) {
                (Some(_), None) => Some(Self::Proportion),
                (None, Some(_)) => Some(Self::Fixed),
                _ => None,
            },
            _ => None,
        }
    }
}

/// The number of a width, and its kind.
fn number(value: &Value) -> Option<(Sort, &Value)> {
    let sort = Sort::of(value)?;
    let number = value.as_table()?.get(sort.word())?;
    Some((sort, number))
}

/// `old` with `number` as its `sort` of width. What else the table holds stays.
fn with_number(old: Option<&Value>, sort: Sort, number: Value) -> Value {
    let mut table = match old.filter(|old| Sort::of(old).is_some()) {
        Some(Value::Table(table)) => table.clone(),
        _ => Table::new(),
    };
    table.remove(Sort::Proportion.word());
    table.remove(Sort::Fixed.word());
    table.insert(sort.word().to_owned(), number);
    Value::Table(table)
}

/// Why niri does not take `value` for the width at `target`, as `midgard-config` says it.
/// Only the width of a new window can be `"window"`.
fn check(target: Target, value: &Value) -> Result<(), String> {
    let (key, value) = match target {
        Target::New => (DEFAULT_WIDTH_KEY, value.clone()),
        Target::List | Target::Preset(_) => (PRESETS_KEY, Value::Array(vec![value.clone()])),
    };
    let table = Table::from_iter([(key.to_owned(), value)]);
    let read = Value::Table(table).try_into::<Shared>();
    let layout = read.map_err(|error| error.to_string())?;
    match layout.warnings.into_iter().next() {
        Some(warning) => {
            let message = warning.message;
            let reason = message.strip_prefix("width 1 ").unwrap_or(&message);
            Err(reason.to_owned())
        }
        None => Ok(()),
    }
}

/// The width one step from `now`. A wrong one starts at the width that its kind starts
/// with.
fn stepped(now: &Value, up: bool) -> Option<Value> {
    let (sort, held) = number(now)?;
    let (kind, start) = match sort {
        Sort::Proportion => (
            Kind::Decimal {
                default: None,
                min: None,
                max: None,
                step: PROPORTION_STEP,
                step_start: None,
                unit: None,
            },
            Value::Float(PROPORTION),
        ),
        Sort::Fixed => (
            Kind::Integer {
                default: None,
                min: None,
                max: None,
                step: FIXED_STEP,
                step_start: None,
                unit: None,
            },
            Value::Integer(FIXED),
        ),
        Sort::Window => return None,
    };
    let from = if check(Target::List, now).is_ok() {
        held.clone()
    } else {
        start
    };
    let control = Control {
        key: String::new(),
        label: String::new(),
        help: None,
        unset_label: None,
        kind,
    };
    let next = control.stepped(&Reading::Fits(from), up)?;
    let next = with_number(Some(now), sort, next);
    check(Target::List, &next).is_ok().then_some(next)
}

/// The value at `target` in the page's table.
fn value_at(table: &Table, target: Target) -> Option<&Value> {
    match target {
        Target::New => table.get(DEFAULT_WIDTH_KEY),
        Target::List => table.get(PRESETS_KEY),
        Target::Preset(at) => table.get(PRESETS_KEY)?.as_array()?.get(at),
    }
}

/// What the page keeps for one width, beside what the file says.
#[derive(Default)]
struct Editor {
    /// The last proportion and fixed width that were seen here, so that a press of an arrow
    /// key in the menu does not lose one.
    seen: [Option<Value>; 2],
    /// What the user typed and did not save yet.
    draft: Option<String>,
    /// Why the draft was not saved.
    trouble: Option<String>,
    /// The last save from here failed, and the page still shows the message.
    unsaved: bool,
}

pub(super) struct Widths {
    new: Editor,
    /// One for each entry of the list.
    presets: Vec<Editor>,
    /// The last save of the list as a whole failed.
    list_unsaved: bool,
    /// Where the last save of a width failed.
    failed: Option<Target>,
    new_offers: Vec<Offer>,
    preset_offers: Vec<Offer>,
}

impl Default for Widths {
    fn default() -> Self {
        let offer = |sort: Option<Sort>, label: &str| Offer {
            value: sort.map(|sort| Value::String(sort.word().to_owned())),
            label: label.to_owned(),
        };
        let sorts = [
            offer(Some(Sort::Proportion), "Part of the screen"),
            offer(Some(Sort::Fixed), "Fixed width"),
        ];
        let mut new_offers = vec![offer(None, "Not set")];
        new_offers.extend(sorts.clone());
        new_offers.push(offer(Some(Sort::Window), "Left to the window"));
        Self {
            new: Editor::default(),
            presets: Vec::new(),
            list_unsaved: false,
            failed: None,
            new_offers,
            preset_offers: sorts.to_vec(),
        }
    }
}

impl Widths {
    fn editor(&mut self, target: Target) -> Option<&mut Editor> {
        match target {
            Target::New => Some(&mut self.new),
            Target::List => None,
            Target::Preset(at) => self.presets.get_mut(at),
        }
    }

    /// Takes in the table that is shown.
    pub(super) fn read(&mut self, table: Option<&Table>) {
        let Some(table) = table else {
            return;
        };
        let list = table.get(PRESETS_KEY).and_then(Value::as_array);
        self.presets
            .resize_with(list.map_or(0, Vec::len), Editor::default);
        let editors = std::iter::once(&mut self.new).chain(&mut self.presets);
        let values = std::iter::once(table.get(DEFAULT_WIDTH_KEY))
            .chain(list.into_iter().flatten().map(Some));
        for (editor, value) in editors.zip(values) {
            let valid = value.filter(|value| check(Target::List, value).is_ok());
            if let Some((sort, number)) = valid.and_then(number) {
                editor.seen[sort as usize] = Some(number.clone());
            }
        }
    }

    pub(super) fn failed(&self) -> Option<Target> {
        self.failed
    }

    /// Another save failed after that of a width.
    pub(super) fn forget_failed(&mut self) {
        self.failed = None;
    }

    /// Takes the notes about failed saves away when the message at the top is gone. Where
    /// the save failed is kept: the message says that it lost the focus only after this.
    pub(super) fn forget_notes(&mut self) {
        self.list_unsaved = false;
        self.new.unsaved = false;
        for editor in &mut self.presets {
            editor.unsaved = false;
        }
    }

    /// Text that was typed and not saved is saved now. Text that does not fit is dropped,
    /// because nobody is left to correct it.
    pub(super) fn left(&mut self, form: &mut Form) -> Task<Message> {
        let targets = (0..self.presets.len()).map(Target::Preset);
        let targets: Vec<_> = std::iter::once(Target::New).chain(targets).collect();
        let mut saves = Vec::new();
        for target in targets {
            saves.push(self.commit(form, target));
            if let Some(editor) = self.editor(target) {
                editor.draft = None;
                editor.trouble = None;
            }
        }
        Task::batch(saves)
    }

    pub(super) fn saved(
        &mut self,
        form: &mut Form,
        target: Target,
        event: Event<Table>,
    ) -> Task<Message> {
        let failed = event.is_failed_save();
        form.answer(event);
        self.read(form.settings());
        if !failed {
            return Task::none();
        }
        self.failed = Some(target);
        match self.editor(target) {
            Some(editor) => editor.unsaved = true,
            None => self.list_unsaved = true,
        }
        reveal(target.note_id())
    }

    pub(super) fn update(&mut self, form: &mut Form, target: Target, act: Act) -> Task<Message> {
        match act {
            Act::Kind(word) => self.choose(form, target, word),
            Act::Typed(text) => {
                if let Some(editor) = self.editor(target) {
                    editor.draft = Some(text);
                    editor.trouble = None;
                }
                Task::none()
            }
            Act::Commit => self.commit(form, target),
            Act::Step(up) => {
                let now = form.settings().and_then(|table| value_at(table, target));
                match now.and_then(|now| stepped(now, up)) {
                    Some(next) => self.save(form, target, Some(next)),
                    None => Task::none(),
                }
            }
            Act::Add => {
                let count = self.presets.len();
                let width = with_number(None, Sort::Proportion, Value::Float(PROPORTION));
                let save = self.change_list(form, |list| list.push(width));
                Task::batch([save, focus_in(Target::Preset(count).id())])
            }
            Act::Remove => {
                let Target::Preset(at) = target else {
                    return Task::none();
                };
                if at >= self.presets.len() {
                    return Task::none();
                }
                // What is kept for a width goes with it.
                self.presets.remove(at);
                let save = self.change_list(form, |list| drop(list.remove(at)));
                // What was after it is now in its place. After the last one, that is the
                // one before it.
                let next = match self.presets.len().checked_sub(1) {
                    Some(last) => Target::Preset(at.min(last)),
                    None => Target::List,
                };
                Task::batch([save, focus_in(next.id())])
            }
            Act::Reset => {
                let save = self.save(form, target, None);
                // At once, so that the next key finds a control.
                Task::batch([save, focus_in(target.id())])
            }
            Act::Vanished => restore(target.id()),
        }
    }

    /// Saves the width that the menu names.
    fn choose(&mut self, form: &mut Form, target: Target, word: Option<Value>) -> Task<Message> {
        let now = form.settings().and_then(|table| value_at(table, target));
        let Some(word) = word else {
            return self.save(form, target, None);
        };
        let sorts = [Sort::Proportion, Sort::Fixed, Sort::Window];
        let Some(sort) = sorts
            .into_iter()
            .find(|sort| word.as_str() == Some(sort.word()))
        else {
            return Task::none();
        };
        if now.and_then(Sort::of) == Some(sort) {
            return Task::none();
        }
        let start = match sort {
            Sort::Proportion => Value::Float(PROPORTION),
            Sort::Fixed => Value::Integer(FIXED),
            Sort::Window => return self.save(form, target, Some(word)),
        };
        let seen = self
            .editor(target)
            .and_then(|editor| editor.seen[sort as usize].clone());
        let width = with_number(now, sort, seen.unwrap_or(start));
        self.save(form, target, Some(width))
    }

    /// Saves what the user typed. Text that is no width stays in the field, with the
    /// reason.
    fn commit(&mut self, form: &mut Form, target: Target) -> Task<Message> {
        let now = form.settings().and_then(|table| value_at(table, target));
        let held = now.and_then(number);
        let Some(editor) = self.editor(target) else {
            return Task::none();
        };
        let Some(draft) = editor.draft.take() else {
            return Task::none();
        };
        let Some((sort, held)) = held else {
            return Task::none();
        };
        // Also when the value in the file does not fit: the user did not change it.
        if draft == page::shown(held) {
            editor.trouble = None;
            return Task::none();
        }
        if draft.is_empty() && target == Target::New {
            return self.save(form, target, None);
        }
        let typed = draft.trim();
        let read = match sort {
            Sort::Fixed => typed
                .parse()
                .map(Value::Integer)
                .map_err(|_| "a whole number belongs here".to_owned()),
            Sort::Proportion | Sort::Window => typed
                .parse()
                .map(Value::Float)
                .map_err(|_| "a number belongs here, such as 0.5".to_owned()),
        };
        let width = read.and_then(|number| {
            let width = with_number(now, sort, number);
            check(target, &width).map(|()| width)
        });
        match width {
            Ok(width) => self.save(form, target, Some(width)),
            Err(reason) => {
                editor.draft = Some(draft);
                editor.trouble = Some(format!("Not saved: {reason}"));
                reveal(target.note_id())
            }
        }
    }

    /// Saves `value` for the width at `target`, when that is a change. `None` makes the key
    /// unset.
    fn save(&mut self, form: &mut Form, target: Target, value: Option<Value>) -> Task<Message> {
        if let Some(editor) = self.editor(target) {
            editor.draft = None;
            editor.trouble = None;
        }
        let old = form.settings().and_then(|table| value_at(table, target));
        if old == value.as_ref() {
            return Task::none();
        }
        match (target, value) {
            (Target::New, value) => {
                // Of a table only the key of the width changes, so that comments and what
                // else it holds stay.
                let old = old.filter(|old| Sort::of(old).is_some()).cloned();
                let shown = value.clone();
                let save = form.change(
                    |table| page::set(table, DEFAULT_WIDTH_KEY, shown),
                    move |edit| write_new(edit, old.as_ref(), value),
                );
                answer(save, target)
            }
            (Target::List, _) => {
                let save = form.change(
                    |table| drop(table.remove(PRESETS_KEY)),
                    |edit| edit.remove(PRESETS_KEY),
                );
                answer(save, target)
            }
            (Target::Preset(at), Some(value)) => self.change_list_at(form, target, |list| {
                if let Some(entry) = list.get_mut(at) {
                    *entry = value;
                }
            }),
            (Target::Preset(_), None) => Task::none(),
        }
    }

    /// Saves the list that `change` makes of the one that is shown.
    fn change_list(
        &mut self,
        form: &mut Form,
        change: impl FnOnce(&mut Vec<Value>),
    ) -> Task<Message> {
        self.change_list_at(form, Target::List, change)
    }

    /// As [`Widths::change_list`], with a failure that is noted at `target`.
    fn change_list_at(
        &mut self,
        form: &mut Form,
        target: Target,
        change: impl FnOnce(&mut Vec<Value>),
    ) -> Task<Message> {
        let Some(table) = form.settings() else {
            return Task::none();
        };
        let list = table.get(PRESETS_KEY).and_then(Value::as_array);
        let mut list = list.cloned().unwrap_or_default();
        change(&mut list);
        let list = Value::Array(list);
        let shown = list.clone();
        let save = form.change(
            |table| drop(table.insert(PRESETS_KEY.to_owned(), shown)),
            |edit| edit.set(PRESETS_KEY, list),
        );
        answer(save, target)
    }

    pub(super) fn view<'a>(
        &'a self,
        theme: &'a Theme,
        table: Option<&Table>,
    ) -> Element<'a, Message> {
        // Nothing to show until the file was read.
        let Some(table) = table else {
            return Space::new().into();
        };
        let heading = text::role(
            theme,
            CHROME,
            TypeRole::Section,
            text::TextTier::Primary,
            "Column widths",
        );
        column![
            wrapped(heading),
            self.new_width(theme, table.get(DEFAULT_WIDTH_KEY)),
            widget::hairline(theme, CHROME),
            self.list(theme, table.get(PRESETS_KEY)),
        ]
        .spacing(theme.sizes.pill_gap)
        .into()
    }

    fn new_width<'a>(&'a self, theme: &'a Theme, value: Option<&Value>) -> Element<'a, Message> {
        let words = SettingsRow {
            label: "Width of a new window".into(),
            help: Some("Left to the window: each window chooses how wide it opens.".into()),
            ..SettingsRow::default()
        };
        let target = Target::New;
        let control = self.width(theme, target, value, &self.new_offers, &self.new);
        let note = under(theme, target, value, &self.new);
        let whole = column![widget::settings_row(theme, CHROME, words, control)].push(note);
        on_vanish(whole, Message::Width(target, Act::Vanished))
    }

    fn list<'a>(&'a self, theme: &'a Theme, value: Option<&Value>) -> Element<'a, Message> {
        let words = SettingsRow {
            label: "Preset widths".into(),
            help: Some(
                "niri's action that switches the preset column width goes through these in \
                 order. A list here takes the place of the widths of your niri config."
                    .into(),
            ),
            ..SettingsRow::default()
        };
        let target = Target::List;
        let entries = value.and_then(Value::as_array);
        let reset = value.is_some();
        let add =
            (value.is_none() || entries.is_some()).then_some(Message::Width(target, Act::Add));
        let control = row![
            if reset {
                press(theme, "Reset", Some(Message::Width(target, Act::Reset)))
            } else {
                Space::new().into()
            },
            container(press(theme, "Add width", add)).id(target.id()),
        ]
        .spacing(theme.sizes.gap_tight)
        .align_y(Center);
        let control = container(control).id("layout-list");
        let status = match entries {
            None if value.is_none() => Some(
                "No widths are set here, so those of your niri config apply, or else niri's \
                 own three.",
            ),
            Some(entries) if entries.is_empty() => Some(
                "The list is empty, so niri uses its own three: a third, a half and two \
                 thirds of the screen.",
            ),
            _ => None,
        };
        let wrong = match entries {
            Some(entries) => entries
                .iter()
                .any(|entry| check(Target::List, entry).is_err())
                .then(|| "niri gets none of this list until every width fits.".to_owned()),
            None => value.map(|value| misfit(value, "a list belongs here")),
        };
        let unsaved = self.list_unsaved.then(|| UNSAVED.to_owned());
        let note = unsaved.or(wrong).map(|words| {
            let line = wrapped(text::error(theme, CHROME, words));
            container(line)
                .padding(Padding::ZERO.bottom(PADDINGS.strip[0]))
                .id(target.note_id())
        });
        let mut rows = Column::new()
            .push(widget::settings_row(theme, CHROME, words, control))
            .push(status.map(|status| wrapped(text::secondary(theme, CHROME, status))))
            .push(note);
        for (at, (entry, editor)) in entries.into_iter().flatten().zip(&self.presets).enumerate() {
            let target = Target::Preset(at);
            let words = SettingsRow {
                label: format!("Preset width {}", at + 1).into(),
                ..SettingsRow::default()
            };
            let control = self.width(theme, target, Some(entry), &self.preset_offers, editor);
            rows = rows
                .push(widget::hairline(theme, CHROME))
                .push(widget::settings_row(theme, CHROME, words, control))
                .push(under(theme, target, Some(entry), editor));
        }
        on_vanish(rows, Message::Width(Target::List, Act::Vanished))
    }

    /// The menu of a width, the field for its number where it has one and, for a preset
    /// width, the button that removes it.
    fn width<'a>(
        &self,
        theme: &'a Theme,
        target: Target,
        value: Option<&Value>,
        offers: &'a [Offer],
        editor: &Editor,
    ) -> Element<'a, Message> {
        let word = value.and_then(Sort::of).map(Sort::word);
        let at = match value {
            None => offers.iter().position(|offer| offer.value.is_none()),
            Some(_) => offers.iter().position(|offer| {
                let offered = offer.value.as_ref().and_then(Value::as_str);
                offered.is_some() && offered == word
            }),
        };
        let choose = menu(theme, offers, at, "Not a width".to_owned(), move |word| {
            Message::Width(target, Act::Kind(word))
        });
        let field = value.and_then(number).map(|(sort, held)| {
            let text = editor.draft.clone().unwrap_or_else(|| page::shown(held));
            let wrong = match &editor.draft {
                Some(_) => editor.trouble.is_some(),
                None => value.is_some_and(|value| check(target, value).is_err()),
            };
            let typed = move |text| Message::Width(target, Act::Typed(text));
            let commit = Message::Width(target, Act::Commit);
            let step = |up| {
                let next = value.and_then(|value| stepped(value, up));
                next.map(|_| Message::Width(target, Act::Step(up)))
            };
            let unit = match sort {
                Sort::Fixed => "px",
                Sort::Proportion | Sort::Window => "of screen",
            };
            row![
                text_field(theme, &text, "", wrong, typed, commit),
                text::secondary(theme, CHROME, unit),
                press(theme, "\u{2212}", step(false)),
                press(theme, "+", step(true)),
            ]
            .spacing(theme.sizes.gap_tight)
            .align_y(Center)
        });
        let remove = matches!(target, Target::Preset(_))
            .then(|| press(theme, "Remove", Some(Message::Width(target, Act::Remove))));
        // The menu is first and keeps its place, so that the focus stays on it.
        let whole = column![choose]
            .push(match field {
                Some(field) => Element::from(field),
                None => Space::new().into(),
            })
            .push(remove)
            .spacing(theme.sizes.gap_tight);
        container(sized(theme, whole)).id(target.id()).into()
    }
}

/// Saves `default-column-width`. Where the file has a table of the width `old` and gets
/// another width, only the keys of the width change.
fn write_new<'a>(edit: Edit<'a>, old: Option<&Value>, value: Option<Value>) -> Edit<'a> {
    let Some(value) = value else {
        return edit.remove(DEFAULT_WIDTH_KEY);
    };
    match (old.and_then(number), number(&value)) {
        (Some((old, _)), Some((new, held))) => {
            let key = |sort: Sort| format!("{DEFAULT_WIDTH_KEY}.{}", sort.word());
            let edit = if old == new {
                edit
            } else {
                edit.remove(&key(old))
            };
            edit.set(&key(new), held)
        }
        _ => edit.set(DEFAULT_WIDTH_KEY, value),
    }
}

/// The task of a save of a width.
fn answer(save: Option<Task<Event<Table>>>, target: Target) -> Task<Message> {
    save.map_or_else(Task::none, |save| {
        save.map(move |event| Message::Saved(target, event))
    })
}

const UNSAVED: &str = "Not saved. The top of the page says why.";

fn misfit(value: &Value, reason: &str) -> String {
    let shown = match number(value) {
        Some((sort, held)) => format!("{} = {}", sort.word(), page::shown(held)),
        None => page::shown(value),
    };
    format!(
        "The settings file has a value that does not fit, {shown}: {reason}. It stays there \
         until you change it."
    )
}

/// What is wrong with a width, for the line under it. A wrong width of a new window has a
/// button that makes it unset.
fn under<'a>(
    theme: &Theme,
    target: Target,
    value: Option<&Value>,
    editor: &Editor,
) -> Option<Element<'a, Message>> {
    let wrong = value.and_then(|value| {
        let reason = check(target, value).err()?;
        Some(misfit(value, &reason))
    });
    let reset = target == Target::New && wrong.is_some() && !editor.unsaved;
    let words = if editor.unsaved {
        Some(UNSAVED.to_owned())
    } else {
        editor.trouble.clone().or(wrong)
    };
    words.map(|words| {
        let button = if reset {
            press(theme, "Reset", Some(Message::Width(target, Act::Reset)))
        } else {
            Space::new().into()
        };
        let line = row![wrapped(text::error(theme, CHROME, words)), button]
            .spacing(theme.sizes.pill_gap)
            .align_y(Center);
        container(line)
            .padding(Padding::ZERO.bottom(PADDINGS.strip[0]))
            .id(target.note_id())
            .into()
    })
}
