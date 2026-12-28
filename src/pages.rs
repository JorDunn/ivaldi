//! The pages of the window: the [`Page`] trait and the [`registry`].
//!
//! # Adding a page
//!
//! 1. Write the page in a module of its own under `src/pages/` and implement [`Page`].
//! 2. Declare the module here and add one [`entry`] to [`registry`].
//!
//! An app that ships a page file needs no code here: [`from_files`] finds the file, and
//! [`form`] draws it.
//!
//! A page loads, saves and follows settings through the [`store`](ivaldi::store), whose
//! documentation has an example, and shows what failed with
//! [`notice::failure`](crate::notice::failure).
//!
//! The window lists the page, finds it in a search, draws its title and scrolls it. A page
//! knows nothing about the window, and the window knows nothing about any one page.

mod about;
mod appearance;
mod broken;
mod displays;
mod form;
mod input;
mod key_bindings;
mod layout;
mod niri;
mod wallpaper;

#[cfg(test)]
pub(crate) use displays::{Clock, Displays};
#[cfg(test)]
pub(crate) use input::Input;
#[cfg(test)]
pub(crate) use key_bindings::KeyBindings;
#[cfg(test)]
pub(crate) use layout::Layout;
use std::any::Any;
use std::io::{self, Write};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
#[cfg(test)]
pub(crate) use wallpaper::{Picked, Wallpaper};

use iced::futures::channel::oneshot;
use iced::{Element, Subscription, Task};
use ivaldi::niri::Places;
use ivaldi::page_files::{self, Found};
use ivaldi::store::Store;
use midgard::{Icon, Theme};

/// Every page, in the order of the list. The first one is open when the window opens.
///
/// `places` says where the user's niri config can be, and the socket of niri.
pub fn registry(store: &Store, places: &Places) -> Vec<Entry> {
    vec![
        entry(about::About::new(store)),
        entry(appearance::Appearance::new(store)),
        entry(wallpaper::Wallpaper::new(store)),
        entry(input::Input::new(store, places)),
        entry(displays::Displays::new(store, places)),
        entry(layout::Layout::new(store, places)),
        entry(key_bindings::KeyBindings::new(store, places)),
        entry(niri::Niri::new(places)),
    ]
}

/// Pages for the end of the list, which were not known when the window opened.
#[derive(Clone)]
pub struct Late(Arc<dyn Fn() -> Vec<Entry> + Send + Sync>);

impl Late {
    /// `make` runs on the UI thread, because a page cannot go from one thread to another.
    pub fn new(make: impl Fn() -> Vec<Entry> + Send + Sync + 'static) -> Self {
        Self(Arc::new(make))
    }

    pub fn entries(&self) -> Vec<Entry> {
        (self.0)()
    }
}

/// Finds the page files that apps install, and makes a page of each one. When some do not
/// load, one more page has the reasons, which also go to stderr.
pub fn from_files(store: &Store) -> Task<Late> {
    let (answer, wait) = oneshot::channel();
    let dirs = store.page_dirs().to_vec();
    // A thread of its own, so that a slow disk holds up neither the window nor a save.
    let started = thread::Builder::new()
        .name("page-files".to_owned())
        .spawn(move || {
            let found = page_files::find(&dirs);
            broken::report(&found.broken, io::stderr().lock());
            let _ = answer.send(found);
        });
    if let Err(error) = started {
        let _ = writeln!(io::stderr(), "ivaldi: no page files are read: {error}");
    }
    let store = store.clone();
    // Without an answer the thread is gone, and there are no pages.
    Task::future(async { Arc::new(wait.await.unwrap_or_default()) }).map(move |found| {
        let store = store.clone();
        Late::new(move || file_pages(&store, &found))
    })
}

fn file_pages(store: &Store, found: &Found) -> Vec<Entry> {
    let pages = found.pages.iter();
    let mut entries: Vec<_> = pages
        .enumerate()
        .map(|(place, page)| entry(form::Form::new(store, page.clone(), place)))
        .collect();
    if !found.broken.is_empty() {
        entries.push(entry(broken::BrokenFiles::new(&found.broken)));
    }
    entries
}

