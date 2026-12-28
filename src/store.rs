//! The one way a page loads, saves and follows the user's settings.
//!
//! [`Store`] stands for the Midgard config folder. A page asks it for the part that it
//! shows, and keeps the [`Followed`] that it gets:
//!
//! - [`Store::table`]: one table of the shared `config.toml`, as the page's own type.
//! - [`Store::selection`]: the theme, the mode and the motion setting in `theme.toml`.
//! - [`Store::themes`]: the installed themes. [`Followed::create`],
//!   [`Followed::rename`] and [`Followed::change`] save the user's own theme files, on the same thread and in the same order.
//!
//! `midgard-config` and `midgard-theme` decide where the files are and how they are
//! changed. Nothing here knows a path.
//!
//! # In a page
//!
//! ```
//! use iced::{Element, Subscription, Task};
//! use ivaldi::store::{Event, Followed, Store, Table};
//! use serde::Deserialize;
//!
//! #[derive(Clone, Default, Deserialize)]
//! #[serde(default)]
//! struct Panel {
//!     position: String,
//! }
//!
//! #[derive(Clone)]
//! enum Message {
//!     Settings(Event<Panel>),
//!     Move(String),
//!     Dismiss,
//! }
//!
//! struct Page {
//!     panel: Followed<Table<Panel>>,
//! }
//!
//! impl Page {
//!     fn new(store: &Store) -> Self {
//!         Self { panel: store.table("panel") }
//!     }
//!
//!     // The first event brings the settings, so the page loads nothing in `opened`.
//!     fn subscription(&self) -> Subscription<Message> {
//!         self.panel.events().map(Message::Settings)
//!     }
//!
//!     fn update(&mut self, message: Message) -> Task<Message> {
//!         match message {
//!             Message::Settings(event) => self.panel.update(event),
//!             Message::Move(position) => {
//!                 let shown = Panel { position: position.clone() };
//!                 let save = self.panel.save(shown, |edit| edit.set("position", position));
//!                 return save.map(Message::Settings);
//!             }
//!             Message::Dismiss => self.panel.dismiss(),
//!         }
//!         Task::none()
//!     }
//! }
//! ```
//!
//! The page draws [`Followed::value`], which is `None` until the first event, and shows
//! [`Followed::error`] as a message.
//!
//! # What a page can rely on
//!
//! - **The UI thread never waits for a file.** One thread of the store does all reads and
//!   saves, one after the other. Saves land in the order of the calls, so the last value
//!   wins.
//! - **A save changes only the given keys**, in the file as it is at that moment. All else
//!   in the file stays, comments and changes by other programs included.
//! - **A control does not jump.** While saves run, the value is the one that the page set
//!   last. After the last one it is what the file says, read after that save. A read that
//!   is older than the last answer is ignored.
//! - **After a failed save** the value is again what the file says, and the error says
//!   why. A file that cannot be read gives the last value that could be, or else the
//!   defaults, which are what the apps use. The message of a failed save stays until the
//!   next change or until the user dismisses it, whatever happens to the file meanwhile.
//! - **A save runs even when its page is left.** The program does not end before the last
//!   save has, within a limit: see [`Store::finish`]. A failed save is also reported on
//!   stderr, for when no page is left to show it.
//! - **A save does not wait for the desktop's color scheme**, which has a thread of its
//!   own. When modes change faster than it can be written, the newest one wins.
//!
//! An event only updates the value. Do not save in answer to one: that would loop.

mod file;
#[cfg(test)]
mod tests;
mod themes;
mod written;

use std::error::Error as StdError;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use iced::futures::channel::{mpsc as async_mpsc, oneshot};
use iced::futures::executor::block_on;
use iced::futures::{SinkExt, Stream};
use iced::{Subscription, Task, stream};
use midgard::live::system;
use midgard::theme::{Preference, Selection};
use midgard_config::{Config, ConfigError, Edit};
use serde::de::DeserializeOwned;

use file::Files;
pub use file::{Choice, File, Installed, Looks, Source, Table, Themes};
pub use written::{From, Key, Written};

/// The user's settings files, and the thread that reads and saves them.
///
/// The program has one, and gives a clone of it to each page. Two stores do not know the
/// order of each other's saves.
#[derive(Clone)]
pub struct Store {
    jobs: mpsc::Sender<Job>,
    /// Tells the subscriptions of two stores apart.
    place: Config,
    /// The thread that tells the desktop's color scheme of a new mode.
    color_scheme: mpsc::Sender<Scheme>,
    page_dirs: Arc<[PathBuf]>,
}

