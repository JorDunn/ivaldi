//! The Wallpaper page: the `[wallpaper]` table of `config.toml`. `path` is the one image of
//! the desktop and the lock screen. `use_on_login_screen` and `login_screen_path` say what
//! the login screen gets.
//!
//! The apps that draw and copy the images follow the table themselves: see
//! [`midgard_config::Wallpaper`]. This page only saves the settings.

mod picture;

use std::path::{Path, PathBuf};

use iced::keyboard::key::Named;
use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, row, toggler};
use iced::{Center, Element, Fill, Size, Subscription, Task, window};
use ivaldi::store::{Event, Followed, Store, Table};
use midgard::theme::SIZES;
use midgard::widget::{self, BannerStatus, Thumbnail, text};
use midgard::{Chrome, Icon, Theme, style};
use midgard_config::Wallpaper as Shared;

use self::picture::{EXTENSIONS, Refusal};
use super::Page;
use super::form::view::press;
use crate::file_picker::{self, Want};
use crate::focus::focus_in;
use crate::notice;

const CHROME: Chrome = Chrome::Window;

/// The ids of the rows with the buttons, and of the switch.
const ACTIONS: &str = "wallpaper-actions";
const LOGIN_ACTIONS: &str = "wallpaper-login-actions";
const LOGIN_SWITCH: &str = "wallpaper-login-switch";

/// The box of the preview: as wide as the narrowest pane, so that it always fits, and in
/// the shape of most screens.
const PREVIEW: Size = Size::new(SIZES.pane_min_width, SIZES.pane_min_width * 9.0 / 16.0);

/// The answer of the file picker: see [`file_picker::pick`].
pub type Picked = Result<Option<String>, String>;

/// Asks the user for an image, with these words as the title.
type Picker = Box<dyn Fn(&str) -> Task<Picked>>;

/// What an image is chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// The desktop and the lock screen.
    Wallpaper,
    /// The login screen only.
    Login,
}

impl Purpose {
    /// The key of the image in the `[wallpaper]` table.
    fn key(self) -> &'static str {
        match self {
            Self::Wallpaper => "path",
            Self::Login => "login_screen_path",
        }
    }

    /// The row with the buttons for this image.
    fn actions(self) -> &'static str {
        match self {
            Self::Wallpaper => ACTIONS,
            Self::Login => LOGIN_ACTIONS,
        }
    }
}

pub struct Wallpaper {
    shared: Followed<Table<Shared>>,
    /// The `[lockscreen]` table, which can name an image of its own.
    lockscreen: Followed<Table<toml::Table>>,
    picker: Picker,
    /// The image that the preview is of, and what it shows.
    preview: Option<(PathBuf, Thumbnail)>,
    /// The scale factor of the window, which the preview is decoded for.
    scale: f32,
    /// The image that the login screen gets, and why it would not take it. No reason
    /// while the file is being read, too.
    login_check: Option<(PathBuf, Option<Refusal>)>,
    /// What the open picker, or the read of the chosen file, is for.
    choosing: Option<Purpose>,
    /// Why the last choice was not taken, and what it was for.
    refused: Option<(Purpose, String)>,
}

impl Wallpaper {
    pub fn new(store: &Store) -> Self {
        Self::with_picker(store, |title| {
            let want = Want::File(EXTENSIONS.map(str::to_owned).into());
            Task::future(file_picker::pick(title.to_owned(), want))
        })
    }

    /// The page, with `picker` in place of the desktop's file picker.
    pub fn with_picker(store: &Store, picker: impl Fn(&str) -> Task<Picked> + 'static) -> Self {
        Self {
            shared: store.table("wallpaper"),
            lockscreen: store.table("lockscreen"),
            picker: Box::new(picker),
            preview: None,
            scale: 1.0,
            login_check: None,
            choosing: None,
            refused: None,
        }
    }

    /// The image in force.
    fn path(&self) -> Option<&Path> {
        self.shared.value()?.path.as_deref()
    }

    /// The image of its own that the login screen has, if any.
    fn login_path(&self) -> Option<&Path> {
        self.shared.value()?.login_screen_path.as_deref()
    }

