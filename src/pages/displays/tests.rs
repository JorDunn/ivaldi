//! What the page saves and when it takes that back, without a window: nothing here draws a
//! frame, except where a test looks for words.

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc::channel;
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::Instant;

use iced::advanced::subscription::into_recipes;
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced_test::runtime::{Action, task};
use iced_test::selector::Candidate;
use iced_test::simulator::Simulator;
use ivaldi::niri::outputs::Shown;
use midgard::theme::Mode as Look;
use midgard_config::Config;
use tempfile::TempDir;

use super::*;

/// Far longer than any step takes.
const PATIENCE: Duration = Duration::from_secs(20);

const INCLUDE: &str = "include optional=true \"midgard-outputs.kdl\"\n";

const LAPTOP: &str = "eDP-1";
const DELL: &str = "DP-3";
/// The name that the settings of the monitor at [`DELL`] get.
const DELL_NAME: &str = "Dell Inc. U2720Q 1234";

fn mode(text: &str) -> Mode {
    text.parse().unwrap()
}

fn laptop() -> Output {
    let modes = ["2256x1504@59.999", "2256x1504@48", "1920x1200@60.001"];
    Output {
        connector: LAPTOP.to_owned(),
        make: "BOE".to_owned(),
        model: "0x0BCA".to_owned(),
        serial: None,
        modes: modes.map(mode).to_vec(),
        mode: Some(mode("2256x1504@59.999")),
        shown: Some(Shown {
            x: 0,
            y: 0,
            scale: 1.5,
        }),
    }
}

fn dell() -> Output {
    Output {
        connector: DELL.to_owned(),
        make: "Dell Inc.".to_owned(),
        model: "U2720Q".to_owned(),
        serial: Some("1234".to_owned()),
        modes: vec![mode("3840x2160@59.997")],
        mode: Some(mode("3840x2160@59.997")),
        shown: Some(Shown {
            x: 1504,
            y: -20,
            scale: 1.0,
        }),
    }
}

/// The page with two monitors, on a folder and a time of its own.
struct Trial {
    // First, so that a save that `Drop` asks for has its folder.
    page: Displays,
    store: Store,
    /// How much time has gone by. Only this moves the page's clock, so the real time that a
    /// step takes on a busy machine does not count.
    later: Arc<Mutex<Duration>>,
    dir: TempDir,
}

impl Trial {
    fn new(config: &str) -> Self {
        Self::with(config, INCLUDE)
    }

    fn with(config: &str, niri: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.toml"), config).unwrap();
        fs::create_dir_all(dir.path().join("config/niri")).unwrap();
        fs::write(dir.path().join("config/niri/config.kdl"), niri).unwrap();
        let store = Store::in_dir(dir.path());
        let places = Places::in_dir(dir.path());
        let later = Arc::new(Mutex::new(Duration::ZERO));
        let shift = later.clone();
        let start = Instant::now();
        let clock = Clock::new(move || start + *shift.lock().unwrap());
        let mut trial = Self {
            page: Displays::with_clock(&store, &places, clock),
            store,
            later,
            dir,
        };
        trial.read();
        trial.send(Message::Outputs(Arc::new(Ok(vec![dell(), laptop()]))));
        trial.send(Message::Config(Arc::new(niri::read(&places))));
        trial
    }

    /// Gives the page what is in the file now.
    fn read(&mut self) {
        let recipes = into_recipes(self.page.table.events());
        for recipe in recipes {
            let mut events = recipe.stream(stream::pending().boxed());
            let event = block_on(events.next()).unwrap();
            self.send(Message::Settings(event));
        }
    }

    fn send(&mut self, message: Message) {
        let task = self.page.update(message);
        self.run(task);
    }

    fn run(&mut self, task: Task<Message>) {
        let Some(mut actions) = task::into_stream(task) else {
            return;
        };
        let start = Instant::now();
        while let Some(action) = block_on(actions.next()) {
            assert!(start.elapsed() < PATIENCE, "the task does not end");
            if let Action::Output(message) = action {
                self.send(message);
            }
        }
    }

    fn set(&mut self, connector: &str, key: Key, value: impl Into<Value>) {
        self.send(Message::Set(control(connector, key), Some(value.into())));
    }

    fn unset(&mut self, connector: &str, key: Key) {
        self.send(Message::Set(control(connector, key), None));
    }

    /// Types `texts` in the fields and presses Enter.
    fn write(&mut self, connector: &str, key: Key, texts: &[&str]) {
        for (at, text) in texts.iter().enumerate() {
            let text = (*text).to_owned();
            self.send(Message::Typed(control(connector, key), at, text));
        }
        self.send(Message::Commit(control(connector, key)));
    }

    /// Chooses Keep for all changes so far.
    fn keep(&mut self) {
        self.send(Message::Keep(self.page.changes));
    }

    /// Lets this much time go by.
    fn wait(&mut self, time: Duration) {
        *self.later.lock().unwrap() += time;
        self.send(Message::Tick);
    }

    fn leave(&mut self) {
        let left = self.page.left();
        self.run(left);
    }

    fn config(&self) -> String {
        assert!(self.store.finish(PATIENCE));
        fs::read_to_string(self.dir.path().join("config.toml")).unwrap()
    }

    fn write_config(&self, config: &str) {
        fs::write(self.dir.path().join("config.toml"), config).unwrap();
    }

    fn saved(&self) -> Shared {
        assert!(self.store.finish(PATIENCE));
        saved_in(&self.dir)
    }

    fn asks(&self) -> bool {
        self.page.check.is_some()
    }

    fn deny(&self) {
        self.access(0o500);
    }

    fn allow(&self) {
        assert!(self.store.finish(PATIENCE));
        self.access(0o700);
    }

    fn access(&self, mode: u32) {
        fs::set_permissions(self.dir.path(), Permissions::from_mode(mode)).unwrap();
    }

    /// The labels of a menu.
    fn menu(&self, connector: &str, key: Key) -> Vec<String> {
        let offers = self.page.offers(&control(connector, key)).into_iter();
        offers.map(|offer| offer.label).collect()
    }

    fn reading(&self, connector: &str, key: Key) -> &Reading {
        let monitor = self.page.monitor(&control(connector, key)).unwrap();
        monitor.reading(key)
    }

    fn says(&self, part: &str) -> bool {
        let theme = Theme::classic(Look::Dark);
        let view = self.page.view(&theme);
        let size = iced::Size::new(1000.0, 4000.0);
        Simulator::with_size(iced::Settings::default(), size, view)
            .find(|target: Candidate<'_>| match target {
                Candidate::Text { content, .. } => content.contains(part).then_some(()),
                _ => None,
            })
            .is_ok()
    }
}