type ColorScheme = Box<dyn Fn(&Selection) + Send>;

/// What the color scheme's thread is asked to do.
enum Scheme {
    Write(Selection),
    /// Answer when all that was asked before is written.
    Done(mpsc::Sender<()>),
}

type Job = Box<dyn FnOnce(&mut Worker) + Send>;

impl Store {
    /// The settings of this user. The environment of the process decides the folder. No
    /// file is read until a page asks.
    #[allow(clippy::new_without_default)] // It reads the environment.
    pub fn new() -> Self {
        Self::start(Files::new(), Box::new(sync_color_scheme))
    }

    /// The settings in `dir`, in place of the Midgard config folder, with the installed
    /// themes under it too. The desktop's color scheme is not touched. For tests.
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        Self::in_dir_with_color_scheme(dir, |_| {})
    }

    /// As [`Store::in_dir`], but `write` is told of each change of the mode, in place of
    /// the desktop's color scheme. For tests.
    pub fn in_dir_with_color_scheme(
        dir: impl Into<PathBuf>,
        write: impl Fn(&Selection) + Send + 'static,
    ) -> Self {
        Self::start(Files::in_dir(dir.into()), Box::new(write))
    }

    fn start(files: Files, write: ColorScheme) -> Self {
        let place = files.config.clone();
        let page_dirs = files.env.data_search_dirs("pages").into();
        let (jobs, queue) = mpsc::channel::<Job>();
        let mut worker = Worker { files, reads: 0 };
        // The thread ends when the last clone of the store is gone. If it cannot start,
        // each job answers with an error, because the queue is gone.
        let started = thread::Builder::new()
            .name("settings".to_owned())
            .spawn(move || queue.into_iter().for_each(|job| job(&mut worker)));
        if let Err(error) = started {
            report(&error);
        }
        let (color_scheme, queue) = mpsc::channel();
        // Apart from the thread above, so that a desktop service that hangs holds up no
        // save. It ends when the last sender is gone.
        let started = thread::Builder::new()
            .name("color-scheme".to_owned())
            .spawn(move || write_color_schemes(&queue, &write));
        if let Err(error) = started {
            report(&error);
        }
        Self {
            jobs,
            place,
            color_scheme,
            page_dirs,
        }
    }

    /// One top-level table of `config.toml`, such as `"panel"`.
    ///
    /// `T` describes it as in [`Config::load`]: put `#[serde(default)]` on the type. A
    /// table with keys that are not known in advance can be a map.
    pub fn table<T>(&self, name: impl Into<String>) -> Followed<Table<T>>
    where
        T: DeserializeOwned + Default + Clone + Send + Sync + 'static,
    {
        Followed::new(self.clone(), Table::new(name.into()))
    }

    /// The theme, the mode and the motion setting that the user chose.
    pub fn selection(&self) -> Followed<Choice> {
        Followed::new(self.clone(), Choice)
    }

    /// The installed themes.
    pub fn themes(&self) -> Followed<Themes> {
        Followed::new(self.clone(), Themes)
    }

    /// The folders where apps install their page files, in search order: the user's, then
    /// the system's. They may not exist.
    pub fn page_dirs(&self) -> &[PathBuf] {
        &self.page_dirs
    }

    /// Waits until all saves that were asked for have ended, and the desktop's color
    /// scheme is written, for at most `limit`. Returns whether they have. Blocks, so call
    /// it only when the window is gone.
    pub fn finish(&self, limit: Duration) -> bool {
        let (done, wait) = mpsc::channel();
        let color_scheme = self.color_scheme.clone();
        // Through the saves' thread, so that it comes after what they ask of the other.
        let job: Job = Box::new(move |_| {
            let _ = color_scheme.send(Scheme::Done(done));
        });
        let _ = self.jobs.send(job);
        // Without one of the threads there is nothing to wait for: `done` is dropped.
        !matches!(
            wait.recv_timeout(limit),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }

    /// Queues `job` now, so the order of the calls is the order of the work. The answer
    /// is an error only when the thread could not start.
    fn ask<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Worker) -> R + Send + 'static,
    ) -> oneshot::Receiver<R> {
        let (answer, wait) = oneshot::channel();
        let job: Job = Box::new(move |worker| drop(answer.send(job(worker))));
        let _ = self.jobs.send(job);
        wait
    }
}

