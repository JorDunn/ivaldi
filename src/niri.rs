//! Reads the user's niri config, the way niri 26.04 does, and says what it makes of the two
//! files that Midgard has niri include. It only ever reads: no niri file is written here or
//! anywhere else in this program. It has no UI code.
//!
//! [`read`] gives a [`Snapshot`]: the file that niri reads, and the user's top-level
//! settings with those of every included file in their place, in the order in which niri
//! merges them. An [`Item::Include`] marks where one of Midgard's files is included, so the
//! settings before and after it can be told apart. What Midgard's own files hold is not in
//! the list.
//!
//! ```no_run
//! use ivaldi::niri::{self, Item, Midgard, Places};
//!
//! let found = niri::read(&Places::from_process());
//! let state = found.state(Midgard::Main);
//! // The user's `output` blocks.
//! for item in found.items.iter().flatten() {
//!     if let Item::Node(node) = item
//!         && node.name == "output"
//!     {
//!         println!("{:?} in {}", node.arguments, node.file.display());
//!     }
//! }
//! ```
//!
//! # What niri does, and where its source says so
//!
//! All of it is niri's tag `v26.04`.
//!
//! - The config is `NIRI_CONFIG` when that is set and not empty. Otherwise it is
//!   `niri/config.kdl` in `XDG_CONFIG_HOME` (when absolute) or `~/.config`, if that file
//!   exists, and `/etc/niri/config.kdl` if not (`src/main.rs`, `config_path`). niri's
//!   `--config` option and its `load-config-file` action cannot be seen from another program.
//! - `include` is a node of the top level. Its one argument is a path: `~` as a whole first
//!   part is the home folder, and any other relative path starts at the folder of the file
//!   that has the line. There are no variables. `optional=true` excuses a missing file and
//!   nothing else. A file cannot include itself, and nine files deep is the most
//!   (`niri-config/src/lib.rs`).
//! - The files are KDL 1.0, read by `knuffel`, which is the parser used here.
//!
//! - A section, such as `layout`, can be in each file only once. What adds up, such as
//!   `output` and `window-rule`, can be there more often (`niri-config/src/lib.rs`).
//!
//! Only the KDL, the `include` lines and the number of the sections are checked. A setting
//! that niri does not accept is not noticed here.

pub mod key_names;
pub mod outputs;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use iced::futures::channel::mpsc;
use knuffel::ast::{Literal, SpannedNode};
use knuffel::span::Span;
use midgard_config::niri::{MAIN_FILE, OUTPUTS_FILE};

/// The largest file that is read. niri's own default config is about 30 KiB.
pub const MAX_FILE: usize = 256 * 1024;
/// The most that is read over all files, and the most files. Includes that include many
/// files, each many times, grow without bound.
const MAX_TOTAL: usize = 1024 * 1024;
const MAX_FILES: usize = 100;
/// The most `{` and `/*` in one file. The parser calls itself for each level of them, so
/// their number bounds the stack that it needs.
pub const MAX_NESTING: usize = 1000;
/// The stack of the thread that parses: far more than [`MAX_NESTING`] levels take.
const STACK: usize = 128 * 1024 * 1024;
/// niri's limit: an include of this depth is refused.
const RECURSION_LIMIT: usize = 10;
/// The nodes that one file can have more than once. A second one of any other makes niri
/// refuse the config.
const REPEATED: [&str; 7] = [
    "output",
    "spawn-at-startup",
    "spawn-sh-at-startup",
    "window-rule",
    "layer-rule",
    "workspace",
    "include",
];
/// How often the files are looked at, as often as niri does.
const LOOK: Duration = Duration::from_millis(500);

/// Where a niri config can be, and the socket of the niri that runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Places {
    /// The file that `NIRI_CONFIG` names.
    pub niri_config: Option<PathBuf>,
    /// The folder of the user's configs, `~/.config` or `XDG_CONFIG_HOME`.
    pub config_home: Option<PathBuf>,
    /// The home folder, for `~` in an include line.
    pub home: Option<PathBuf>,
    /// The system's niri config.
    pub system: PathBuf,
    /// The IPC socket that `NIRI_SOCKET` names, for [`outputs`].
    pub socket: Option<PathBuf>,
}