    /// Saves `path` as the image for `purpose`, or no image.
    fn set(&mut self, purpose: Purpose, path: Option<String>) -> Task<Message> {
        let Some(mut shown) = self.shared.value().cloned() else {
            return Task::none();
        };
        let new = path.as_deref().map(Path::new);
        let value = match purpose {
            Purpose::Wallpaper => &mut shown.path,
            Purpose::Login => &mut shown.login_screen_path,
        };
        if value.as_deref() == new {
            return Task::none();
        }
        *value = new.map(Path::to_owned);
        let key = purpose.key();
        let save = self.shared.save(shown, move |edit| match path {
            Some(path) => edit.set(key, path),
            None => edit.remove(key),
        });
        save.map(Message::Shared)
    }

    /// Turns the login screen's use of the wallpaper on or off.
    fn use_on_login(&mut self, on: bool) -> Task<Message> {
        let Some(mut shown) = self.shared.value().cloned() else {
            return Task::none();
        };
        shown.use_on_login_screen = on;
        let save = self
            .shared
            .save(shown, move |edit| edit.set("use_on_login_screen", on));
        save.map(Message::Shared)
    }

    /// Asks whether the login screen takes its image, unless that is known or on its way.
    fn check_login(&mut self) -> Task<Message> {
        let image = self.shared.value().and_then(Shared::login_screen_image);
        if self.login_check.as_ref().map(|(of, _)| of.as_path()) == image {
            return Task::none();
        }
        let Some(image) = image.map(Path::to_owned) else {
            self.login_check = None;
            return Task::none();
        };
        self.login_check = Some((image.clone(), None));
        Task::perform(picture::login_refusal(image.clone()), move |reason| {
            Message::LoginChecked(image.clone(), reason)
        })
    }

    /// Loads the preview of the image in force, unless it is there or on its way.
    fn refresh(&mut self) -> Task<Message> {
        let path = self.path();
        if self.preview.as_ref().map(|(of, _)| of.as_path()) == path {
            return Task::none();
        }
        let Some(path) = path.map(Path::to_owned) else {
            self.preview = None;
            return Task::none();
        };
        self.preview = Some((path.clone(), Thumbnail::Loading));
        let file = path.clone();
        Thumbnail::load(PREVIEW, self.scale, move |within| {
            picture::decode(&file, within).ok()
        })
        .map(move |thumbnail| Message::Preview(path.clone(), thumbnail))
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Shared(Event<Shared>),
    Lockscreen(Event<toml::Table>),
    Scale(f32),
    Choose(Purpose),
    Picked(Purpose, Picked),
    /// The chosen file was read: its path, or why it is refused.
    Checked(Purpose, Result<String, String>),
    Preview(PathBuf, Thumbnail),
    /// Why the login screen does not take its image as it is, if it does not.
    LoginChecked(PathBuf, Option<Refusal>),
    Remove(Purpose),
    UseOnLogin(bool),
    /// The user has read why the settings were not read or saved.
    Dismiss,
    /// The user has read why the last choice was not taken.
    DismissRefused,
}

impl Page for Wallpaper {
    type Message = Message;

    fn title(&self) -> &str {
        "Wallpaper"
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Image)
    }

    fn keywords(&self) -> Vec<&str> {
        vec![
            "background",
            "image",
            "picture",
            "photo",
            "desktop",
            "lock screen",
            "login screen",
        ]
    }