fn saved_in(dir: &TempDir) -> Shared {
    let loaded = Config::in_dir(dir.path()).load::<Shared>(Shared::TABLE);
    assert!(loaded.error.is_none(), "{:?}", loaded.error);
    loaded.settings
}

fn control(connector: &str, key: Key) -> Control {
    Control {
        connector: connector.to_owned(),
        key,
    }
}

/// The settings with comments, other tables and a monitor that is not there.
const MINE: &str = "# mine\n[panel]\nheight = 30 # tall\n\n[displays.eDP-1]\n# sharp\nscale = 1.5 # \
                    best\nextra = 1\n\n[displays.HDMI-A-1]\nscale = 3.0\n";

#[test]
fn a_change_that_is_kept_stays() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    assert!(trial.asks());
    assert_eq!(trial.config(), MINE.replace("1.5", "2.0"));
    trial.keep();
    assert!(!trial.asks());
    trial.wait(LIMIT * 2);
    assert_eq!(trial.config(), MINE.replace("1.5", "2.0"));
}

#[test]
fn without_an_answer_the_previous_value_is_back_when_the_time_is_over() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.wait(LIMIT - Duration::from_secs(5));
    assert_eq!(trial.config(), MINE.replace("1.5", "2.0"));
    trial.wait(Duration::from_secs(5));
    assert_eq!(trial.config(), MINE);
    assert!(!trial.asks());
    assert_eq!(
        *trial.reading(LAPTOP, Key::Scale),
        Reading::Fits(1.5.into())
    );
    assert!(trial.says("Nobody confirmed"));
    // Until the next change.
    trial.set(LAPTOP, Key::Scale, 2.0);
    assert!(!trial.says("Nobody confirmed"));
}

#[test]
fn revert_makes_a_key_unset_again() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Transform, "90");
    trial.set(LAPTOP, Key::Mode, "1920x1200@60.001");
    assert_eq!(
        trial.saved().get(LAPTOP).unwrap().transform,
        Some(Transform::Rotate90)
    );
    trial.send(Message::Revert);
    assert_eq!(trial.config(), MINE);
    assert!(!trial.asks());
    assert!(!trial.says("Nobody confirmed"));

    // Also for a monitor without a table. The library leaves the empty one there.
    let mut trial = Trial::new("# mine\n");
    trial.set(DELL, Key::Scale, 2.0);
    assert_eq!(trial.saved().get(DELL_NAME).unwrap().scale, Some(2.0));
    trial.send(Message::Revert);
    assert_eq!(trial.saved().list, []);
    assert!(trial.config().starts_with("# mine\n"));
}

#[test]
fn a_key_that_was_unset_by_the_user_gets_its_value_back() {
    let mut trial = Trial::new(MINE);
    trial.unset(LAPTOP, Key::Scale);
    assert_eq!(trial.saved().get(LAPTOP), None);
    trial.wait(LIMIT);
    assert_eq!(trial.saved().get(LAPTOP).unwrap().scale, Some(1.5));
    for comment in ["# mine", "# sharp", "# best", "# tall", "extra = 1"] {
        assert!(trial.config().contains(comment), "{comment}");
    }
}

#[test]
fn a_position_is_undone_however_it_is_written() {
    for written in [
        "[displays.eDP-1]\nposition = { x = 1, y = 2 } # here\n",
        "[displays.eDP-1.position]\n# across\nx = 1\ny = 2\n",
        "[displays.eDP-1]\nposition.x = 1\nposition.y = 2\n",
        "[displays]\neDP-1 = { position = { x = 1, y = 2 } }\n",
    ] {
        let mut trial = Trial::new(written);
        let before = trial.saved();
        trial.write(LAPTOP, Key::Position, &["7", "-8"]);
        let position = trial.saved().get(LAPTOP).unwrap().position.unwrap();
        assert_eq!((position.x, position.y), (7, -8), "{written}");
        trial.wait(LIMIT);
        assert_eq!(trial.config(), written);

        trial.write(LAPTOP, Key::Position, &["", ""]);
        assert_eq!(trial.saved().get(LAPTOP), None, "{written}");
        trial.read();
        assert_eq!(*trial.reading(LAPTOP, Key::Position), Reading::Unset);
        assert!(
            !trial.asks() || !trial.config().contains("x = "),
            "{written}"
        );
        trial.wait(LIMIT);
        assert_eq!(trial.saved(), before, "{written}");
    }
}

#[test]
fn another_change_joins_the_first_one_and_starts_the_time_again() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.wait(LIMIT - Duration::from_secs(1));
    trial.set(LAPTOP, Key::Scale, 3.0);
    trial.wait(LIMIT - Duration::from_secs(1));
    trial.set(DELL, Key::Transform, "180");
    trial.wait(LIMIT - Duration::from_secs(1));
    let saved = trial.saved();
    assert_eq!(saved.get(LAPTOP).unwrap().scale, Some(3.0));
    assert_eq!(
        saved.get(DELL_NAME).unwrap().transform,
        Some(Transform::Rotate180)
    );
    trial.wait(Duration::from_secs(1));
    assert_eq!(trial.saved().get(LAPTOP).unwrap().scale, Some(1.5));
    assert_eq!(trial.saved().get(DELL_NAME), None);
}

#[test]
fn going_back_by_hand_leaves_nothing_to_answer() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.set(LAPTOP, Key::Scale, 1.5);
    assert!(!trial.asks());
    assert_eq!(trial.config(), MINE);
    // The value that is there is no change.
    trial.set(LAPTOP, Key::Scale, 1.5);
    assert!(!trial.asks());
}

#[test]
fn a_change_that_is_not_saved_has_nothing_to_answer() {
    let mut trial = Trial::new(MINE);
    trial.deny();
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.allow();
    assert!(!trial.asks());
    assert_eq!(
        *trial.reading(LAPTOP, Key::Scale),
        Reading::Fits(1.5.into())
    );
    assert!(trial.says("The change was not saved"));
    assert!(trial.says("Not saved. The top of the page says why."));
    assert_eq!(trial.config(), MINE);
}

#[test]
fn a_change_that_is_not_saved_leaves_the_one_before_it_to_answer() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.wait(LIMIT / 2);
    trial.deny();
    trial.set(LAPTOP, Key::Scale, 3.0);
    trial.allow();
    assert!(trial.asks());
    assert_eq!(
        *trial.reading(LAPTOP, Key::Scale),
        Reading::Fits(2.0.into())
    );
    trial.wait(LIMIT);
    assert_eq!(trial.config(), MINE);
}

