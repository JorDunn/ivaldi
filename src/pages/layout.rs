//! The Layout page: the space around windows and the width of columns, in the `[layout]`
//! table of `config.toml`. `midgard_config::niri::Layout` says what the keys are and what
//! niri accepts for them.
//!
//! The gaps and the centering are controls of a [`Form`]. The widths are tables and a list
//! of tables, which a form has no control for: [`widths`] draws them and saves them through
//! the same form, so that the page follows one table and shows one message.

mod widths;

use std::collections::HashSet;
use std::sync::Arc;

use iced::widget::{Column, Space, column, container};
use iced::{Element, Padding, Subscription, Task};
use ivaldi::niri::{self, Item, Midgard, Node, Places, Snapshot};
use ivaldi::page::{self, Choice, Control, Kind, Section};
use ivaldi::store::{Error, Event, Store};
use midgard::widget::BannerStatus;
use midgard::{Icon, Theme};
use midgard_config::niri::{CenterFocusedColumn, GAPS, Layout as Shared};
use toml::Value;

use self::widths::{Act, Target, Widths};
use super::Page;
use super::form::{self, Form};
use super::niri::{after_line, elsewhere, list, unfollowed};
use crate::focus::restore;
use crate::notice;

const GAPS_KEY: &str = "gaps";
const CENTER_KEY: &str = "center-focused-column";
const DEFAULT_WIDTH_KEY: &str = "default-column-width";
const PRESETS_KEY: &str = "preset-column-widths";
/// The settings of a `layout` block that the page offers.
const OFFERED: [&str; 4] = [GAPS_KEY, CENTER_KEY, PRESETS_KEY, DEFAULT_WIDTH_KEY];

/// niri's own gaps, where a step from unset starts.
const NIRI_GAPS: i64 = 16;

pub struct Layout {
    form: Form,
    widths: Widths,
    places: Places,
    /// The niri config at the last look. `None` before the first one.
    found: Option<Arc<Snapshot>>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Form(form::Message),
    Found(Arc<Snapshot>),
    Width(Target, Act),
    /// The answer to a save of a width.
    Saved(Target, Event<toml::Table>),
}

impl Layout {
    pub fn new(store: &Store, places: &Places) -> Self {
        let mut form = Form::with_id(store, model(), "layout");
        if let Some(gaps) = form.index_of(GAPS_KEY) {
            form.set_step_start(gaps, Value::Integer(NIRI_GAPS));
        }
        Self {
            form,
            widths: Widths::default(),
            places: places.clone(),
            found: None,
        }
    }

    /// Why niri does not follow the settings of this page, and which of the user's settings
    /// win over them.
    fn notice<'a>(&self, theme: &Theme) -> Element<'a, Message> {
        let Some(found) = self.found.as_deref() else {
            return Space::new().into();
        };
        let messages = [unfollowed(found), beaten(found)];
        let banners = messages.into_iter().flatten().map(|(status, words)| {
            container(notice::banner(theme, status, words))
                .padding(Padding::ZERO.bottom(theme.sizes.island_gap))
                .into()
        });
        Column::with_children(banners).into()
    }
}

impl Page for Layout {
    type Message = Message;

    fn title(&self) -> &str {
        Page::title(&self.form)
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Columns2)
    }

    fn keywords(&self) -> Vec<&str> {
        Page::keywords(&self.form)
    }

    fn left(&mut self) -> Task<Message> {
        let form = Page::left(&mut self.form).map(Message::Form);
        let widths = self.widths.left(&mut self.form);
        Task::batch([form, widths])
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Page::subscription(&self.form).map(Message::Form),
            Subscription::run_with(self.places.clone(), niri::follow).map(Message::Found),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = match message {
            // The message at the top lost the focus, after a width was not saved.
            Message::Form(form::Message::Vanished(None)) if self.widths.failed().is_some() => self
                .widths
                .failed()
                .map_or_else(Task::none, |target| restore(target.id())),
            Message::Form(message) => {
                if let form::Message::Saved(_, event) = &message
                    && event.is_failed_save()
                {
                    self.widths.forget_failed();
                }
                self.form.update(message).map(Message::Form)
            }
            Message::Found(found) => {
                self.found = Some(found);
                Task::none()
            }
            Message::Width(target, act) => self.widths.update(&mut self.form, target, act),
            Message::Saved(target, event) => self.widths.saved(&mut self.form, target, event),
        };
        // After a change to the table, or to the message about a save.
        self.widths.read(self.form.settings());
        if !matches!(self.form.error(), Some(Error::Save(_))) {
            self.widths.forget_notes();
        }
        task
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        // The notice keeps its place, so that the rest keeps its widgets' state.
        column![
            self.notice(theme),
            Page::view(&self.form, theme).map(Message::Form),
            container(self.widths.view(theme, self.form.settings()))
                .padding(Padding::ZERO.top(theme.sizes.island_gap)),
        ]
        .into()
    }
}