    fn opened(&mut self) -> Task<Message> {
        // The files may have new content.
        self.preview = None;
        self.login_check = None;
        let scale = window::latest().and_then(window::scale_factor);
        Task::batch([
            scale.map(Message::Scale),
            self.refresh(),
            self.check_login(),
        ])
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.shared.events().map(Message::Shared),
            self.lockscreen.events().map(Message::Lockscreen),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = match message {
            Message::Shared(event) => {
                self.shared.update(event);
                Task::none()
            }
            Message::Lockscreen(event) => {
                self.lockscreen.update(event);
                Task::none()
            }
            Message::Scale(scale) => {
                // A preview for a smaller scale would stay small.
                if scale > self.scale {
                    self.scale = scale;
                    self.preview = None;
                }
                Task::none()
            }
            Message::Choose(purpose) if self.choosing.is_none() => {
                self.choosing = Some(purpose);
                self.refused = None;
                let title = match purpose {
                    Purpose::Wallpaper => "Choose a wallpaper",
                    Purpose::Login => "Choose a login screen image",
                };
                (self.picker)(title).map(move |picked| Message::Picked(purpose, picked))
            }
            Message::Choose(_) => Task::none(),
            Message::Picked(purpose, Ok(Some(path))) => {
                let checked = move |checked| Message::Checked(purpose, checked);
                match purpose {
                    Purpose::Wallpaper => Task::perform(picture::check(path), checked),
                    Purpose::Login => Task::perform(picture::check_login(path), checked),
                }
            }
            Message::Picked(purpose, picked) => {
                self.choosing = None;
                self.refused = picked.err().map(|reason| (purpose, reason));
                Task::none()
            }
            Message::Checked(purpose, checked) => {
                self.choosing = None;
                match checked {
                    Ok(path) => {
                        // The same path may now hold another image.
                        self.preview = None;
                        self.login_check = None;
                        self.set(purpose, Some(path))
                    }
                    Err(reason) => {
                        self.refused = Some((purpose, reason));
                        Task::none()
                    }
                }
            }
            Message::Preview(path, thumbnail) => {
                // An answer for an image that is no longer chosen is dropped.
                if let Some((of, shown)) = &mut self.preview
                    && *of == path
                {
                    *shown = thumbnail;
                }
                Task::none()
            }
            Message::LoginChecked(path, reason) => {
                // An answer for an image that the login screen no longer gets is dropped.
                if let Some((of, shown)) = &mut self.login_check
                    && *of == path
                {
                    *shown = reason;
                }
                Task::none()
            }
            Message::Remove(purpose) if self.choosing.is_none() => {
                self.refused = None;
                self.set(purpose, None)
            }
            Message::Remove(_) => Task::none(),
            Message::UseOnLogin(on) => self.use_on_login(on),
            Message::Dismiss => {
                // The one that is shown.
                if self.shared.error().is_some() {
                    self.shared.dismiss();
                } else {
                    self.lockscreen.dismiss();
                }
                // The message is gone with the button that had the focus.
                focus_in(ACTIONS)
            }
            Message::DismissRefused => match self.refused.take() {
                Some((purpose, _)) => focus_in(purpose.actions()),
                None => Task::none(),
            },
        };
        Task::batch([task, self.refresh(), self.check_login()])
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        let error = self.shared.error().or(self.lockscreen.error());
        let refused: Element<'a, Message> = match &self.refused {
            Some((_, reason)) => {
                let banner = widget::Banner {
                    status: BannerStatus::Danger,
                    text: reason.as_str().into(),
                    action: None,
                    on_dismiss: Some(Message::DismissRefused),
                };
                container(widget::banner(theme, CHROME, banner))
                    .padding(iced::Padding::ZERO.bottom(theme.sizes.island_gap))
                    .into()
            }
            None => Space::new().into(),
        };
        // Nothing to show until the file was read.
        let body: Element<'a, Message> = match self.shared.value() {
            Some(shown) => self.body(theme, shown),
            None => Space::new().into(),
        };
        column![
            notice::failure(theme, error, Message::Dismiss),
            refused,
            body
        ]
        .into()
    }
}