impl Places {
    /// The places of this process.
    pub fn from_process() -> Self {
        Self::from_vars(|name| std::env::var_os(name), std::env::home_dir())
    }

    /// The places for these environment variables and this home folder.
    pub fn from_vars(var: impl Fn(&str) -> Option<OsString>, home: Option<PathBuf>) -> Self {
        let path = |name: &str| {
            var(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let config_home = path("XDG_CONFIG_HOME")
            .filter(|path| path.is_absolute())
            .or_else(|| home.as_ref().map(|home| home.join(".config")));
        Self {
            niri_config: path("NIRI_CONFIG"),
            config_home,
            home,
            system: PathBuf::from("/etc/niri/config.kdl"),
            socket: path("NIRI_SOCKET"),
        }
    }

    /// Everything under `dir`, so that a test reads nothing of the machine that it runs on.
    pub fn in_dir(dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref();
        Self {
            niri_config: None,
            config_home: Some(dir.join("config")),
            home: Some(dir.join("home")),
            system: dir.join("etc/niri/config.kdl"),
            socket: Some(dir.join("niri.sock")),
        }
    }

    /// The user's own niri config, whether or not it exists.
    pub fn user_config(&self) -> Option<PathBuf> {
        let folder = self.config_home.as_ref()?;
        Some(folder.join("niri/config.kdl"))
    }
}

/// One of the two files that Midgard has niri include.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Midgard {
    /// The monitors.
    Outputs,
    /// Everything else.
    Main,
}

impl Midgard {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Outputs => OUTPUTS_FILE,
            Self::Main => MAIN_FILE,
        }
    }
}

/// A node of the user's config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    /// The arguments that are strings, such as the name of an `output`.
    pub arguments: Vec<String>,
    /// The properties whose value is a string or a boolean, such as `app-id` of a `match`,
    /// in the order of their names.
    pub properties: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// The file that has it.
    pub file: Arc<Path>,
}

/// One entry of the config, in the order in which niri merges it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// The line that includes one of Midgard's files.
    Include(Midgard),
    /// A top-level node of the user's.
    Node(Node),
}

/// What niri makes of one of Midgard's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// It is included, and none of the user's settings takes over.
    Included,
    NotIncluded,
    /// It is included, but these settings of the user's are on the wrong side of it. One
    /// in an included file names that file.
    Misplaced(Vec<String>),
    /// Why it cannot be told.
    Unknown(String),
}

/// The niri config at one moment.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// The file that niri reads, where there is one.
    pub config: Option<PathBuf>,
    /// It is the system's, because the user has none.
    pub system: bool,
    /// The settings, or why they cannot be told.
    pub items: Result<Vec<Item>, String>,
    /// What niri makes of the two files, in the order of [`Midgard`].
    states: [State; 2],
    /// Each file that was tried, as it was just before. Empty when none could be.
    seen: Seen,
}

type Seen = Vec<(PathBuf, Option<Stamp>)>;

/// The file that niri reads, whether it is the system's, and what is in it.
type Found = (Option<PathBuf>, bool, Result<Vec<Item>, String>);

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        (&self.config, self.system, &self.items) == (&other.config, other.system, &other.items)
    }
}

impl Snapshot {
    fn new((config, system, items): Found, seen: Seen) -> Self {
        let state = |file| state(file, config.as_deref(), &items);
        Self {
            states: [state(Midgard::Outputs), state(Midgard::Main)],
            config,
            system,
            items,
            seen,
        }
    }

    /// What niri makes of `file`.
    pub fn state(&self, file: Midgard) -> &State {
        &self.states[file as usize]
    }

    /// Whether a file that was read, or looked for, is now another one.
    fn stale(&self) -> bool {
        // Without any, the read did not even start.
        self.seen.is_empty() || self.seen.iter().any(|(path, seen)| stamp(path) != *seen)
    }
}