/// `text`, cut after `letters`. For text of others that is drawn or measured often.
fn clip(text: &str, letters: usize) -> String {
    match text.char_indices().nth(letters) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// How long a closing window waits for the tasks of [`Page::left`].
pub const CLOSE_LIMIT: Duration = Duration::from_secs(5);

/// One page of settings, with its own state and its own messages.
///
/// Only [`title`](Page::title) and [`view`](Page::view) are required. The UI thread runs
/// every method, so none of them may wait or touch a file: return a [`Task`] for that.
pub trait Page: 'static {
    /// What the page's controls and tasks send. Only this page gets it, in
    /// [`update`](Page::update). A page without messages uses
    /// [`Infallible`](std::convert::Infallible).
    type Message: Clone + Send + Sync + 'static;

    /// The page's name, for the list and for the heading above the page.
    fn title(&self) -> &str;

    /// The icon in the list.
    fn icon(&self) -> Option<Icon> {
        None
    }

    /// More words that find the page in a search, such as the names of its settings. The
    /// title already does.
    fn keywords(&self) -> Vec<&str> {
        Vec::new()
    }

    /// Runs each time the user opens the page: the place to load what it shows.
    fn opened(&mut self) -> Task<Self::Message> {
        Task::none()
    }

    /// Runs each time the user leaves the page: the place to finish or undo what it
    /// started. It runs when another page is opened, and on the open page when the window
    /// closes, with the close button or at the compositor's request. Opening the page
    /// that is already open does not leave it. It does **not** run when the program is
    /// killed or crashes, so nothing that must survive that may depend on it.
    ///
    /// The messages of the returned task still reach [`update`](Page::update) after the
    /// page is left.
    ///
    /// When the window closes, it waits for this task, and for the task of every page
    /// left before that still runs. It runs this method once: a second request to close
    /// does nothing. Meanwhile the controls of the page do nothing. It does not wait for
    /// a task that [`update`](Page::update) returns, so put all the work, such as a save,
    /// in the task returned here. A save through the [`store`](ivaldi::store) needs
    /// nothing here: the program waits for it, within the same limit.
    ///
    /// The wait has a limit: [`CLOSE_LIMIT`] (5 seconds) after the window gets the
    /// request, the program ends, and all work that still runs is cut off. The limit
    /// holds when the work never ends, panics or blocks its thread, and when this method
    /// itself never returns. A task that panics never counts as ended, so a later close
    /// takes until the limit, even when the page was left long before.
    ///
    /// The limit starts only when the request reaches the window. The compositor's
    /// request arrives as a message, and tasks that block their threads can hold up every
    /// message, so a task must do blocking work on a thread of its own. A panic in this
    /// task also stops the [`opened`](Page::opened) task of the page that replaces it,
    /// and a panic in this method ends the program.
    fn left(&mut self) -> Task<Self::Message> {
        Task::none()
    }

    /// Answers a message. It can arrive while another page is open, when a task of this
    /// page ends late.
    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        let _ = message;
        Task::none()
    }

    /// Follows changes from outside the page. It runs only while the page is open.
    fn subscription(&self) -> Subscription<Self::Message> {
        Subscription::none()
    }

    /// Draws the page, without its title. Style it for
    /// [`Chrome::Window`](midgard::Chrome::Window). The window scrolls it, so its height
    /// must not be `Fill`. Every control has to take the keyboard focus: wrap one that
    /// iced gives none, such as a button, in [`focusable`](crate::focus::focusable).
    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Self::Message>;
}

/// A page in the [`registry`], with the type of its messages hidden.
pub type Entry = Box<dyn AnyPage>;

/// Puts a page in the [`registry`].
pub fn entry(page: impl Page) -> Entry {
    Box::new(page)
}

/// A message of some page. The window passes it back to the page that sent it.
#[derive(Clone)]
pub struct PageMessage(Arc<dyn Any + Send + Sync>);

impl PageMessage {
    fn new(message: impl Send + Sync + 'static) -> Self {
        Self(Arc::new(message))
    }
}

/// What the window calls: [`Page`] without its message type. Every [`Page`] has it, so
/// never implement it by hand.
pub trait AnyPage {
    fn title(&self) -> &str;
    fn icon(&self) -> Option<Icon>;
    fn keywords(&self) -> Vec<&str>;
    fn opened(&mut self) -> Task<PageMessage>;
    fn left(&mut self) -> Task<PageMessage>;
    fn update(&mut self, message: PageMessage) -> Task<PageMessage>;
    fn subscription(&self) -> Subscription<PageMessage>;
    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, PageMessage>;
}

impl<P: Page> AnyPage for P {
    fn title(&self) -> &str {
        Page::title(self)
    }

    fn icon(&self) -> Option<Icon> {
        Page::icon(self)
    }

    fn keywords(&self) -> Vec<&str> {
        Page::keywords(self)
    }

    fn opened(&mut self) -> Task<PageMessage> {
        Page::opened(self).map(PageMessage::new)
    }

    fn left(&mut self) -> Task<PageMessage> {
        Page::left(self).map(PageMessage::new)
    }

    fn update(&mut self, message: PageMessage) -> Task<PageMessage> {
        let message = message
            .0
            .downcast::<P::Message>()
            .expect("the window gives a page only its own messages");
        Page::update(self, Arc::unwrap_or_clone(message)).map(PageMessage::new)
    }

    fn subscription(&self) -> Subscription<PageMessage> {
        Page::subscription(self).map(PageMessage::new)
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, PageMessage> {
        Page::view(self, theme).map(PageMessage::new)
    }
}