/// The user's settings that win over one of the page, wherever Midgard's line is, or
/// because they are after it.
fn beaten(found: &Snapshot) -> Option<(BannerStatus, String)> {
    let Ok(items) = &found.items else {
        return None;
    };
    let offered = |layout: &Node| -> Vec<String> {
        let names = layout.children.iter().map(|child| child.name.clone());
        names.filter(|name| OFFERED.contains(&&**name)).collect()
    };
    let mut names = Vec::new();
    for item in items {
        let Item::Node(node) = item else { continue };
        let file = elsewhere(found, node);
        match node.name.as_str() {
            "output" | "workspace" => {
                let called = node.arguments.first().map_or("", String::as_str);
                for layout in node.children.iter().filter(|child| child.name == "layout") {
                    let settings = offered(layout).into_iter();
                    names.extend(
                        settings.map(|setting| {
                            format!("{setting} in {} \"{called}\"{file}", node.name)
                        }),
                    );
                }
            }
            "window-rule" => {
                let children = node.children.iter();
                for _ in children.filter(|child| child.name == DEFAULT_WIDTH_KEY) {
                    names.push(format!(
                        "{DEFAULT_WIDTH_KEY} in a window rule for {}{file}",
                        windows(node)
                    ));
                }
            }
            _ => {}
        }
    }
    let mut after = false;
    for item in after_line(items) {
        let Item::Node(node) = item else { continue };
        if node.name != "layout" {
            continue;
        }
        let file = elsewhere(found, node);
        for setting in offered(node) {
            after = true;
            names.push(format!("layout: {setting}{file}"));
        }
    }
    let mut seen = HashSet::new();
    names.retain(|name| seen.insert(name.clone()));
    if names.is_empty() {
        return None;
    }
    let mut words = format!(
        "These settings of your niri config win over this page: {}.",
        list(&names)
    );
    if after {
        words.push_str(&format!(
            " Those that start with \"layout:\" come after the line that includes {}. The \
             niri page says where the line belongs.",
            Midgard::Main.file_name()
        ));
    }
    Some((BannerStatus::Warning, words))
}

/// Which windows a window rule is for, in the words of its first `match` line.
fn windows(rule: &Node) -> String {
    let mut matches = rule.children.iter().filter(|child| child.name == "match");
    let properties = matches.next().map(|first| &first.properties[..]);
    let words: Vec<_> = properties
        .unwrap_or_default()
        .iter()
        .map(|(name, value)| format!("{name} \"{value}\""))
        .collect();
    if words.is_empty() {
        "all windows".to_owned()
    } else {
        words.join(" and ")
    }
}

fn model() -> page::Page {
    let control = |key: &str, label: &str, help: &str, kind| Control {
        key: key.to_owned(),
        label: label.to_owned(),
        help: Some(help.to_owned()),
        unset_label: None,
        kind,
    };
    let gaps = Kind::Decimal {
        default: None,
        min: Some(*GAPS.start()),
        max: Some(*GAPS.end()),
        step: 1.0,
        step_start: None,
        unit: Some("px".to_owned()),
    };
    let centering = CenterFocusedColumn::ALL.iter().map(|choice| Choice {
        value: choice.as_str().to_owned(),
        label: match choice.as_str() {
            "never" => "Never",
            "always" => "Always",
            "on-overflow" => "On overflow",
            other => other,
        }
        .to_owned(),
    });
    let centering = Kind::Choice {
        default: None,
        choices: centering.collect(),
        custom: false,
    };
    let controls = vec![
        control(
            GAPS_KEY,
            "Gaps",
            "The space around windows, in logical pixels.",
            gaps,
        ),
        control(
            CENTER_KEY,
            "Center the focused column",
            "\"On overflow\" centers it only where it cannot be on the screen together with \
             the column that had the focus before.",
            centering,
        ),
    ];
    let keywords = [
        "gaps",
        "spacing",
        "windows",
        "columns",
        "column width",
        "center",
        "preset widths",
    ];
    page::Page {
        title: "Layout".to_owned(),
        table: Shared::TABLE.to_owned(),
        help: None,
        keywords: keywords.map(str::to_owned).to_vec(),
        sections: vec![Section {
            title: Some("Windows".to_owned()),
            help: None,
            controls,
        }],
    }
}