#[test]
fn an_undoing_that_fails_says_so_and_is_tried_until_it_works() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.deny();
    trial.wait(LIMIT);
    assert!(trial.says("could not be put back"));
    assert_eq!(
        *trial.reading(LAPTOP, Key::Scale),
        Reading::Fits(2.0.into())
    );
    // No change goes on top of it.
    trial.set(LAPTOP, Key::Transform, "90");
    assert!(trial.says("have to be put back first"));
    trial.wait(AGAIN);
    assert!(trial.says("could not be put back"));
    trial.allow();
    // Not before its time.
    trial.send(Message::Tick);
    assert_eq!(trial.config(), MINE.replace("1.5", "2.0"));
    trial.wait(AGAIN);
    assert_eq!(trial.config(), MINE);
    assert!(!trial.asks());
}

#[test]
fn after_a_failed_undoing_the_user_can_try_at_once_or_keep_the_change() {
    for (answer, config) in [
        (Message::Revert, MINE.to_owned()),
        (Message::Keep(1), MINE.replace("1.5", "2.0")),
    ] {
        let mut trial = Trial::new(MINE);
        trial.set(LAPTOP, Key::Scale, 2.0);
        trial.deny();
        trial.send(Message::Revert);
        trial.allow();
        trial.send(answer);
        assert!(!trial.asks());
        trial.wait(LIMIT);
        assert_eq!(trial.config(), config);
    }
}

#[test]
fn a_revert_that_works_at_the_second_try_is_still_the_users_own() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.deny();
    trial.send(Message::Revert);
    trial.allow();
    trial.wait(AGAIN);
    assert_eq!(trial.config(), MINE);
    assert!(!trial.says("Nobody confirmed"));
}

#[test]
fn a_file_that_is_broken_meanwhile_is_undone_when_it_is_mended() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    let changed = trial.config();
    trial.write_config(&format!("{changed}broken = \n"));
    trial.read();
    trial.wait(LIMIT);
    assert!(trial.says("could not be put back"));
    trial.write_config(&changed);
    trial.wait(AGAIN);
    assert_eq!(trial.config(), MINE);
}

#[test]
fn only_what_the_page_changed_is_undone() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.set(LAPTOP, Key::Transform, "90");
    trial.set(DELL, Key::Transform, "180");
    // Somebody edits one of the values, another key and another table. The page need not
    // know of it yet.
    let edited = trial
        .config()
        .replace("scale = 2.0", "scale = 1.25")
        .replace("height = 30", "height = 31")
        .replace("extra = 1", "extra = 2");
    trial.write_config(&edited);
    trial.wait(LIMIT);
    let config = trial.config();
    let wanted = MINE
        .replace("scale = 1.5", "scale = 1.25")
        .replace("height = 30", "height = 31")
        .replace("extra = 1", "extra = 2");
    assert!(config.starts_with(&wanted), "{config}");
    assert_eq!(trial.saved().get(DELL_NAME), None);
}

#[test]
fn an_edit_between_two_changes_is_what_comes_back() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.write_config(&trial.config().replace("2.0", "1.25"));
    trial.set(LAPTOP, Key::Scale, 3.0);
    trial.wait(LIMIT);
    assert_eq!(trial.config(), MINE.replace("1.5", "1.25"));
}

#[test]
fn an_edit_that_the_page_did_not_see_is_what_comes_back() {
    let mut trial = Trial::new(MINE);
    trial.write_config(&MINE.replace("1.5", "1.25"));
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.wait(LIMIT);
    assert_eq!(trial.config(), MINE.replace("1.5", "1.25"));
}

#[test]
fn a_file_that_is_gone_is_not_made_again() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    assert!(trial.store.finish(PATIENCE));
    fs::remove_file(trial.dir.path().join("config.toml")).unwrap();
    trial.wait(LIMIT);
    assert!(trial.store.finish(PATIENCE));
    assert!(!trial.dir.path().join("config.toml").exists());
    assert!(!trial.asks());
}

#[test]
fn a_file_or_table_that_is_gone_is_not_made_again_for_an_unset_key() {
    for written in [MINE, "displays.eDP-1.scale = 1.5\n"] {
        let mut trial = Trial::new(written);
        trial.unset(LAPTOP, Key::Scale);
        assert!(trial.store.finish(PATIENCE));
        fs::remove_file(trial.dir.path().join("config.toml")).unwrap();
        trial.wait(LIMIT);
        assert!(trial.store.finish(PATIENCE));
        assert!(!trial.dir.path().join("config.toml").exists());
        assert!(!trial.asks());
    }

    for left in [
        "",
        "[panel]\nheight = 30\n",
        "[displays.HDMI-A-1]\nscale = 3.0\n",
    ] {
        let mut trial = Trial::new(MINE);
        trial.unset(LAPTOP, Key::Scale);
        assert!(trial.store.finish(PATIENCE));
        trial.write_config(left);
        trial.wait(LIMIT);
        assert_eq!(trial.config(), left);
        assert!(!trial.asks());
    }
}

#[test]
fn an_unset_key_comes_back_however_it_was_written() {
    for written in [
        "[displays.eDP-1]\nscale = 1.5\n",
        "[displays]\neDP-1 = { scale = 1.5 }\n",
        "[displays]\neDP-1.scale = 1.5\n",
        "displays.eDP-1.scale = 1.5\n",
        "displays = { eDP-1 = { scale = 1.5 } }\n",
        "displays = { eDP-1.scale = 1.5 }\n",
    ] {
        let mut trial = Trial::new(written);
        trial.unset(LAPTOP, Key::Scale);
        assert_eq!(trial.saved().get(LAPTOP), None, "{written}");
        trial.wait(LIMIT);
        let scale = trial.saved().get(LAPTOP).and_then(|each| each.scale);
        assert_eq!(scale, Some(1.5), "{written}");
        assert!(!trial.asks());
    }
}

/// Two settings of a monitor, in each way that they can be written.
const PAIRS: [&str; 6] = [
    "[displays.eDP-1]\nscale = 1.5\ntransform = \"90\"\n",
    "[displays]\neDP-1 = { scale = 1.5, transform = \"90\" }\n",
    "[displays]\neDP-1.scale = 1.5\neDP-1.transform = \"90\"\n",
    "displays.eDP-1.scale = 1.5\ndisplays.eDP-1.transform = \"90\"\n",
    "displays = { eDP-1 = { scale = 1.5, transform = \"90\" } }\n",
    "displays = { eDP-1.scale = 1.5, eDP-1.transform = \"90\" }\n",
];