/// What niri makes of `file`, when it reads `config` and finds `items` there.
fn state(file: Midgard, config: Option<&Path>, items: &Result<Vec<Item>, String>) -> State {
    let items = match items {
        Ok(items) => items,
        Err(reason) => return State::Unknown(reason.clone()),
    };
    let mut lines = items
        .iter()
        .enumerate()
        .filter(|(_, item)| **item == Item::Include(file))
        .map(|(at, _)| at);
    // For a monitor the first block counts, and so does the first line. For all else the
    // later setting wins, so the last line counts.
    let line = match file {
        Midgard::Outputs => lines.next(),
        Midgard::Main => lines.next_back(),
    };
    let Some(line) = line else {
        return State::NotIncluded;
    };
    let wrong_side = match file {
        Midgard::Outputs => &items[..line],
        Midgard::Main => &items[line + 1..],
    };
    let mut settings = Vec::new();
    for item in wrong_side {
        let Item::Node(node) = item else { continue };
        // Where it is, when that is not the file that niri was given.
        let elsewhere = match node.file.file_name() {
            Some(name) if Some(&*node.file) != config => {
                format!(" (in {})", name.to_string_lossy())
            }
            _ => String::new(),
        };
        match file {
            Midgard::Outputs if node.name == "output" => {
                let name = node.arguments.first().map_or("", String::as_str);
                settings.push(format!("output \"{name}\"{elsewhere}"));
            }
            Midgard::Main if ["input", "layout", "binds"].contains(&&*node.name) => {
                let children = node.children.iter();
                settings.extend(
                    children.map(|child| format!("{}: {}{elsewhere}", node.name, child.name)),
                );
            }
            _ => {}
        }
    }
    let mut seen = HashSet::new();
    settings.retain(|setting| seen.insert(setting.clone()));
    if settings.is_empty() {
        State::Included
    } else {
        State::Misplaced(settings)
    }
}

/// The device, inode, length and times of a file.
type Stamp = (u64, u64, u64, [i64; 4]);

fn stamp(path: &Path) -> Option<Stamp> {
    let file = fs::metadata(path).ok()?;
    let times = [
        file.mtime(),
        file.mtime_nsec(),
        file.ctime(),
        file.ctime_nsec(),
    ];
    Some((file.dev(), file.ino(), file.len(), times))
}

/// Reads the config that niri reads. Blocks on the file system, so never call it on the UI
/// thread.
pub fn read(places: &Places) -> Snapshot {
    parse(STACK, |seen| read_here(places, seen))
}

/// Runs `read` on a thread with this much stack. It fills in the files that it looks at, so
/// that they are watched also when it fails.
fn parse(stack: usize, read: impl FnOnce(&mut Seen) -> Found + Send) -> Snapshot {
    let mut seen = Seen::new();
    let spawned = thread::scope(|scope| {
        thread::Builder::new()
            .name("niri-parse".to_owned())
            .stack_size(stack)
            .spawn_scoped(scope, || read(&mut seen))
            .map(|reader| reader.join())
    });
    let found = match spawned {
        Ok(Ok(found)) => found,
        Ok(Err(_)) => failed("the program made a mistake while it read it"),
        Err(error) => failed(&format!("it cannot be read: {error}")),
    };
    Snapshot::new(found, seen)
}

fn failed(reason: &str) -> Found {
    (None, false, Err(reason.to_owned()))
}

/// As [`read`], on this thread.
fn read_here(places: &Places, seen: &mut Seen) -> Found {
    let mut look = |path: &Path| {
        seen.push((path.to_owned(), stamp(path)));
        path.exists()
    };
    let user = places.user_config();
    let (config, system) = match &places.niri_config {
        Some(own) => {
            look(own);
            (Some(own.clone()), false)
        }
        None => match &user {
            Some(user) if look(user) => (Some(user.clone()), false),
            _ if look(&places.system) => (Some(places.system.clone()), true),
            _ => (None, false),
        },
    };
    let items = match &config {
        None => {
            let tried = user.iter().chain([&places.system]);
            let tried: Vec<_> = tried.map(|path| path.display().to_string()).collect();
            Err(format!(
                "There is no niri config at {}.",
                tried.join(" or ")
            ))
        }
        Some(config) if config.is_relative() => Err(format!(
            "NIRI_CONFIG is a relative path, {}, which starts at the folder that niri was \
             started in.",
            config.display()
        )),
        Some(config) => {
            // Midgard's files are beside the user's config, also while niri reads the
            // system's.
            let beside = if system {
                user.as_deref()
            } else {
                Some(&**config)
            };
            let folder = beside.and_then(Path::parent).map(Path::to_path_buf);
            let mut reader = Reader {
                home: places.home.clone(),
                folder,
                stack: HashSet::from([config.clone()]),
                items: Vec::new(),
                files: 0,
                bytes: 0,
                seen,
            };
            reader
                .text(config)
                .map_err(|error| match error {
                    Refused::Missing => format!("{} does not exist.", config.display()),
                    Refused::Because(reason) => reason,
                })
                .and_then(|text| reader.file(config, &text, 0, None))
                .map(|()| reader.items)
        }
    };
    (config, system, items)
}

