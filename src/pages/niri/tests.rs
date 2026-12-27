use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use iced::advanced::subscription::into_recipes;
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced_test::runtime::{Action, clipboard, task};
use iced_test::selector::Candidate;
use iced_test::simulator;
use ivaldi::niri;
use midgard::theme::Mode;
use tempfile::TempDir;

use super::*;

const OUTPUTS: &str = "include optional=true \"midgard-outputs.kdl\"";
const MAIN: &str = "include optional=true \"midgard.kdl\"";

/// The page for a niri config of its own.
struct Trial {
    dir: TempDir,
    page: Niri,
}

impl Trial {
    fn new(config: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let page = Niri::new(&Places::in_dir(dir.path()));
        let mut trial = Self { dir, page };
        if let Some(config) = config {
            trial.write(config);
        }
        trial
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config/niri/config.kdl")
    }

    fn write(&mut self, config: &str) {
        fs::create_dir_all(self.config().parent().unwrap()).unwrap();
        fs::write(self.config(), config).unwrap();
    }

    /// Gives the page what is in the files now.
    fn read(&mut self) {
        let found = niri::read(&Places::in_dir(self.dir.path()));
        let _ = self.page.update(Message::Found(Arc::new(found)));
    }

    fn showing(config: Option<&str>) -> Self {
        let mut trial = Self::new(config);
        trial.read();
        trial
    }

    /// Whether some text on the page has `part` in it.
    fn says(&self, part: &str) -> bool {
        says(&self.page, part)
    }
}

fn says(page: &Niri, part: &str) -> bool {
    let theme = Theme::classic(Mode::Dark);
    simulator::simulator(page.view(&theme))
        .find(|target: Candidate<'_>| match target {
            Candidate::Text { content, .. } => content.contains(part).then_some(()),
            _ => None,
        })
        .is_ok()
}

#[test]
fn before_the_first_look_the_page_says_that_it_is_looking() {
    let trial = Trial::new(Some(""));
    assert!(trial.says("Checking"));
    assert!(trial.says(OUTPUTS) && trial.says(MAIN));
}

#[test]
fn a_file_that_is_not_included_has_its_line_and_its_place() {
    let trial = Trial::showing(Some(""));
    let config = trial.config().display().to_string();
    assert!(trial.says("niri does not include midgard-outputs.kdl"));
    assert!(trial.says("niri does not include midgard.kdl"));
    assert!(trial.says(&format!(
        "Add this line at the top of {config}, before every `output` block:"
    )));
    assert!(trial.says(&format!(
        "Add this line at the end of {config}, after your `input`, `layout` and `binds`:"
    )));
    assert!(trial.says(OUTPUTS) && trial.says(MAIN));
}

#[test]
fn a_file_that_is_included_says_so() {
    let trial = Trial::showing(Some(&format!("{OUTPUTS}\n{MAIN}\n")));
    assert!(trial.says("niri includes midgard-outputs.kdl."));
    assert!(trial.says("niri includes midgard.kdl."));
    assert!(!trial.says("Add this line") && !trial.says("Move the line"));
    assert!(trial.says("The line, which belongs at the end of"));
}

#[test]
fn a_line_in_the_wrong_place_names_what_is_on_the_wrong_side() {
    let trial = Trial::showing(Some(&format!(
        "output \"DP-1\" {{ }}\n{MAIN}\nlayout {{ gaps 3; }}\n{OUTPUTS}\n"
    )));
    assert!(trial.says(
        "before the line, so Midgard's settings for those monitors do not apply: \
                        output \"DP-1\"."
    ));
    assert!(trial.says("come after the line and win over Midgard's: layout: gaps."));
    assert!(trial.says("Move the line to the top of"));
    assert!(trial.says("Move the line to the end of"));
}

#[test]
fn many_or_long_names_are_cut_short() {
    let long = "x".repeat(200);
    let outputs: String = (0..10)
        .map(|at| format!("output \"{at}{long}\" {{ }}\n"))
        .collect();
    let trial = Trial::showing(Some(&format!("{outputs}{OUTPUTS}\n")));
    assert!(trial.says("and 4 more."));
    assert!(trial.says("output \"5xx"));
    assert!(!trial.says("output \"6xx"));
    assert!(!trial.says(&long));
}