#[test]
fn two_unset_keys_of_a_monitor_come_back_whatever_ends_the_countdown() {
    let ends: [fn(&mut Trial); 4] = [
        |trial| trial.wait(LIMIT),
        |trial| trial.send(Message::Revert),
        Trial::leave,
        // The save fails first, and is tried again.
        |trial| {
            trial.deny();
            trial.wait(LIMIT);
            trial.allow();
            assert!(trial.asks());
            trial.wait(AGAIN);
        },
    ];
    for written in PAIRS {
        for (at, end) in ends.iter().enumerate() {
            for keys in [[Key::Scale, Key::Transform], [Key::Transform, Key::Scale]] {
                let mut trial = Trial::new(written);
                let before = trial.saved();
                for key in keys {
                    trial.unset(LAPTOP, key);
                }
                assert_eq!(trial.saved().get(LAPTOP), None);
                end(&mut trial);
                assert_eq!(trial.saved(), before, "{at} {keys:?} {written}");
                assert!(!trial.asks());
                assert!(!trial.says("changed by something else"));
            }
        }
    }
}

/// A step of [`every_short_order_of_changes_is_undone`], for one of its keys.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Set(usize),
    Unset(usize),
    /// Somebody else sets the key.
    Theirs(usize),
    /// Somebody else removes the table of the monitor of the first key.
    TableGone,
    FileGone,
}

/// The settings of the monitors as another program could write them.
fn written_out(displays: &toml::Table) -> String {
    let mut text = String::new();
    for (monitor, keys) in displays {
        text += &format!("[displays.{}]\n", quoted(monitor));
        for (key, value) in keys.as_table().unwrap() {
            text += &match value {
                Value::String(value) => format!("{key} = {value:?}\n"),
                Value::Float(value) => format!("{key} = {value:?}\n"),
                Value::Boolean(value) => format!("{key} = {value}\n"),
                other => unreachable!("{other:?} is not used here"),
            };
        }
    }
    text
}

/// Runs all orders of up to three of the steps on each of these files, and compares what is
/// left with what somebody else alone would have left.
fn undo_all_orders(files: &[&str], keys: &[(&str, Key)]) {
    thread::scope(|scope| {
        for written in files {
            scope.spawn(|| undo_all_orders_of(written, keys));
        }
    });
}

