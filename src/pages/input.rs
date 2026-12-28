//! The Input page: keyboard, touchpad and mouse, in the `[input]` table of `config.toml`.
//! `midgard_config::niri::Input` says what the keys are and what niri accepts for them.
//!
//! The rows and the saving are those of a [`Form`]. This module adds what niri does with
//! the values: which blocks it takes whole, and whether it follows them at all.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use iced::futures::channel::oneshot;
use iced::widget::{Space, column, container};
use iced::{Element, Padding, Subscription, Task};
use ivaldi::niri::{self, Item, Midgard, Places, Snapshot};
use ivaldi::page::{self, Choice, Control, Kind, Section, set};
use ivaldi::store::Store;
use midgard::widget::BannerStatus;
use midgard::{Icon, Theme};
use midgard_config::niri::{ACCEL_SPEED, AccelProfile, Input as Shared, ScrollMethod};
use toml::Value;

use super::form::{self, Form};
use super::niri::{after_line, elsewhere, list, unfollowed};
use super::{Page, clip};
use crate::notice;

/// The installed XKB layouts, as `xkeyboard-config` lists them.
const RULES: &str = "/usr/share/X11/xkb/rules/evdev.lst";
/// The most of that file that is read. It is about 40 KiB.
const MOST: u64 = 1024 * 1024;

/// The keys of the controls that get more than the model says.
const LAYOUT: &str = "keyboard.xkb.layout";
const DELAY: &str = "keyboard.repeat-delay";
const RATE: &str = "keyboard.repeat-rate";

/// niri's own repeat delay and rate, where a step from unset starts.
const REPEAT_DELAY: i64 = 600;
const REPEAT_RATE: i64 = 25;

/// The blocks that niri takes whole, in the order of the sections.
#[derive(Clone, Copy, PartialEq)]
enum Block {
    Xkb,
    Touchpad,
    Mouse,
}

impl Block {
    /// The name of the block in a niri config, and the start of the keys of its controls.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Xkb => ("xkb", "keyboard.xkb."),
            Self::Touchpad => ("touchpad", "touchpad."),
            Self::Mouse => ("mouse", "mouse."),
        }
    }
}

/// Controls whose unset says what it does in a block that is set: the key, the block and
/// the words.
const UNSET_IN_BLOCK: [(&str, Block, &str); 8] = [
    ("touchpad.tap", Block::Touchpad, OFF),
    ("touchpad.dwt", Block::Touchpad, OFF),
    ("touchpad.natural-scroll", Block::Touchpad, OFF),
    ("touchpad.accel-profile", Block::Touchpad, DEFAULT),
    ("touchpad.scroll-method", Block::Touchpad, DEFAULT),
    ("mouse.natural-scroll", Block::Mouse, OFF),
    ("mouse.accel-profile", Block::Mouse, DEFAULT),
    ("mouse.scroll-method", Block::Mouse, DEFAULT),
];
const OFF: &str = "Not set (off)";
const DEFAULT: &str = "Not set (niri's default)";

pub struct Input {
    form: Form,
    places: Places,
    /// The XKB rules list.
    rules: PathBuf,
    /// Whether the list was asked for.
    listed: bool,
    /// The niri config at the last look. `None` before the first one.
    found: Option<Arc<Snapshot>>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Form(form::Message),
    Found(Arc<Snapshot>),
    Layouts(Arc<Vec<Choice>>),
}

impl Input {
    pub fn new(store: &Store, places: &Places) -> Self {
        Self::with_rules(store, places, RULES.into())
    }

    /// As [`Input::new`], with the list of layouts in `rules`.
    pub fn with_rules(store: &Store, places: &Places, rules: PathBuf) -> Self {
        let mut form = Form::with_id(store, model(), "input");
        for (index, control) in model()
            .sections
            .iter()
            .flat_map(|section| &section.controls)
            .enumerate()
        {
            if matches!(control.kind, Kind::Toggle { .. }) {
                form.offer_off(index);
            }
        }
        for (key, start) in [(DELAY, REPEAT_DELAY), (RATE, REPEAT_RATE)] {
            if let Some(index) = form.index_of(key) {
                form.set_step_start(index, Value::Integer(start));
            }
        }
        let mut page = Self {
            form,
            places: places.clone(),
            rules,
            listed: false,
            found: None,
        };
        page.explain();
        page
    }