/// The store's thread.
struct Worker {
    files: Files,
    /// How many reads there were.
    reads: u64,
}

impl Worker {
    fn read<F: File>(&mut self, file: &F) -> Reading<F::Value> {
        self.reads += 1;
        Reading {
            number: self.reads,
            found: guard(Error::Load, || file.read(&self.files)),
        }
    }

    fn save<F: File>(
        &mut self,
        file: &F,
        change: impl FnOnce(&Files) -> Result<(), Error>,
    ) -> Event<F::Value> {
        let saved = guard(Error::Save, || change(&self.files));
        if let Err(error) = &saved {
            report(error);
        }
        Event(News::Saved(saved, self.read(file)))
    }
}

/// Runs work that calls code of a page. A panic there must not end the thread, or the
/// saves of every other page would be lost.
fn guard<T>(kind: fn(Cause) -> Error, work: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(kind(cause("the program made a mistake"))))
}

/// The work of the color scheme's thread. Of the modes that wait, only the newest is
/// written, so that the color scheme never ends on an older one than `theme.toml`.
fn write_color_schemes(queue: &mpsc::Receiver<Scheme>, write: &ColorScheme) {
    while let Ok(first) = queue.recv() {
        let mut newest: Option<Selection> = None;
        let mut done = Vec::new();
        for job in std::iter::once(first).chain(queue.try_iter()) {
            match job {
                // `auto` writes nothing, so it does not take the place of a mode that waits.
                Scheme::Write(next) if next.mode != Preference::Auto || newest.is_none() => {
                    newest = Some(next);
                }
                Scheme::Write(_) => {}
                Scheme::Done(answer) => done.push(answer),
            }
        }
        if let Some(selection) = newest {
            // A panic must not end the thread.
            let _ = catch_unwind(AssertUnwindSafe(|| write(&selection)));
        }
        for answer in done {
            let _ = answer.send(());
        }
    }
}

/// GTK and Qt apps follow this and not `theme.toml`. The change is saved by now, so a
/// failure is not the page's: it goes to stderr.
fn sync_color_scheme(selection: &Selection) {
    if let Err(error) = block_on(system::sync_color_scheme(selection)) {
        report(&error);
    }
}

/// `eprintln!` would panic when stderr is closed.
fn report(error: &dyn fmt::Display) {
    let _ = writeln!(io::stderr(), "ivaldi: {error}");
}

/// Why settings could not be loaded, saved or followed. Its text is ready to be shown.
#[derive(Debug, Clone)]
pub enum Error {
    /// The file, or the part of it that was asked for, cannot be read.
    Load(Cause),
    /// The file is as it was before the save.
    Save(Cause),
    /// A new theme file was written, but `theme.toml` is as it was.
    Unselected(Cause),
    /// The value is right for now, but later changes by other programs will not show.
    Follow(Cause),
}

/// What the library said.
pub type Cause = Arc<dyn StdError + Send + Sync>;

fn cause(error: impl Into<Box<dyn StdError + Send + Sync>>) -> Cause {
    Arc::from(error.into())
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(cause) => write!(f, "The settings cannot be read: {cause}"),
            Self::Save(cause) => write!(f, "The change was not saved: {cause}"),
            Self::Unselected(cause) => write!(
                f,
                "Your copy of the theme was saved, but it could not be chosen: {cause}"
            ),
            Self::Follow(cause) => {
                write!(f, "Changes by other programs will not show here: {cause}")
            }
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        let (Self::Load(cause) | Self::Save(cause) | Self::Unselected(cause) | Self::Follow(cause)) =
            self;
        Some(&**cause)
    }
}

/// News about the settings, for [`Followed::update`].
#[derive(Debug, Clone)]
pub struct Event<T>(News<T>);

impl<T> Event<T> {
    /// Whether this is the answer to a save that failed. For a page with many controls,
    /// which shows the failure at the control that it belongs to.
    pub fn is_failed_save(&self) -> bool {
        matches!(self.0, News::Saved(Err(_), _))
    }
}

#[derive(Debug, Clone)]
enum News<T> {
    Read(Reading<T>),
    /// A save has ended, and this is what the file says after it.
    Saved(Result<(), Error>, Reading<T>),
    NotFollowed(Error),
}

/// What the file said at one moment.
#[derive(Debug, Clone)]
struct Reading<T> {
    /// A higher number is a later read, with every save before it.
    number: u64,
    found: Result<T, Error>,
}