fn undo_all_orders_of(written: &str, keys: &[(&str, Key)]) {
    let new = |key: Key, theirs: bool| -> Value {
        match (key, theirs) {
            (Key::Scale, false) => 2.0.into(),
            (Key::Scale, true) => 1.25.into(),
            (Key::Transform, false) => "180".into(),
            (Key::Transform, true) => "270".into(),
            (Key::Off, theirs) => theirs.into(),
            _ => unreachable!("not used here"),
        }
    };
    let mut steps = vec![Step::TableGone, Step::FileGone];
    for at in 0..keys.len() {
        steps.extend([Step::Set(at), Step::Unset(at), Step::Theirs(at)]);
    }
    let is_ours = |step: &Step| matches!(step, Step::Set(_) | Step::Unset(_));
    let mut orders: Vec<Vec<Step>> = vec![Vec::new()];
    for from in 0.. {
        let Some(order) = orders.get(from).cloned() else {
            break;
        };
        for step in steps.iter().filter(|_| order.len() < 3) {
            // Two steps of somebody else are one: the page sees only what comes out.
            if is_ours(step) || order.last().is_some_and(is_ours) {
                orders.push([&order[..], &[*step]].concat());
            }
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let config = Config::in_dir(dir.path());
    let load = || {
        let loaded = config.load::<toml::Table>(Shared::TABLE);
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        path.exists().then_some(loaded.settings)
    };
    let values = |table: &Option<toml::Table>| -> Vec<Option<Value>> {
        let value = |&(monitor, key): &(&str, Key)| {
            let table = table.as_ref()?;
            check::value(table, monitor, key).cloned()
        };
        keys.iter().map(value).collect()
    };
    for order in &orders {
        fs::write(&path, written).unwrap();
        let ledger = Ledger::default();
        // Without the page.
        let mut wanted = values(&load());
        for (monitor, _) in keys {
            let mut set = keys.iter().zip(&wanted);
            let is_set = set.any(|((other, _), value)| other == monitor && value.is_some());
            assert!(is_set, "nothing to lose for {monitor} in\n{written}");
        }
        for step in order {
            let now = load();
            match *step {
                Step::Set(at) | Step::Unset(at) => {
                    let (monitor, key) = keys[at];
                    let to = matches!(step, Step::Set(_)).then(|| new(key, false));
                    let edit = config.edit(Shared::TABLE);
                    ledger
                        .change(now.as_ref(), &edit, &load, monitor, key, to)
                        .unwrap();
                }
                Step::Theirs(at) => {
                    let (monitor, key) = keys[at];
                    let name = format!("{}.{}", quoted(monitor), key.name());
                    let edit = config.edit(Shared::TABLE);
                    edit.set(&name, new(key, true)).save().unwrap();
                    wanted[at] = Some(new(key, true));
                }
                Step::TableGone => {
                    // Nobody can remove what is not there.
                    let gone = now.and_then(|mut now| {
                        now.remove(keys[0].0)?;
                        Some(now)
                    });
                    if let Some(rest) = gone {
                        fs::write(&path, written_out(&rest)).unwrap();
                        for (at, (monitor, _)) in keys.iter().enumerate() {
                            if *monitor == keys[0].0 {
                                wanted[at] = None;
                            }
                        }
                    }
                }
                Step::FileGone => {
                    let _ = fs::remove_file(&path);
                    wanted.fill(None);
                }
            }
        }
        let now = load();
        let first = values(&now);
        let edit = config.edit(Shared::TABLE);
        ledger.undo(now.as_ref(), &edit).unwrap();
        assert_eq!(values(&load()), wanted, "{order:?} from\n{written}");
        // It says that all came back only when it did.
        let theirs = order.iter().any(|step| !is_ours(step));
        assert!(theirs || ledger.end() == End::All, "{order:?}");
        assert!(ledger.end() != End::None || values(&load()) == first);
    }
}

#[test]
fn every_short_order_of_changes_is_undone() {
    let keys = [
        (LAPTOP, Key::Scale),
        (LAPTOP, Key::Transform),
        (LAPTOP, Key::Off),
    ];
    undo_all_orders(&PAIRS, &keys);
    let single = PAIRS.map(|pair| {
        let pair = pair.replace("displays.eDP-1.transform = \"90\"\n", "");
        let pair = pair.replace(", eDP-1.transform = \"90\"", "");
        let pair = pair.replace(", transform = \"90\"", "");
        pair.replace("eDP-1.transform = \"90\"\n", "")
            .replace("transform = \"90\"\n", "")
    });
    undo_all_orders(&single.each_ref().map(String::as_str), &keys);
}

#[test]
fn every_short_order_of_changes_to_two_monitors_is_undone() {
    let keys = [
        (LAPTOP, Key::Scale),
        (DELL, Key::Scale),
        (DELL, Key::Transform),
    ];
    let both = PAIRS.map(|pair| {
        let one = |name: &str| pair.replace("eDP-1", name);
        match pair {
            // Inline tables are on one line.
            _ if pair.starts_with("displays = ") => {
                let first = one(LAPTOP).replace(" }\n", "");
                let second = one(DELL).replace("displays = { ", "");
                let close = if pair.contains("eDP-1 =") { " }" } else { "" };
                let first = first.trim_end_matches(" }");
                format!("{first}{close}, {second}")
            }
            _ => one(LAPTOP) + &one(DELL).replace("[displays]\n", ""),
        }
    });
    undo_all_orders(&both.each_ref().map(String::as_str), &keys);
}

#[test]
fn a_key_that_was_set_and_unset_on_the_way_loses_no_other_one() {
    let mut trial = Trial::new("displays.eDP-1.scale = 1.5\n");
    trial.set(LAPTOP, Key::Transform, "90");
    trial.unset(LAPTOP, Key::Scale);
    trial.unset(LAPTOP, Key::Transform);
    trial.wait(LIMIT);
    let saved = trial.saved();
    let saved = saved.get(LAPTOP).unwrap();
    assert_eq!((saved.scale, saved.transform), (Some(1.5), None));
}

#[test]
fn a_table_that_is_gone_stays_so_when_the_page_makes_it_again() {
    for written in PAIRS {
        let mut trial = Trial::new(written);
        trial.unset(LAPTOP, Key::Scale);
        assert!(trial.store.finish(PATIENCE));
        trial.write_config("# all gone\n");
        trial.read();
        trial.set(LAPTOP, Key::Transform, "180");
        trial.wait(LIMIT);
        assert_eq!(trial.saved().get(LAPTOP), None, "{written}");
    }
}

#[test]
fn a_table_that_somebody_else_made_and_removed_is_theirs() {
    let mut trial = Trial::new("displays.eDP-1.scale = 1.5\n");
    // This save takes the table away.
    trial.unset(LAPTOP, Key::Scale);
    assert!(trial.store.finish(PATIENCE));
    trial.write_config("[displays.eDP-1]\ntransform = \"90\"\n");
    trial.set(DELL, Key::Scale, 2.0);
    assert!(trial.store.finish(PATIENCE));
    trial.write_config("");
    trial.wait(LIMIT);
    assert_eq!(trial.config(), "");
}

#[test]
fn an_undoing_keeps_the_way_of_writing() {
    let written = "displays.eDP-1.scale = 1.5\n";
    let mut trial = Trial::new(written);
    trial.set(LAPTOP, Key::Transform, "90");
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.wait(LIMIT);
    assert_eq!(trial.config(), written);
    // Also when the table would be empty on the way.
    trial.set(LAPTOP, Key::Transform, "90");
    trial.unset(LAPTOP, Key::Scale);
    trial.wait(LIMIT);
    assert_eq!(trial.config(), written);
}

#[test]
fn an_undoing_with_nothing_to_put_back_saves_nothing() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.write_config(&trial.config().replace("2.0", "1.25"));
    // So it cannot fail either.
    trial.deny();
    trial.wait(LIMIT);
    trial.allow();
    assert!(!trial.asks());
}

#[test]
fn the_page_says_when_something_was_not_put_back() {
    let all = "so the previous ones were put back";
    let some = "put back, except where the settings file was changed by something else";
    let none = "None of the previous display settings were put back";
    // One of two values.
    for asked in [false, true] {
        let mut trial = Trial::new(PAIRS[0]);
        trial.unset(LAPTOP, Key::Transform);
        trial.set(LAPTOP, Key::Scale, 2.0);
        trial.write_config(&trial.config().replace("2.0", "1.25"));
        if asked {
            trial.send(Message::Revert);
        } else {
            trial.wait(LIMIT);
        }
        assert!(trial.says(some) && !trial.says(all));
        assert_eq!(trial.says("Nobody confirmed"), !asked);
        let saved = trial.saved();
        let saved = saved.get(LAPTOP).unwrap();
        let wanted = (Some(1.25), Some(Transform::Rotate90));
        assert_eq!((saved.scale, saved.transform), wanted);
    }
    // The only one, and one of a file that is gone.
    let mut trial = Trial::new(PAIRS[0]);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.write_config(&trial.config().replace("2.0", "1.25"));
    trial.wait(LIMIT);
    assert!(trial.says(none) && !trial.says(all));
    let mut trial = Trial::new(PAIRS[0]);
    trial.set(LAPTOP, Key::Scale, 2.0);
    assert!(trial.store.finish(PATIENCE));
    fs::remove_file(trial.dir.path().join("config.toml")).unwrap();
    trial.wait(LIMIT);
    assert!(trial.says(none) && !trial.says(all));
    // Somebody else put the old value back, so nothing is missing.
    let mut trial = Trial::new(PAIRS[0]);
    trial.set(LAPTOP, Key::Scale, 2.0);
    assert!(trial.store.finish(PATIENCE));
    trial.write_config(PAIRS[0]);
    trial.wait(LIMIT);
    assert!(trial.says(all));
    // An edit that a later change of the page noted already.
    let mut trial = Trial::new(PAIRS[0]);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.write_config(&trial.config().replace("2.0", "1.25"));
    trial.set(LAPTOP, Key::Transform, "180");
    trial.wait(LIMIT);
    assert!(trial.says(some));
    // Of the same key: that edit is the previous value then, and comes back.
    let mut trial = Trial::new(PAIRS[0]);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.write_config(&trial.config().replace("2.0", "1.25"));
    trial.set(LAPTOP, Key::Scale, 3.0);
    trial.wait(LIMIT);
    assert!(trial.says(all));
    assert_eq!(trial.saved().get(LAPTOP).unwrap().scale, Some(1.25));
}

#[test]
fn a_change_after_the_table_is_gone_does_not_bring_the_old_value_back() {
    let mut trial = Trial::new(MINE);
    trial.unset(LAPTOP, Key::Scale);
    assert!(trial.store.finish(PATIENCE));
    trial.write_config("");
    trial.read();
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.wait(LIMIT);
    assert_eq!(trial.saved().get(LAPTOP), None);
}

#[test]
fn a_monitor_that_is_unplugged_meanwhile_is_undone_too() {
    let mut trial = Trial::new(MINE);
    trial.set(DELL, Key::Scale, 2.0);
    trial.send(Message::Outputs(Arc::new(Ok(vec![laptop()]))));
    assert!(trial.asks());
    assert!(trial.says("Keep the new display settings?"));
    trial.wait(LIMIT);
    assert_eq!(trial.saved().get(DELL_NAME), None);
}

#[test]
fn leaving_the_page_undoes_the_change() {
    let mut trial = Trial::new(MINE);
    trial.send(Message::Typed(control(DELL, Key::Scale), 0, "2".to_owned()));
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.leave();
    assert_eq!(trial.config(), MINE);
    assert!(!trial.asks());
    // The user who comes back sees why, and no draft.
    assert!(trial.says("Nobody confirmed"));
    assert!(trial.page.drafts.is_empty());
    // Without a change there is nothing to do.
    assert!(task::into_stream(trial.page.left()).is_none());
}

#[test]
fn a_page_that_was_left_tries_until_the_undoing_works() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.deny();
    // Each look at the clock is a second later, so that the tries follow each other.
    let looks = Mutex::new(Instant::now());
    trial.page.clock = Clock::new(move || {
        let mut now = looks.lock().unwrap();
        *now += Duration::from_secs(1);
        *now
    });
    let dir = trial.dir.path().to_owned();
    let (failed, wait) = channel();
    thread::spawn(move || {
        let _ = wait.recv_timeout(PATIENCE);
        fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
    });
    let left = trial.page.left();
    let mut actions = task::into_stream(left).unwrap();
    let start = Instant::now();
    // The task ends only when all is back.
    while let Some(action) = block_on(actions.next()) {
        assert!(start.elapsed() < PATIENCE, "it never works");
        if let Action::Output(message) = action {
            trial.send(message);
        }
        if let Some(Phase::Failed { .. }) = trial.page.check.as_ref().map(|check| &check.phase) {
            let _ = failed.send(());
        }
    }
    assert!(!trial.asks());
    assert_eq!(trial.config(), MINE);
}