/// Why a file was not read.
enum Refused {
    Missing,
    Because(String),
}

/// Walks the config and the files that it includes.
struct Reader<'a> {
    home: Option<PathBuf>,
    /// Where Midgard's files are.
    folder: Option<PathBuf>,
    /// The files that are being read, so that none includes itself.
    stack: HashSet<PathBuf>,
    items: Vec<Item>,
    files: usize,
    bytes: usize,
    seen: &'a mut Seen,
}

impl Reader<'_> {
    /// The text of a file, within the limits.
    fn text(&mut self, path: &Path) -> Result<String, Refused> {
        let because = |what: &str| Refused::Because(format!("{} {what}.", path.display()));
        let error = |error: io::Error| match error.kind() {
            io::ErrorKind::NotFound => Refused::Missing,
            _ => because(&format!("cannot be read: {error}")),
        };
        // Not opened before it is known to be a file: the open of a pipe waits for a writer.
        if !fs::metadata(path).map_err(error)?.is_file() {
            return Err(because("is not a file"));
        }
        let mut bytes = Vec::new();
        let limit = MAX_FILE as u64 + 1;
        File::open(path)
            .and_then(|file| file.take(limit).read_to_end(&mut bytes))
            .map_err(error)?;
        if bytes.len() > MAX_FILE {
            return Err(because("is too large to be checked"));
        }
        self.files += 1;
        self.bytes += bytes.len();
        if self.files > MAX_FILES || self.bytes > MAX_TOTAL {
            return Err(Refused::Because(
                "The config and the files that it includes are too much to check.".to_owned(),
            ));
        }
        let text = String::from_utf8(bytes).map_err(|_| because("is not UTF-8 text"))?;
        let nested = text.matches('{').count() + text.matches("/*").count();
        if nested > MAX_NESTING {
            return Err(because("is nested too deeply to be checked"));
        }
        Ok(text)
    }

    /// Takes in the nodes of one file. `midgard` is the file of Midgard's that it is, or is
    /// included by.
    fn file(
        &mut self,
        path: &Path,
        text: &str,
        depth: usize,
        midgard: Option<Midgard>,
    ) -> Result<(), String> {
        let name = path.display().to_string();
        let document = knuffel::parse_ast::<Span>(&name, text)
            .map_err(|_| format!("{name} is not valid KDL. `niri validate` shows where."))?;
        let file: Arc<Path> = path.into();
        let mut sections = HashSet::new();
        for node in &document.nodes {
            let section = &**node.node_name;
            if !REPEATED.contains(&section) && !sections.insert(section) {
                return Err(format!(
                    "{name} has more than one `{section}` section, which niri refuses."
                ));
            }
            if &**node.node_name == "include" {
                self.include(path, node, depth, midgard)?;
            } else if midgard.is_none() {
                self.items.push(Item::Node(kept(node, &file)));
            }
        }
        Ok(())
    }

    fn include(
        &mut self,
        from: &Path,
        node: &SpannedNode<Span>,
        depth: usize,
        midgard: Option<Midgard>,
    ) -> Result<(), String> {
        let line = |what: &str| format!("{} has an `include` line {what}.", from.display());
        let path = match node.arguments.first().map(|argument| &*argument.literal) {
            Some(Literal::String(path)) => PathBuf::from(&**path),
            _ => return Err(line("without a path")),
        };
        if node.arguments.len() > 1 || node.children().next().is_some() {
            return Err(line("with more than one path"));
        }
        let mut optional = false;
        for (name, value) in &node.properties {
            match (&***name, &*value.literal) {
                ("optional", Literal::Bool(value)) => optional = *value,
                _ => return Err(line("with something other than `optional=true`")),
            }
        }

        let path = match path.strip_prefix("~") {
            Ok(rest) => match &self.home {
                Some(home) => home.join(rest),
                None => return Err(line("with `~`, and there is no home folder")),
            },
            Err(_) => from.parent().unwrap_or(Path::new("")).join(path),
        };
        let depth = depth + 1;
        if depth == RECURSION_LIMIT {
            return Err(line("that is too deep: niri reads no further"));
        }
        if !matches!(path.components().next_back(), Some(Component::Normal(_))) {
            return Err(line("whose path is not the name of a file"));
        }
        if !self.stack.insert(path.clone()) {
            return Err(format!("{} includes itself.", path.display()));
        }

        let own = midgard.or_else(|| self.midgard(&path));
        if let (None, Some(file)) = (midgard, own) {
            self.items.push(Item::Include(file));
        }
        self.seen.push((path.clone(), stamp(&path)));
        match self.text(&path) {
            Ok(text) => self.file(&path, &text, depth, own)?,
            Err(Refused::Missing) if optional => {}
            Err(Refused::Missing) => {
                return Err(format!(
                    "{} is included without `optional=true` and does not exist.",
                    path.display()
                ));
            }
            Err(Refused::Because(reason)) => return Err(reason),
        }
        self.stack.remove(&path);
        Ok(())
    }

    /// Which of Midgard's files `path` is.
    fn midgard(&self, path: &Path) -> Option<Midgard> {
        let folder = self.folder.as_deref()?;
        let mut files = [Midgard::Outputs, Midgard::Main].into_iter();
        files.find(|file| same_file(path, &folder.join(file.file_name())))
    }
}