impl<T> Reading<T> {
    /// The answer when there is no thread to read with. It counts as the first read, so it
    /// gives the page the defaults to show with the error.
    fn missing(error: Error) -> Self {
        Self {
            number: 1,
            found: Err(error),
        }
    }
}

fn no_thread() -> Cause {
    cause("the program could not start a thread")
}

/// A part of the settings, as a page shows it. See the [module docs](self).
pub struct Followed<F: File> {
    store: Store,
    file: F,
    /// What the controls show.
    value: Option<F::Value>,
    /// What the file said last.
    on_disk: Option<F::Value>,
    /// The number of the reading in `on_disk`.
    newest: u64,
    /// How many saves have not answered yet.
    saving: usize,
    /// Why the file cannot be read or followed.
    error: Option<Error>,
    /// Why the last save failed. Kept apart, so that news about the file cannot replace
    /// it or take it away.
    failed: Option<Error>,
}

impl<F: File> Followed<F> {
    fn new(store: Store, file: F) -> Self {
        Self {
            store,
            file,
            value: None,
            on_disk: None,
            newest: 0,
            saving: 0,
            error: None,
            failed: None,
        }
    }

    /// What the controls show. `None` until the file was read once.
    pub fn value(&self) -> Option<&F::Value> {
        self.value.as_ref()
    }

    /// What to show as a message: a failed save, or else a problem with the file. A
    /// failed save stays until the user makes another change or dismisses it. A problem
    /// with the file goes away when the file is mended.
    pub fn error(&self) -> Option<&Error> {
        self.failed.as_ref().or(self.error.as_ref())
    }

    /// Whether a save that the page asked for has not answered yet.
    pub fn is_saving(&self) -> bool {
        self.saving > 0
    }

    /// The user has read the message. A problem with the file that was behind a failed
    /// save shows next.
    pub fn dismiss(&mut self) {
        if self.failed.take().is_none() {
            self.error = None;
        }
    }

    /// The settings now, and again after each change to the file. For the page's
    /// `subscription`, which runs while the page is open.
    pub fn events(&self) -> Subscription<Event<F::Value>> {
        let follow = Follow {
            store: self.store.clone(),
            file: self.file.clone(),
        };
        Subscription::run_with(follow, Follow::events)
    }

    /// Takes the news in. Give it every event of [`events`](Self::events) and of a save.
    pub fn update(&mut self, event: Event<F::Value>) {
        match event.0 {
            News::Read(reading) => self.take(reading),
            News::Saved(saved, reading) => {
                self.saving -= 1;
                self.take(reading);
                if let Err(error) = saved {
                    self.failed = Some(error);
                }
            }
            News::NotFollowed(error) => self.error = Some(error),
        }
    }

    fn take(&mut self, reading: Reading<F::Value>) {
        // Tasks and subscriptions do not wait for each other, so an old one can be late.
        if reading.number > self.newest {
            self.newest = reading.number;
            match reading.found {
                Ok(value) => {
                    self.on_disk = Some(value);
                    if matches!(self.error, Some(Error::Load(_))) {
                        self.error = None;
                    }
                }
                Err(error) => {
                    self.on_disk.get_or_insert_default();
                    self.error = Some(error);
                }
            }
        }
        if self.saving == 0 {
            self.value.clone_from(&self.on_disk);
        }
    }

    /// A save is about to be queued.
    fn begin(&mut self) {
        if self.saving == 0 {
            self.failed = None;
        }
        self.saving += 1;
    }

    /// Queues a save. `value` is what the controls show until it has ended.
    fn queue(
        &mut self,
        value: Option<F::Value>,
        change: impl FnOnce(&Files) -> Result<(), Error> + Send + 'static,
    ) -> Task<Event<F::Value>> {
        self.begin();
        self.value = value;
        let file = self.file.clone();
        // Queued here and not in the task, which iced may run in another order or drop.
        let answer = self.store.ask(move |worker| worker.save(&file, change));
        Task::future(async move {
            answer.await.unwrap_or_else(|_| {
                let error = Error::Save(no_thread());
                let reading = Reading::missing(error.clone());
                Event(News::Saved(Err(error), reading))
            })
        })
    }
}