#[test]
fn a_page_that_goes_away_with_the_program_undoes_the_change() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    let Trial {
        page, store, dir, ..
    } = trial;
    drop(page);
    // As the program does after the window is gone.
    assert!(store.finish(PATIENCE));
    assert_eq!(
        fs::read_to_string(dir.path().join("config.toml")).unwrap(),
        MINE
    );
}

#[test]
fn an_answer_that_comes_too_late_changes_nothing() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    let undo = trial.page.update(Message::Revert);
    trial.keep();
    assert!(trial.asks());
    trial.run(undo);
    assert!(!trial.asks());
    assert_eq!(trial.config(), MINE);
}

#[test]
fn keep_is_only_for_the_changes_that_the_user_knew() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    let known = trial.page.changes;
    // Its save still runs when the answer comes.
    let turn = Message::Set(control(LAPTOP, Key::Transform), Some("90".into()));
    let slow = trial.page.update(turn);
    trial.send(Message::Keep(known));
    assert!(trial.asks());
    assert!(trial.says("nothing is kept yet"));
    trial.run(slow);
    assert!(trial.asks());
    // The next change is one that the user can see.
    trial.set(LAPTOP, Key::Scale, 3.0);
    assert!(!trial.says("nothing is kept yet"));
    trial.wait(LIMIT);
    assert_eq!(trial.config(), MINE);
    // Nor does an old answer count for a new question.
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.send(Message::Keep(known));
    assert!(trial.asks());
}

#[test]
fn a_change_whose_save_answers_after_the_answer_is_kept_or_undone_all_the_same() {
    for (answer, scale) in [(Message::Keep(1), 2.0), (Message::Revert, 1.5)] {
        let mut trial = Trial::new(MINE);
        let value = Some(Value::Float(2.0));
        let late = trial
            .page
            .update(Message::Set(control(LAPTOP, Key::Scale), value));
        trial.send(answer);
        trial.run(late);
        assert!(!trial.asks());
        trial.wait(LIMIT);
        assert_eq!(trial.saved().get(LAPTOP).unwrap().scale, Some(scale));
        // The next question is not mixed up with it.
        trial.set(LAPTOP, Key::Scale, 4.0);
        assert!(trial.asks());
        trial.wait(LIMIT);
        assert_eq!(trial.saved().get(LAPTOP).unwrap().scale, Some(scale));
    }
}

#[test]
fn the_time_starts_with_the_change_and_again_when_it_is_saved() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    trial.wait(LIMIT - Duration::from_secs(1));
    let turn = Message::Set(control(LAPTOP, Key::Transform), Some("90".into()));
    let slow = trial.page.update(turn);
    // Past the end of the first change, while the save of the second one goes on.
    trial.wait(Duration::from_secs(8));
    let counting = |trial: &Trial| {
        let check = trial.page.check.as_ref();
        check.is_some_and(|check| matches!(check.phase, Phase::Counting { .. }))
    };
    assert!(counting(&trial));
    trial.run(slow);
    trial.wait(Duration::from_secs(8));
    assert!(counting(&trial));
    trial.wait(Duration::from_secs(8));
    assert!(!trial.asks());
}

#[test]
fn a_late_answer_does_not_count_for_the_next_question() {
    let mut trial = Trial::new(MINE);
    let to = |scale: f64| Message::Set(control(LAPTOP, Key::Scale), Some(scale.into()));
    let first = trial.page.update(to(2.0));
    trial.keep();
    let second = trial.page.update(to(4.0));
    trial.run(first);
    assert_eq!(trial.page.check.as_ref().unwrap().saving, 1);
    trial.run(second);
    trial.send(Message::Revert);
    assert_eq!(trial.config(), MINE.replace("1.5", "2.0"));
}

#[test]
fn a_value_that_somebody_else_wrote_first_is_not_undone() {
    let mut trial = Trial::new(MINE);
    let theirs = MINE.replace("1.5", "2.0");
    trial.write_config(&theirs);
    trial.set(LAPTOP, Key::Scale, 2.0);
    assert!(!trial.asks());
    trial.wait(LIMIT);
    assert_eq!(trial.config(), theirs);
}

#[test]
fn the_controls_show_the_previous_values_while_they_are_put_back() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    let undo = trial.page.update(Message::Revert);
    assert_eq!(
        *trial.reading(LAPTOP, Key::Scale),
        Reading::Fits(1.5.into())
    );
    assert!(trial.says("are being put back"));
    trial.run(undo);
}

#[test]
fn a_wrong_value_that_is_only_visited_is_left_alone() {
    let config = "[displays.eDP-1]\nscale = 11.0\n";
    let mut trial = Trial::new(config);
    trial.write(LAPTOP, Key::Scale, &["11"]);
    assert!(!trial.says("Not saved"));
    assert!(!trial.asks());
    assert_eq!(trial.config(), config);
}

/// The messages of the page's subscriptions, each from a thread, as in the program.
fn listen(page: &Displays) -> mpsc::Receiver<Message> {
    let (out, sent) = channel();
    for recipe in into_recipes(page.subscription()) {
        let out = out.clone();
        let mut messages = recipe.stream(stream::pending().boxed());
        thread::spawn(move || {
            while let Some(message) = block_on(messages.next()) {
                if out.send(message).is_err() {
                    break;
                }
            }
        });
    }
    sent
}

