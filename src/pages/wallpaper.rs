//! The Wallpaper page: the one image of the desktop and the lock screen, `path` in the
//! `[wallpaper]` table of `config.toml`. The other keys of that table are for the login
//! screen, and this page leaves them alone.
//!
//! The apps that draw the image follow the table themselves: see [`midgard_config::Wallpaper`].

mod picture;

use std::path::{Path, PathBuf};

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, row};
use iced::{Element, Fill, Size, Subscription, Task, window};
use ivaldi::store::{Event, Followed, Store, Table};
use midgard::theme::SIZES;
use midgard::widget::{self, BannerStatus, Thumbnail, text};
use midgard::{Chrome, Icon, Theme};
use midgard_config::Wallpaper as Shared;

use self::picture::EXTENSIONS;
use super::Page;
use super::form::view::press;
use crate::file_picker::{self, Want};
use crate::focus::focus_in;
use crate::notice;

const CHROME: Chrome = Chrome::Window;

/// The id of the row with the buttons.
const ACTIONS: &str = "wallpaper-actions";

const PICK: &str = "Choose a wallpaper";

/// The box of the preview: as wide as the narrowest pane, so that it always fits, and in
/// the shape of most screens.
const PREVIEW: Size = Size::new(SIZES.pane_min_width, SIZES.pane_min_width * 9.0 / 16.0);

/// The answer of the file picker: see [`file_picker::pick`].
pub type Picked = Result<Option<String>, String>;

/// Asks the user for an image.
type Picker = Box<dyn Fn() -> Task<Picked>>;

pub struct Wallpaper {
    shared: Followed<Table<Shared>>,
    /// The `[lockscreen]` table, which can name an image of its own.
    lockscreen: Followed<Table<toml::Table>>,
    picker: Picker,
    /// The image that the preview is of, and what it shows.
    preview: Option<(PathBuf, Thumbnail)>,
    /// The scale factor of the window, which the preview is decoded for.
    scale: f32,
    /// The picker is open, or the chosen file is being read.
    choosing: bool,
    /// Why the last choice was not taken.
    refused: Option<String>,
}

impl Wallpaper {
    pub fn new(store: &Store) -> Self {
        Self::with_picker(store, || {
            let want = Want::File(EXTENSIONS.map(str::to_owned).into());
            Task::future(file_picker::pick(PICK.to_owned(), want))
        })
    }

    /// The page, with `picker` in place of the desktop's file picker.
    pub fn with_picker(store: &Store, picker: impl Fn() -> Task<Picked> + 'static) -> Self {
        Self {
            shared: store.table("wallpaper"),
            lockscreen: store.table("lockscreen"),
            picker: Box::new(picker),
            preview: None,
            scale: 1.0,
            choosing: false,
            refused: None,
        }
    }

    /// The image in force.
    fn path(&self) -> Option<&Path> {
        self.shared.value()?.path.as_deref()
    }

    /// Saves `path` as the image, or no image.
    fn set(&mut self, path: Option<String>) -> Task<Message> {
        let Some(mut shown) = self.shared.value().cloned() else {
            return Task::none();
        };
        let new = path.as_deref().map(Path::new);
        if shown.path.as_deref() == new {
            return Task::none();
        }
        shown.path = new.map(Path::to_owned);
        let save = self.shared.save(shown, move |edit| match path {
            Some(path) => edit.set("path", path),
            None => edit.remove("path"),
        });
        save.map(Message::Shared)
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
    Choose,
    Picked(Picked),
    /// The chosen file was read: its path, or why it is refused.
    Checked(Result<String, String>),
    Preview(PathBuf, Thumbnail),
    Remove,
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
        // The file may have new content.
        self.preview = None;
        let scale = window::latest().and_then(window::scale_factor);
        Task::batch([scale.map(Message::Scale), self.refresh()])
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
            Message::Choose if !self.choosing => {
                self.choosing = true;
                self.refused = None;
                (self.picker)().map(Message::Picked)
            }
            Message::Choose => Task::none(),
            Message::Picked(Ok(Some(path))) => {
                Task::perform(picture::check(path), Message::Checked)
            }
            Message::Picked(picked) => {
                self.choosing = false;
                self.refused = picked.err();
                Task::none()
            }
            Message::Checked(checked) => {
                self.choosing = false;
                match checked {
                    Ok(path) => {
                        // The same path may now hold another image.
                        self.preview = None;
                        self.set(Some(path))
                    }
                    Err(reason) => {
                        self.refused = Some(reason);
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
            Message::Remove if !self.choosing => {
                self.refused = None;
                self.set(None)
            }
            Message::Remove => Task::none(),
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
            Message::DismissRefused => {
                self.refused = None;
                focus_in(ACTIONS)
            }
        };
        Task::batch([task, self.refresh()])
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        let error = self.shared.error().or(self.lockscreen.error());
        let refused: Element<'a, Message> = match &self.refused {
            Some(reason) => {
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
            Some(_) => self.body(theme),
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
    fn body<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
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
        let choose = (!self.choosing).then_some(Message::Choose);
        let remove = (!self.choosing && self.path().is_some()).then_some(Message::Remove);
        let actions = row![
            press(theme, "Choose image", choose),
            press(theme, "Remove wallpaper", remove),
        ]
        .spacing(theme.sizes.pill_gap)
        .wrap();
        let line = |words: String| {
            text::secondary(theme, CHROME, words)
                .width(Fill)
                .wrapping(Wrapping::WordOrGlyph)
        };
        let own = own.map(|own| {
            line(format!(
                "The lock screen does not use this image: it has a wallpaper of its own, \
                 {own}, set as `wallpaper` under [lockscreen] in config.toml."
            ))
        });
        column![]
            .push(preview)
            .push(line(words))
            .push(container(actions).id(ACTIONS))
            .push(line(when.to_owned()))
            .push(own)
            .push(line(
                "The login screen is set separately, with `use_on_login_screen` and \
                 `login_screen_path` under [wallpaper] in config.toml."
                    .to_owned(),
            ))
            .spacing(theme.sizes.island_gap)
            .into()
    }
}