/// Whether two paths lead to one file, which need not exist.
fn same_file(a: &Path, b: &Path) -> bool {
    let resolved = |path: &Path| {
        fs::canonicalize(path).ok().or_else(|| {
            let folder = fs::canonicalize(path.parent()?).ok()?;
            Some(folder.join(path.file_name()?))
        })
    };
    a == b || resolved(a).is_some_and(|a| Some(a) == resolved(b))
}

fn kept(node: &SpannedNode<Span>, file: &Arc<Path>) -> Node {
    let arguments = node.arguments.iter();
    let properties = node.properties.iter();
    Node {
        properties: properties
            .filter_map(|(name, value)| {
                let value = match &*value.literal {
                    Literal::String(text) => text.to_string(),
                    Literal::Bool(value) => value.to_string(),
                    _ => return None,
                };
                Some((name.to_string(), value))
            })
            .collect(),
        name: node.node_name.to_string(),
        arguments: arguments
            .filter_map(|argument| match &*argument.literal {
                Literal::String(text) => Some(text.to_string()),
                _ => None,
            })
            .collect(),
        children: node.children().map(|child| kept(child, file)).collect(),
        file: file.clone(),
    }
}

/// The config as it is, and again each time that it changes. A thread of its own reads and
/// watches, and ends soon after the receiver is dropped.
pub fn follow(places: &Places) -> mpsc::UnboundedReceiver<Arc<Snapshot>> {
    let (out, found) = mpsc::unbounded();
    let places = places.clone();
    let failure = out.clone();
    let run = move || watch(&places, &out);
    let started = thread::Builder::new()
        .name("niri-config".to_owned())
        .spawn(run);
    if let Err(error) = started {
        let found = failed(&format!("it cannot be read: {error}"));
        let _ = failure.unbounded_send(Arc::new(Snapshot::new(found, Seen::new())));
    }
    found
}

/// Sends the config to `out` as it is, and again each time that it changes, until nothing
/// receives it any more.
fn watch(places: &Places, out: &mpsc::UnboundedSender<Arc<Snapshot>>) {
    let mut last: Option<Arc<Snapshot>> = None;
    while !out.is_closed() {
        if last.as_ref().is_none_or(|last| last.stale()) {
            let now = Arc::new(read(places));
            // Also when only its files changed, so that those are watched from now on.
            if last.as_ref() != Some(&now) {
                let _ = out.unbounded_send(now.clone());
            }
            last = Some(now);
        }
        thread::sleep(LOOK);
    }
}