#[test]
fn the_countdown_ends_without_a_frame_being_drawn() {
    let mut trial = Trial::new(MINE);
    trial.set(LAPTOP, Key::Scale, 2.0);
    assert_eq!(trial.config(), MINE.replace("1.5", "2.0"));
    *trial.later.lock().unwrap() += LIMIT;
    // Nothing but the subscriptions makes it go on.
    let sent = listen(&trial.page);
    let end = Instant::now() + PATIENCE;
    while trial.asks() {
        let left = end.saturating_duration_since(Instant::now());
        let message = sent.recv_timeout(left).expect("the countdown ends");
        // niri is not there, and that must not matter.
        trial.send(message);
    }
    assert_eq!(trial.config(), MINE);
}

#[test]
fn without_a_thread_for_the_clock_the_change_is_undone_at_once() {
    // No stack is so large.
    let (_clock, mut ticks) = check::ticks_with(thread::Builder::new().stack_size(1 << 60));
    assert!(matches!(block_on(ticks.next()), Some(Message::Revert)));
}

#[test]
fn the_clock_stops_when_nobody_waits_for_it() {
    let (clock, ticks) = ticks();
    clock.close_channel();
    // It ends, after what was sent before.
    assert!(block_on(ticks.collect::<Vec<_>>()).len() <= 2);
}

#[test]
fn a_menu_has_only_what_the_monitor_and_niri_take() {
    let trial = Trial::new("");
    assert_eq!(
        trial.menu(LAPTOP, Key::Mode),
        [
            "Not set",
            "2256 \u{d7} 1504, 59.999 Hz",
            "2256 \u{d7} 1504, 48 Hz",
            "1920 \u{d7} 1200, 60.001 Hz"
        ]
    );
    assert_eq!(trial.menu(DELL, Key::Mode).len(), 2);
    assert_eq!(trial.menu(LAPTOP, Key::Off), ["Not set", "On", "Off"]);
    assert_eq!(
        trial.menu(LAPTOP, Key::Transform),
        [
            "Not set",
            "Not rotated",
            "90\u{b0}",
            "180\u{b0}",
            "270\u{b0}",
            "Mirrored",
            "Mirrored, 90\u{b0}",
            "Mirrored, 180\u{b0}",
            "Mirrored, 270\u{b0}"
        ]
    );
}

#[test]
fn every_line_of_every_menu_saves_what_the_shared_types_take() {
    let mut trial = Trial::new("");
    for key in [Key::Off, Key::Mode, Key::Transform] {
        for offer in trial.page.offers(&control(LAPTOP, key)) {
            trial.send(Message::Set(control(LAPTOP, key), offer.value.clone()));
            let saved = trial.saved();
            assert_eq!(saved.warnings, []);
            let found = saved.get(LAPTOP).cloned().unwrap_or_default();
            let found = match key {
                Key::Off => found.off.map(Value::from),
                Key::Mode => found.mode.map(|mode| mode.to_string().into()),
                _ => found.transform.map(|transform| transform.as_str().into()),
            };
            assert_eq!(found, offer.value);
        }
        trial.send(Message::Revert);
        trial.keep();
        assert_eq!(trial.saved().list, []);
    }
}

#[test]
fn the_last_monitor_that_is_on_cannot_be_turned_off() {
    let mut trial = Trial::new("");
    trial.set(DELL, Key::Off, true);
    trial.keep();
    // niri still reports both as on, because it did not follow yet.
    assert_eq!(trial.menu(LAPTOP, Key::Off), ["Not set", "On"]);
    assert_eq!(trial.menu(DELL, Key::Off), ["Not set", "On", "Off"]);
    assert!(trial.says("No other monitor is on"));
    // Also when the message was on its way.
    trial.set(LAPTOP, Key::Off, true);
    assert_eq!(trial.saved().get(LAPTOP), None);
    assert!(trial.says("Not saved: no other monitor is on."));

    // A monitor that niri reports as off does not count.
    let mut trial = Trial::new("");
    let off = Output {
        shown: None,
        mode: None,
        ..dell()
    };
    trial.send(Message::Outputs(Arc::new(Ok(vec![off, laptop()]))));
    assert_eq!(trial.menu(LAPTOP, Key::Off), ["Not set", "On"]);
    assert!(trial.says("niri reports it as off."));

    // What the file says is in the menu all the same.
    let mut trial = Trial::new("[displays.eDP-1]\noff = true\n");
    trial.send(Message::Outputs(Arc::new(Ok(vec![laptop()]))));
    assert_eq!(trial.menu(LAPTOP, Key::Off), ["Not set", "On", "Off"]);
}

#[test]
fn a_mode_in_the_file_is_shown_as_it_is() {
    let mut trial = Trial::new("[displays.eDP-1]\nmode = \"800x600@75\"\n");
    let mode = control(LAPTOP, Key::Mode);
    assert_eq!(trial.page.texts(&mode)[0], "800x600@75");
    assert!(trial.says("does not report this mode"));
    // The same mode in another spelling is the one of the menu.
    trial.write_config("[displays.eDP-1]\nmode = \"2256x1504@48\"\n");
    trial.read();
    let offers = trial.page.offers(&mode);
    assert_eq!(offers[2].value, Some("2256x1504@48".into()));
    assert!(!trial.says("does not report this mode"));
    // Without a rate niri takes the highest one that there is.
    trial.write_config("[displays.eDP-1]\nmode = \"1920x1200\"\n");
    trial.read();
    assert!(!trial.says("does not report this mode"));
    trial.write_config("[displays.eDP-1]\nmode = 5\n");
    trial.read();
    assert!(trial.says("a value that does not fit, 5"));
    assert_eq!(trial.config(), "[displays.eDP-1]\nmode = 5\n");
}

#[test]
fn a_number_is_held_to_what_the_shared_types_take() {
    let mut trial = Trial::new("");
    for (key, texts, reason) in [
        (Key::Scale, &["10.5"][..], "the highest value is 10"),
        (Key::Scale, &["-1"], "the lowest value is 0"),
        (Key::Scale, &["big"], "a number belongs here"),
        (Key::Position, &["1", "2.5"], "a whole number belongs here"),
        (
            Key::Position,
            &["2147483648", "0"],
            "the highest value is 2147483647",
        ),
    ] {
        trial.write(LAPTOP, key, texts);
        assert!(trial.says(&format!("Not saved: {reason}")), "{texts:?}");
        assert!(!trial.asks());
        trial.send(Message::Forget(control(LAPTOP, key)));
    }
    assert_eq!(trial.config(), "");
}