    /// Says at each block what niri does with it.
    fn explain(&mut self) {
        let dropped = self.found.as_deref().map(dropped).unwrap_or_default();
        let after = self.found.as_deref().map(beating).unwrap_or_default();
        let file = Midgard::Main.file_name();
        for block in [Block::Xkb, Block::Touchpad, Block::Mouse] {
            let (name, prefix) = block.names();
            let wins = after.iter().any(|setting| setting.block == Some(block));
            // What Midgard's block does to the user's, unless theirs comes later.
            let takes_over = if wins {
                format!(
                    "After the line that includes {file}, your niri config has a block \
                     ({name}), which wins over this page."
                )
            } else {
                match block {
                    Block::Xkb => "Once one of them is set here, your niri config's xkb \
                         block no longer counts, not even its model or file, and without a \
                         layout here you get the default one, usually us."
                        .to_owned(),
                    Block::Touchpad | Block::Mouse => format!(
                        "Once one of them is set here, your niri config's {name} block no \
                         longer counts, and what is not set here is as niri has it by \
                         default."
                    ),
                }
            };
            let mut help = match block {
                Block::Xkb => format!(
                    "niri takes layout, variant and options as one block. {takes_over} niri \
                     does not check these texts: where no such layout exists, a reload keeps \
                     the keymap that it has, and at its start niri falls back to the default \
                     one. The other keyboard settings apply one by one."
                ),
                Block::Touchpad | Block::Mouse => {
                    format!("niri takes the {name} settings as one block. {takes_over}")
                }
            };
            if !wins && dropped.contains(&block) {
                help.push_str(&format!(" Your niri config has such a block ({name})."));
            }
            if let Some(section) = self.form.section_of(prefix) {
                self.form.set_section_help(section, help);
            }
        }
    }

    /// Says for each unset control what niri does, which depends on the rest of its block.
    fn relabel(&mut self) {
        let Some(table) = self.form.settings().cloned() else {
            return;
        };
        for (key, block, words) in UNSET_IN_BLOCK {
            let mut rest = table.clone();
            set(&mut rest, key, None);
            let set_beside =
                Value::Table(rest)
                    .try_into::<Shared>()
                    .is_ok_and(|input| match block {
                        Block::Xkb => !input.keyboard.xkb.is_unset(),
                        Block::Touchpad => !input.touchpad.is_unset(),
                        Block::Mouse => !input.mouse.is_unset(),
                    });
            let label = if set_beside { words } else { "Not set" };
            if let Some(index) = self.form.index_of(key) {
                self.form.set_unset_label(index, label);
            }
        }
    }

    /// Why niri does not follow the settings of this page, where that can be said.
    fn notice<'a>(&self, theme: &Theme) -> Element<'a, Message> {
        let Some((status, words)) = self.found.as_deref().and_then(message) else {
            return Space::new().into();
        };
        container(notice::banner(theme, status, words))
            .padding(Padding::ZERO.bottom(theme.sizes.island_gap))
            .into()
    }

    fn form_update(&mut self, message: form::Message) -> Task<Message> {
        let task = self.form.update(message).map(Message::Form);
        self.relabel();
        task
    }
}

impl Page for Input {
    type Message = Message;

    fn title(&self) -> &str {
        Page::title(&self.form)
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Keyboard)
    }

    fn keywords(&self) -> Vec<&str> {
        Page::keywords(&self.form)
    }

    fn opened(&mut self) -> Task<Message> {
        if std::mem::replace(&mut self.listed, true) {
            return Task::none();
        }
        let (answer, wait) = oneshot::channel();
        let rules = self.rules.clone();
        let started = thread::Builder::new()
            .name("xkb-layouts".to_owned())
            .spawn(move || drop(answer.send(layouts(&rules))));
        if let Err(error) = started {
            // `eprintln!` would panic when stderr is closed.
            let _ = writeln!(
                io::stderr(),
                "ivaldi: the keyboard layouts are not listed: {error}"
            );
        }
        Task::future(async { Arc::new(wait.await.unwrap_or_default()) }).map(Message::Layouts)
    }

    fn left(&mut self) -> Task<Message> {
        let task = Page::left(&mut self.form).map(Message::Form);
        self.relabel();
        task
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Page::subscription(&self.form).map(Message::Form),
            Subscription::run_with(self.places.clone(), niri::follow).map(Message::Found),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Form(message) => return self.form_update(message),
            Message::Found(found) => {
                self.found = Some(found);
                self.explain();
            }
            Message::Layouts(layouts) => {
                if let Some(index) = self.form.index_of(LAYOUT) {
                    self.form.set_choices(index, Arc::unwrap_or_clone(layouts));
                }
            }
        }
        Task::none()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        // The notice keeps its place, so that the form keeps its widgets' state.
        column![
            self.notice(theme),
            Page::view(&self.form, theme).map(Message::Form)
        ]
        .into()
    }
}