#[test]
fn a_setting_in_another_file_is_named_with_that_file() {
    let mut trial = Trial::new(Some(&format!("{MAIN}\ninclude \"more.kdl\"\n")));
    fs::write(
        trial.config().with_file_name("more.kdl"),
        "layout { gaps 3; }\n",
    )
    .unwrap();
    trial.read();
    assert!(trial.says("layout: gaps (in more.kdl)."));
}

#[test]
fn what_cannot_be_told_says_why() {
    let trial = Trial::showing(None);
    for file in ["midgard-outputs.kdl", "midgard.kdl"] {
        assert!(trial.says(&format!(
            "It cannot be told whether niri includes {file}. There is no niri config"
        )));
    }
    // The lines are there to copy all the same.
    assert!(trial.says(OUTPUTS) && trial.says(MAIN));
    assert!(trial.says(&trial.config().display().to_string()));
}

#[test]
fn without_a_config_of_the_users_the_page_says_where_to_put_one() {
    let mut trial = Trial::new(None);
    let system = trial.dir.path().join("etc/niri/config.kdl");
    fs::create_dir_all(system.parent().unwrap()).unwrap();
    fs::write(&system, "").unwrap();
    trial.read();
    let user = trial.config().display().to_string();
    assert!(trial.says(&format!(
        "so niri reads {}. Copy it to {user} and add the lines there.",
        system.display()
    )));
    assert!(trial.says(&format!("Add this line at the end of {user}")));
    // Not with a config of one's own.
    trial.write("");
    trial.read();
    assert!(!trial.says("Copy it to"));
}

#[test]
fn the_page_says_what_wins_wherever_the_lines_are() {
    assert!(Trial::showing(Some("")).says("a window rule, win over"));
}

#[test]
fn copy_puts_the_line_on_the_clipboard_and_writes_no_file() {
    let mut trial = Trial::showing(Some(""));
    for (file, line) in [(Midgard::Outputs, OUTPUTS), (Midgard::Main, MAIN)] {
        let task = trial.page.update(Message::Copy(file));
        let mut actions = task::into_stream(task).expect("there is something to do");
        let Some(Action::Clipboard(clipboard::Action::Write { contents, .. })) =
            block_on(actions.next())
        else {
            panic!("nothing is copied");
        };
        assert_eq!(contents, line);
    }
    assert_eq!(fs::read_to_string(trial.config()).unwrap(), "");
    let files = fs::read_dir(trial.config().parent().unwrap()).unwrap();
    assert_eq!(files.count(), 1);
}

#[test]
fn search_words_of_the_page_name_the_files() {
    let trial = Trial::new(None);
    for word in ["midgard.kdl", "midgard-outputs.kdl", "include", "overview"] {
        assert!(trial.page.keywords().contains(&word), "{word}");
    }
}

/// The messages that an open page gets.
fn follow(page: &Niri) -> Receiver<Message> {
    let (out, messages) = channel();
    for recipe in into_recipes(page.subscription()) {
        let out = out.clone();
        let mut stream = recipe.stream(stream::pending().boxed());
        thread::spawn(move || {
            while let Some(message) = block_on(stream.next()) {
                if out.send(message).is_err() {
                    break;
                }
            }
        });
    }
    messages
}

#[test]
fn an_open_page_follows_the_users_config() {
    let mut trial = Trial::new(Some(""));
    let messages = follow(&trial.page);
    let until = |page: &mut Niri, text: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        while !says(page, text) {
            let left = end.saturating_duration_since(Instant::now());
            let message = messages
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("the page does not say {text}"));
            let _ = page.update(message);
        }
    };
    until(&mut trial.page, "niri does not include midgard.kdl");
    trial.write(&format!("{MAIN}\n"));
    until(&mut trial.page, "niri includes midgard.kdl.");
    trial.write(&format!("// {MAIN}\n"));
    until(&mut trial.page, "niri does not include midgard.kdl");
}