impl Wallpaper {
    fn body<'a>(&'a self, theme: &'a Theme, shown: &'a Shared) -> Element<'a, Message> {
        let preview = self
            .preview
            .as_ref()
            .map(|(_, shown)| widget::thumbnail(theme, CHROME, shown, PREVIEW, None));
        // With an image of its own, the lock screen takes no part in what is chosen here.
        let own = self
            .lockscreen
            .value()
            .and_then(|table| table.get("wallpaper")?.as_str());
        let words = match self.path() {
            Some(path) => path.display().to_string(),
            None if own.is_some() => "No wallpaper. The desktop has a plain background.".to_owned(),
            None => {
                "No wallpaper. The desktop and the lock screen have a plain background.".to_owned()
            }
        };
        // The desktop does not draw a file again while its path stays the same.
        let when = match own {
            Some(_) => "The desktop changes at once when you choose another file.",
            None => {
                "The desktop changes at once when you choose another file, and the lock screen \
                 at the next lock."
            }
        };
        let actions = self.actions(
            theme,
            Purpose::Wallpaper,
            ["Choose image", "Remove wallpaper"],
        );
        let own = own.map(|own| {
            let before = match self.path() {
                Some(_) => "The lock screen does not use this image: it",
                None => "The lock screen",
            };
            line(
                theme,
                format!(
                    "{before} has a wallpaper of its own, {own}, set as `wallpaper` under \
                     [lockscreen] in config.toml."
                ),
            )
        });
        column![]
            .push(preview)
            .push(line(theme, words))
            .push(actions)
            .push(line(theme, when.to_owned()))
            .push(own)
            .push(self.login(theme, shown))
            .spacing(theme.sizes.island_gap)
            .into()
    }

    /// The buttons that choose and remove the image for `purpose`.
    fn actions<'a>(
        &'a self,
        theme: &'a Theme,
        purpose: Purpose,
        [choose_words, remove_words]: [&'a str; 2],
    ) -> Element<'a, Message> {
        let set = match purpose {
            Purpose::Wallpaper => self.path(),
            Purpose::Login => self.login_path(),
        };
        let idle = self.choosing.is_none();
        let choose = idle.then_some(Message::Choose(purpose));
        let remove = (idle && set.is_some()).then_some(Message::Remove(purpose));
        let buttons = row![
            press(theme, choose_words, choose),
            press(theme, remove_words, remove),
        ]
        .spacing(theme.sizes.pill_gap)
        .wrap();
        container(buttons).id(purpose.actions()).into()
    }

    /// The part about the login screen.
    fn login<'a>(&'a self, theme: &'a Theme, shown: &'a Shared) -> Element<'a, Message> {
        let on = shown.use_on_login_screen;
        // Without a wallpaper the switch cannot be turned on. One that is on already can be
        // turned off, so that the next wallpaper is not copied.
        let usable = shown.path.is_some() || on;
        let control: Element<'a, Message> = toggler(on)
            .style(style::toggles::toggler(theme, CHROME))
            .on_toggle_maybe(usable.then_some(Message::UseOnLogin))
            .into();
        let press_of_key = usable.then_some(Message::UseOnLogin(!on));
        let control = widget::focus_stop(theme, CHROME, control, move |key| match key {
            Named::Enter | Named::Space => press_of_key.clone(),
            _ => None,
        });
        let switch = row![
            container(control).id(LOGIN_SWITCH),
            text::body(theme, CHROME, "Use the wallpaper on the login screen")
                .width(Fill)
                .wrapping(Wrapping::WordOrGlyph),
        ]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center);
        let without = shown.path.is_none().then(|| {
            let words = match (on, &shown.login_screen_path) {
                (false, _) => "Choose a wallpaper to use the switch.",
                (true, None) => {
                    "The switch is on: a wallpaper that you choose now also goes to the login \
                     screen."
                }
                (true, Some(_)) => {
                    "The switch is on: if you remove the login image, a wallpaper that you \
                     choose also goes to the login screen."
                }
            };
            line(theme, words.to_owned())
        });
        // The library decides which image applies.
        let words = match shown.login_screen_image() {
            Some(image) if shown.login_screen_path.is_some() => format!(
                "The login screen uses the separate login image, even when the switch is off: {}",
                image.display()
            ),
            Some(image) => format!("The login screen uses {}", image.display()),
            None => "The login screen shows no image of yours.".to_owned(),
        };
        let trouble = self
            .login_check
            .as_ref()
            .and_then(|(_, refusal)| refusal.as_ref())
            .map(|refusal| {
                let words = match refusal {
                    Refusal::Large(reason) => format!(
                        "This image is over the limits for a login image: {reason}. A smaller \
                         copy of it may still be made for the login screen."
                    ),
                    Refusal::Unusable(reason) => format!(
                        "This image cannot be copied for the login screen: {reason}. If an older \
                         copy of it is there, it stays."
                    ),
                };
                line(theme, words)
            });
        let actions = self.actions(
            theme,
            Purpose::Login,
            ["Choose login image", "Remove login image"],
        );
        column![switch]
            .push(without)
            .push(line(theme, words))
            .push(trouble)
            .push(actions)
            .push(line(
                theme,
                "For the login screen, Midgard makes a copy of the image, outside your home \
                 folder. Anyone at the login screen can see it without a password."
                    .to_owned(),
            ))
            .spacing(theme.sizes.island_gap)
            .into()
    }
}

/// A line of explanation.
fn line<'a>(theme: &Theme, words: String) -> Element<'a, Message> {
    text::secondary(theme, CHROME, words)
        .width(Fill)
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}