/// The blocks of the user's niri config that Midgard's would take the place of: those
/// before the line that includes Midgard's file, or all of them without one. An empty block
/// has nothing to lose.
fn dropped(found: &Snapshot) -> Vec<Block> {
    let Ok(items) = &found.items else {
        return Vec::new();
    };
    let line = items
        .iter()
        .rposition(|item| *item == Item::Include(Midgard::Main));
    let mut blocks = Vec::new();
    for item in &items[..line.unwrap_or(items.len())] {
        let Item::Node(input) = item else { continue };
        if input.name != "input" {
            continue;
        }
        for child in &input.children {
            let (block, full) = match child.name.as_str() {
                "keyboard" => {
                    let xkb = child.children.iter().find(|child| child.name == "xkb");
                    (Block::Xkb, xkb.is_some_and(|xkb| !xkb.children.is_empty()))
                }
                "touchpad" => (Block::Touchpad, !child.children.is_empty()),
                "mouse" => (Block::Mouse, !child.children.is_empty()),
                _ => continue,
            };
            if full {
                blocks.push(block);
            }
        }
    }
    blocks
}

/// A setting of the user's that wins over one of this page.
struct Beating {
    name: String,
    /// The block of the page that it takes the place of as a whole.
    block: Option<Block>,
}

/// The user's settings after the line that includes Midgard's file, where they are ones
/// that the page offers. niri takes `xkb`, `touchpad` and `mouse` whole, so any such block
/// wins, and it merges the rest of `keyboard` key by key.
fn beating(found: &Snapshot) -> Vec<Beating> {
    let Ok(items) = &found.items else {
        return Vec::new();
    };
    let mut beating = Vec::new();
    for item in after_line(items) {
        let Item::Node(input) = item else { continue };
        if input.name != "input" {
            continue;
        }
        let mut add = |name: String, block| {
            let name = format!("input: {name}{}", elsewhere(found, input));
            beating.push(Beating { name, block });
        };
        for child in &input.children {
            match child.name.as_str() {
                "touchpad" => add(child.name.clone(), Some(Block::Touchpad)),
                "mouse" => add(child.name.clone(), Some(Block::Mouse)),
                "keyboard" => {
                    for key in &child.children {
                        let block = match key.name.as_str() {
                            "xkb" => Some(Block::Xkb),
                            "repeat-delay" | "repeat-rate" | "numlock" => None,
                            _ => continue,
                        };
                        add(format!("keyboard {}", key.name), block);
                    }
                }
                _ => {}
            }
        }
    }
    beating
}

/// What to say above the page about `midgard.kdl`, if anything.
fn message(found: &Snapshot) -> Option<(BannerStatus, String)> {
    if let Some(message) = unfollowed(found) {
        return Some(message);
    }
    let mut names: Vec<_> = beating(found).into_iter().map(|one| one.name).collect();
    names.dedup();
    (!names.is_empty()).then(|| {
        let words = format!(
            "These settings of your niri config come after the line that includes {} and \
             win over this page: {}. The niri page says where the line belongs.",
            Midgard::Main.file_name(),
            list(&names)
        );
        (BannerStatus::Warning, words)
    })
}