impl<T> Followed<Table<T>>
where
    T: DeserializeOwned + Default + Clone + Send + Sync + 'static,
{
    /// Saves the changes that `edit` makes to the table: see [`Edit::set`] and
    /// [`Edit::remove`]. The page must return the task from its `update`.
    ///
    /// `value` is the table with these changes in it, for the controls to show until the
    /// save has ended.
    pub fn save(
        &mut self,
        value: T,
        edit: impl for<'a> FnOnce(Edit<'a>) -> Edit<'a> + Send + 'static,
    ) -> Task<Event<T>> {
        let table = self.file.name.clone();
        self.queue(Some(value), move |files| {
            let saved = edit(files.config.edit(&table)).save();
            saved.map(drop).map_err(|error| Error::Save(cause(error)))
        })
    }

    /// As [`save`](Self::save), for a change that depends on what the file says when the
    /// save has its turn, such as one that must not undo what another program changed.
    ///
    /// `change` gets the table as it is then, an empty edit of it, which it fills in and saves
    /// itself, and a way to read the table again after that. Without a file there is no
    /// table. It runs on the store's thread, and not at all when the table cannot be read.
    pub fn save_with(
        &mut self,
        value: T,
        change: impl for<'a> FnOnce(
            Option<T>,
            Edit<'a>,
            &dyn Fn() -> Option<T>,
        ) -> Result<(), ConfigError>
        + Send
        + 'static,
    ) -> Task<Event<T>> {
        let table = self.file.clone();
        self.queue(Some(value), move |files| {
            let now = table.read(files).map_err(|error| match error {
                Error::Load(cause) => Error::Save(cause),
                other => other,
            })?;
            let now = files.has_settings().then_some(now);
            let again = || {
                let now = table.read(files).ok()?;
                files.has_settings().then_some(now)
            };
            change(now, files.config.edit(&table.name), &again)
                .map_err(|error| Error::Save(cause(error)))
        })
    }
}

impl Followed<Choice> {
    /// Saves what `change` changes in the choice. The page must return the task from its
    /// `update`.
    ///
    /// `change` runs twice: on the value that the controls show, and on what the file says
    /// when the save has its turn. So it should set only what the user changed; another
    /// program may have changed the rest.
    ///
    /// When the save changes the mode, the desktop's color scheme follows, which GTK and
    /// Qt apps read. A page has nothing to do for that.
    pub fn save(
        &mut self,
        change: impl Fn(&mut Selection) + Send + 'static,
    ) -> Task<Event<Selection>> {
        let mut shown = self.value.clone();
        if let Some(shown) = &mut shown {
            change(shown);
        }
        let color_scheme = self.store.color_scheme.clone();
        self.queue(shown, move |files| {
            save_choice(files, &color_scheme, change).map_err(Error::Save)
        })
    }
}

/// Saves what `change` changes in what `theme.toml` says now.
fn save_choice(
    files: &Files,
    color_scheme: &mpsc::Sender<Scheme>,
    change: impl FnOnce(&mut Selection),
) -> Result<(), Cause> {
    let mut selection = file::read_selection(files)?;
    let mode = selection.mode;
    change(&mut selection);
    files.config.save_selection(&selection).map_err(cause)?;
    if selection.mode != mode {
        let _ = color_scheme.send(Scheme::Write(selection));
    }
    Ok(())
}

/// What the subscription of [`Followed::events`] is made of, and known by.
struct Follow<F> {
    store: Store,
    file: F,
}

impl<F: Hash> Hash for Follow<F> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.store.place.hash(state);
        self.file.hash(state);
    }
}

impl<F: File> Follow<F> {
    fn events(&self) -> impl Stream<Item = Event<F::Value>> + use<F> {
        let (store, file) = (self.store.clone(), self.file.clone());
        stream::channel(1, async move |mut out: async_mpsc::Sender<_>| {
            // Watched before it is read, so that no change falls between the two.
            let watched = file.clone();
            let mut signal = store.ask(move |worker| watched.watch(&worker.files)).await;
            loop {
                let reader = file.clone();
                let reading = store.ask(move |worker| worker.read(&reader)).await;
                let reading =
                    reading.unwrap_or_else(|_| Reading::missing(Error::Load(no_thread())));
                if out.send(Event(News::Read(reading))).await.is_err() {
                    return;
                }
                let Ok(signal) = &mut signal else { return };
                loop {
                    match signal.next().await {
                        Some(Ok(())) => break,
                        Some(Err(error)) => {
                            let _ = out.send(Event(News::NotFollowed(error))).await;
                        }
                        None => return,
                    }
                }
            }
        })
    }
}