#[test]
fn a_position_with_one_number_takes_the_other_from_the_screen() {
    let mut trial = Trial::new("");
    trial.write(DELL, Key::Position, &["100"]);
    let position = trial.saved().get(DELL_NAME).unwrap().position.unwrap();
    assert_eq!((position.x, position.y), (100, -20));
    trial.keep();
    // Then the saved one.
    trial.send(Message::Typed(
        control(DELL, Key::Position),
        1,
        "5".to_owned(),
    ));
    trial.send(Message::Commit(control(DELL, Key::Position)));
    let position = trial.saved().get(DELL_NAME).unwrap().position.unwrap();
    assert_eq!((position.x, position.y), (100, 5));
}

#[test]
fn a_monitor_has_the_settings_that_niri_would_take_for_it() {
    // By its connector, in other letters.
    let mut trial = Trial::new("[displays.dp-3]\nscale = 1.0\n");
    assert_eq!(*trial.reading(DELL, Key::Scale), Reading::Fits(1.0.into()));
    trial.set(DELL, Key::Scale, 2.0);
    assert_eq!(trial.config(), "[displays.dp-3]\nscale = 2.0\n");

    // Both names: the one with make, model and serial is written first.
    let both =
        "[displays.DP-3]\nscale = 1.0\n\n[displays.\"dell inc. U2720Q 1234\"]\nscale = 3.0\n";
    let mut trial = Trial::new(both);
    assert_eq!(*trial.reading(DELL, Key::Scale), Reading::Fits(3.0.into()));
    trial.set(DELL, Key::Scale, 2.0);
    assert_eq!(trial.config(), both.replace("3.0", "2.0"));

    // A new one goes by what stays the same at another connector.
    let mut trial = Trial::new("");
    trial.set(DELL, Key::Scale, 2.0);
    trial.set(LAPTOP, Key::Scale, 2.0);
    let names: Vec<_> = trial
        .saved()
        .list
        .into_iter()
        .map(|each| each.name)
        .collect();
    assert_eq!(names, [DELL_NAME, LAPTOP]);
}

#[test]
fn a_monitor_that_is_not_connected_is_named_and_kept() {
    let trial = Trial::new(MINE);
    assert!(trial.says("not connected, and stay: HDMI-A-1."));
    assert!(!Trial::new("").says("not connected"));
}

const REPLACES: &str = "Once a value is set here, Midgard's settings take the place of that whole";
const NO_EFFECT: &str = "changes here have no effect";

#[test]
fn a_block_of_the_user_after_the_line_is_said_to_be_replaced_before_the_first_change() {
    for name in [LAPTOP, "edp-1", "BOE 0x0BCA Unknown"] {
        let niri = format!("{INCLUDE}output \"{name}\" {{ scale 2; variable-refresh-rate; }}\n");
        let mut trial = Trial::with("", &niri);
        assert!(trial.says(REPLACES), "{name}");
        assert!(!trial.says(NO_EFFECT));
        // The monitor keeps the block until then.
        assert_eq!(trial.config(), "");
        trial.set(LAPTOP, Key::Scale, 2.0);
        assert!(!trial.says(REPLACES));
        assert!(trial.says("take the place of the whole output block"));
    }
    // That of another monitor is not its business.
    let trial = Trial::with("", &format!("{INCLUDE}output \"DP-9\" {{ }}\n"));
    assert!(!trial.says(REPLACES) && !trial.says(NO_EFFECT));
}

#[test]
fn a_block_of_the_user_before_the_line_wins_and_the_page_says_so() {
    let block = "output \"eDP-1\" { scale 2; }\n";
    let trial = Trial::with("", &format!("{block}{INCLUDE}{block}"));
    assert!(trial.says(NO_EFFECT));
    assert!(trial.says("The niri page says where the line belongs."));
    assert!(!trial.says(REPLACES));
}

#[test]
fn without_the_line_the_page_says_that_changes_have_no_effect() {
    let none = "changes on this page have no effect";
    let trial = Trial::with("", "output \"eDP-1\" { scale 2; }\n");
    assert!(trial.says(none));
    assert!(trial.says("The niri page shows the line to add."));
    assert!(!trial.says(REPLACES));
    assert!(!Trial::new("").says(none));
    assert!(Trial::with("", "output {").says("It cannot be told whether niri includes"));
}

#[test]
fn no_control_is_there_before_the_users_niri_config_was_read() {
    let mut trial = Trial::new("");
    trial.page.config = None;
    assert!(trial.says("Looking for the monitors."));
    assert!(!trial.says("Rotation"));
}

#[test]
fn a_niri_that_cannot_be_reached_is_said_and_the_last_monitors_stay() {
    let gone = || Message::Outputs(Arc::new(Err("it does not answer".to_owned())));
    let mut trial = Trial::new("");
    trial.send(Message::Typed(
        control(LAPTOP, Key::Scale),
        0,
        "2".to_owned(),
    ));
    trial.send(gone());
    assert!(trial.says("niri cannot be asked for the monitors: it does not answer. These are"));
    assert!(trial.says("eDP-1 (BOE 0x0BCA)"));
    trial.send(Message::Commit(control(LAPTOP, Key::Scale)));
    assert_eq!(trial.saved().get(LAPTOP).unwrap().scale, Some(2.0));

    trial.keep();
    trial.send(Message::Outputs(Arc::new(Ok(Vec::new()))));
    assert!(trial.says("niri reports no monitor."));
    trial.send(gone());
    assert!(trial.says("it does not answer."));
    assert!(!trial.says("niri reports no monitor.") && !trial.says("These are"));
}

#[test]
fn a_draft_goes_with_its_monitor_or_its_mode() {
    let mut trial = Trial::new("");
    let mode = control(LAPTOP, Key::Mode);
    let scale = control(DELL, Key::Scale);
    trial.send(Message::Pick(mode.clone(), Some("1920x1200@60.001".into())));
    trial.send(Message::Typed(scale.clone(), 0, "2".to_owned()));
    // Another report that says the same takes nothing.
    trial.send(Message::Outputs(Arc::new(Ok(vec![dell(), laptop()]))));
    assert_eq!(trial.page.drafts.len(), 2);
    let mut less = laptop();
    less.modes.truncate(2);
    trial.send(Message::Outputs(Arc::new(Ok(vec![less]))));
    assert!(trial.page.drafts.is_empty());
}

#[test]
fn a_change_from_outside_shows() {
    let mut trial = Trial::new(MINE);
    trial.write_config(&MINE.replace("1.5", "1.75"));
    trial.read();
    assert_eq!(
        *trial.reading(LAPTOP, Key::Scale),
        Reading::Fits(1.75.into())
    );
}