/// The layouts in an XKB rules list, `us` first. Empty when there is no list.
fn layouts(rules: &Path) -> Vec<Choice> {
    // Not opened before it is known to be a file: the open of a pipe waits for a writer.
    if !fs::metadata(rules).is_ok_and(|found| found.is_file()) {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    let read = File::open(rules).and_then(|file| file.take(MOST).read_to_end(&mut bytes));
    if read.is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.lines().skip_while(|line| line.trim() != "! layout");
    let mut layouts: Vec<_> = lines
        .skip(1)
        .take_while(|line| !line.starts_with('!'))
        .filter_map(|line| line.trim().split_once(char::is_whitespace))
        // `custom` is for a layout file that the user writes.
        .filter(|(code, _)| *code != "custom")
        .map(|(code, name)| Choice {
            value: code.to_owned(),
            label: format!("{} ({code})", clip(name.trim(), 60)),
        })
        .collect();
    // The first one that the arrow keys reach.
    layouts.sort_by_key(|layout| layout.value != "us");
    layouts
}

fn control(key: &str, label: &str, help: Option<&str>, kind: Kind) -> Control {
    Control {
        key: key.to_owned(),
        label: label.to_owned(),
        help: help.map(str::to_owned),
        unset_label: None,
        kind,
    }
}

fn section(title: &str, controls: Vec<Control>) -> Section {
    Section {
        title: Some(title.to_owned()),
        help: None,
        controls,
    }
}

fn text(key: &str, label: &str, help: &str) -> Control {
    control(key, label, Some(help), Kind::Text { default: None })
}

/// A key that is on or off. [`Form::offer_off`] makes it a menu, which has no default.
fn flag(key: &str, label: &str) -> Control {
    control(key, label, None, Kind::Toggle { default: false })
}

fn whole(key: &str, label: &str, help: &str, max: i64, step: i64, unit: &str) -> Control {
    let kind = Kind::Integer {
        default: None,
        min: Some(0),
        max: Some(max),
        step,
        step_start: None,
        unit: Some(unit.to_owned()),
    };
    control(key, label, Some(help), kind)
}

fn speed(key: &str) -> Control {
    let kind = Kind::Decimal {
        default: None,
        min: Some(*ACCEL_SPEED.start()),
        max: Some(*ACCEL_SPEED.end()),
        step: 0.1,
        step_start: None,
        unit: None,
    };
    let help = "From -1, the slowest, to 1, the fastest.";
    control(key, "Pointer speed", Some(help), kind)
}

fn choice(key: &str, label: &str, words: impl Iterator<Item = &'static str>) -> Control {
    let choices = words
        .map(|word| Choice {
            value: word.to_owned(),
            label: label_of(word).to_owned(),
        })
        .collect();
    let kind = Kind::Choice {
        default: None,
        choices,
        custom: false,
    };
    control(key, label, None, kind)
}

fn label_of(word: &'static str) -> &'static str {
    match word {
        "adaptive" => "Adaptive",
        "flat" => "Flat",
        "no-scroll" => "No scrolling",
        "two-finger" => "Two fingers",
        "edge" => "Edge",
        "on-button-down" => "While a button is held",
        other => other,
    }
}

fn profile(key: &str) -> Control {
    let words = AccelProfile::ALL.iter().map(|profile| profile.as_str());
    choice(key, "Acceleration", words)
}

fn scroll_method(key: &str) -> Control {
    let words = ScrollMethod::ALL.iter().map(|method| method.as_str());
    choice(key, "Scroll method", words)
}

fn model() -> page::Page {
    // The layouts come later, and any other text can be typed.
    let layout = Kind::Choice {
        default: None,
        choices: Vec::new(),
        custom: true,
    };
    let keyboard = vec![
        control(
            "keyboard.xkb.layout",
            "Layout",
            Some("Several layouts have commas between them, such as us,de."),
            layout,
        ),
        text(
            "keyboard.xkb.variant",
            "Variant",
            "One for each layout, with commas, such as ,nodeadkeys.",
        ),
        text(
            "keyboard.xkb.options",
            "Options",
            "With commas, such as compose:ralt,ctrl:nocaps.",
        ),
        flag("keyboard.numlock", "Num Lock on at the start"),
        whole(
            "keyboard.repeat-delay",
            "Repeat delay",
            "How long a key is held before it repeats.",
            u16::MAX.into(),
            50,
            "ms",
        ),
        whole(
            "keyboard.repeat-rate",
            "Repeat rate",
            "0 turns repeating off.",
            u8::MAX.into(),
            5,
            "per second",
        ),
    ];
    let touchpad = vec![
        flag("touchpad.tap", "Tap to click"),
        flag("touchpad.dwt", "Turn off while typing"),
        flag("touchpad.natural-scroll", "Natural scrolling"),
        speed("touchpad.accel-speed"),
        profile("touchpad.accel-profile"),
        scroll_method("touchpad.scroll-method"),
    ];
    let mouse = vec![
        flag("mouse.natural-scroll", "Natural scrolling"),
        speed("mouse.accel-speed"),
        profile("mouse.accel-profile"),
        scroll_method("mouse.scroll-method"),
    ];
    let keywords = [
        "keyboard layout",
        "variant",
        "xkb options",
        "numlock",
        "key repeat",
        "touchpad",
        "tap to click",
        "mouse",
        "pointer speed",
        "acceleration",
        "natural scrolling",
    ];
    page::Page {
        title: "Input".to_owned(),
        table: Shared::TABLE.to_owned(),
        help: None,
        keywords: keywords.map(str::to_owned).to_vec(),
        sections: vec![
            section("Keyboard", keyboard),
            section("Touchpad", touchpad),
            section("Mouse", mouse),
        ],
    }
}

#[cfg(test)]
mod tests;
