use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use iced::futures::StreamExt;
use iced::futures::executor::block_on;
use tempfile::TempDir;

use super::Midgard::{Main, Outputs};
use super::*;

/// Far longer than any step takes.
const LIMIT: Duration = Duration::from_secs(20);

const OUTPUTS: &str = "include optional=true \"midgard-outputs.kdl\"\n";
const MIDGARD: &str = "include optional=true \"midgard.kdl\"\n";

/// A home folder of its own with a niri config.
struct Home {
    dir: TempDir,
}

impl Home {
    fn empty() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn new(config: &str) -> Self {
        let home = Self::empty();
        home.write("config.kdl", config);
        home
    }

    /// A file in the folder of the user's niri config.
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("config/niri").join(name)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn places(&self) -> Places {
        Places::in_dir(self.dir.path())
    }

    fn read(&self) -> Snapshot {
        read(&self.places())
    }

    fn states(&self) -> [State; 2] {
        let found = self.read();
        [found.state(Outputs).clone(), found.state(Main).clone()]
    }
}

fn states(config: &str) -> [State; 2] {
    Home::new(config).states()
}

fn misplaced(settings: &[&str]) -> State {
    State::Misplaced(settings.iter().map(|&setting| setting.to_owned()).collect())
}

#[track_caller]
fn unknown(home: &Home, reason: &str) {
    for state in home.states() {
        let State::Unknown(why) = state else {
            panic!("it can be told: {state:?}");
        };
        assert!(why.contains(reason), "{why:?} does not say {reason:?}");
    }
}

use State::{Included, NotIncluded};

#[test]
fn each_file_is_included_or_not_on_its_own() {
    assert_eq!(states(""), [NotIncluded, NotIncluded]);
    assert_eq!(states(OUTPUTS), [Included, NotIncluded]);
    assert_eq!(states(MIDGARD), [NotIncluded, Included]);
    assert_eq!(states(&format!("{OUTPUTS}{MIDGARD}")), [Included, Included]);
    // Without `optional`, and with the file there.
    let home = Home::new("include \"./midgard.kdl\"\n");
    home.write("midgard.kdl", "");
    assert_eq!(home.states(), [NotIncluded, Included]);
}

#[test]
fn a_commented_out_line_does_not_count() {
    for config in [
        format!("// {OUTPUTS}// {MIDGARD}"),
        format!("/*\n{OUTPUTS}{MIDGARD}*/"),
        format!("/* /* nested */ {OUTPUTS} */ /* {MIDGARD} */"),
        format!("/-{OUTPUTS}/- {MIDGARD}"),
        "spawn-at-startup r#\"\ninclude \"midgard.kdl\"\ninclude \"midgard-outputs.kdl\"\n\"#\n"
            .to_owned(),
        // niri takes an include only at the top level.
        format!("layout {{\n{OUTPUTS}{MIDGARD}}}\n"),
    ] {
        assert_eq!(states(&config), [NotIncluded, NotIncluded], "{config}");
    }
}

#[test]
fn an_output_block_before_the_monitors_line_is_named() {
    let config = format!(
        "output \"DP-1\" {{ scale 2; }}\n/-output \"gone\" {{ }}\noutput \"eDP-1\"\n\
         {OUTPUTS}output \"after\" {{ }}\n{MIDGARD}"
    );
    let named = misplaced(&["output \"DP-1\"", "output \"eDP-1\""]);
    assert_eq!(states(&config), [named, Included]);
    // The first of two lines counts, because the first block wins.
    let config = format!("{OUTPUTS}output \"DP-1\" {{ }}\n{OUTPUTS}");
    assert_eq!(states(&config)[0], Included);
}

#[test]
fn a_setting_that_is_there_twice_is_named_once() {
    let twice = "output \"DP-1\" { }\n".repeat(2);
    assert_eq!(
        states(&format!("{twice}{OUTPUTS}"))[0],
        misplaced(&["output \"DP-1\""])
    );
}

#[test]
fn input_layout_and_binds_after_the_midgard_line_are_named() {
    let before = "input { keyboard { repeat-delay 300; }; }\nlayout { gaps 4; }\n\
                  binds { Mod+Q { close-window; }; }\n";
    assert_eq!(states(&format!("{before}{MIDGARD}"))[1], Included);
    assert_eq!(
        states(&format!("{MIDGARD}{before}"))[1],
        misplaced(&["input: keyboard", "layout: gaps", "binds: Mod+Q"])
    );
    // A section without settings takes nothing over, and nor does anything else.
    let other = "input { }\nlayout { /-gaps 4; }\nbinds\noutput \"x\" { }\nprefer-no-csd\n\
                 window-rule { open-maximized true; }\n";
    assert_eq!(states(&format!("{MIDGARD}{other}"))[1], Included);
    // The last of two lines counts, because the later setting wins.
    assert_eq!(states(&format!("{MIDGARD}{before}{MIDGARD}"))[1], Included);
}

#[test]
fn the_files_that_the_config_includes_are_read_in_their_place() {
    let home = Home::new("include \"parts/a.kdl\"\n");
    // Relative to the folder of the file that has the line.
    home.write("parts/a.kdl", "include \"b.kdl\"\n");
    home.write(
        "parts/b.kdl",
        "output \"DP-1\" { }\ninclude optional=true \"../midgard-outputs.kdl\"\n\
         include optional=true \"../midgard.kdl\"\nlayout { gaps 1; }\n",
    );
    assert_eq!(
        home.states(),
        [
            misplaced(&["output \"DP-1\" (in b.kdl)"]),
            misplaced(&["layout: gaps (in b.kdl)"])
        ]
    );
    // A file of the same name elsewhere is not Midgard's.
    home.write("parts/b.kdl", &format!("{OUTPUTS}{MIDGARD}"));
    assert_eq!(home.states(), [NotIncluded, NotIncluded]);
}

#[test]
fn an_include_path_can_be_absolute_or_under_the_home_folder() {
    let home = Home::empty();
    let midgard = home.path("midgard.kdl");
    home.write(
        "config.kdl",
        &format!("include optional=true {midgard:?}\n"),
    );
    assert_eq!(home.states()[1], Included);

    // `~/linked` is a link to the folder of the niri config.
    fs::create_dir_all(home.dir.path().join("home")).unwrap();
    symlink(home.path(""), home.dir.path().join("home/linked")).unwrap();
    home.write(
        "config.kdl",
        "include optional=true \"~/linked/midgard.kdl\"\n",
    );
    assert_eq!(home.states()[1], Included);
    // `~` is expanded only as a whole part of the path.
    home.write(
        "config.kdl",
        "include optional=true \"~linked/midgard.kdl\"\n",
    );
    assert_eq!(home.states()[1], NotIncluded);
}

#[test]
fn what_midgards_own_files_hold_is_not_the_users() {
    let home = Home::new(&format!("{OUTPUTS}{MIDGARD}"));
    home.write("midgard-outputs.kdl", "output \"DP-1\" { }\n");
    home.write("midgard.kdl", "layout { gaps 2; }\n");
    assert_eq!(home.states(), [Included, Included]);
    let nodes = home.read().items.unwrap();
    assert!(nodes.iter().all(|item| matches!(item, Item::Include(_))));
}

#[test]
fn what_a_midgard_file_includes_is_not_the_users_either() {
    let home = Home::new(MIDGARD);
    home.write("midgard.kdl", &format!("{OUTPUTS}include \"more.kdl\"\n"));
    home.write("midgard-outputs.kdl", "output \"DP-1\" { }\n");
    home.write("more.kdl", "layout { gaps 2; }\n");
    assert_eq!(home.read().items.unwrap(), [Item::Include(Main)]);
}

#[test]
fn the_reader_keeps_the_users_settings_in_their_order() {
    let home = Home::new(&format!(
        "input {{ mod-key \"Alt\"; }}\n{MIDGARD}include \"rules.kdl\"\n"
    ));
    home.write("rules.kdl", "window-rule { match app-id=\"a\"; }\n");
    let items = home.read().items.unwrap();
    let [Item::Node(input), Item::Include(Main), Item::Node(rule)] = &items[..] else {
        panic!("{items:?}");
    };
    assert_eq!(input.children[0].name, "mod-key");
    assert_eq!(input.children[0].arguments, ["Alt"]);
    assert_eq!(rule.name, "window-rule");
    assert_eq!(*rule.file, *home.path("rules.kdl"));
}

#[test]
fn a_missing_config_cannot_be_told() {
    let home = Home::empty();
    unknown(&home, "There is no niri config");
    assert_eq!(home.read().config, None);
}

#[test]
fn an_unreadable_config_cannot_be_told() {
    let home = Home::new(MIDGARD);
    fs::set_permissions(home.path("config.kdl"), Permissions::from_mode(0o0)).unwrap();
    unknown(&home, "Permission denied");
}

#[test]
fn a_config_that_niri_refuses_cannot_be_told() {
    for (config, reason) in [
        ("layout {", "not valid KDL"),
        ("include \"midgard.kdl\"\n", "optional=true"),
        ("include\n", "without a path"),
        ("include 3\n", "without a path"),
        ("include optional=\"yes\" \"a.kdl\"\n", "`optional=true`"),
        ("include other=true \"a.kdl\"\n", "`optional=true`"),
        ("include \"a.kdl\" \"b.kdl\"\n", "one path"),
        ("include \"..\"\n", "not the name of a file"),
        ("include optional=true \"config.kdl\"\n", "includes itself"),
    ] {
        unknown(&Home::new(config), reason);
    }
    let home = Home::new("include \"a.kdl\"\n");
    home.write("a.kdl", "include optional=true \"config.kdl\"\n");
    unknown(&home, "includes itself");
    home.write("a.kdl", "layout {");
    unknown(&home, "not valid KDL");
    // A file that cannot be read is an error also with `optional`.
    let home = Home::new("include optional=true \"a.kdl\"\n");
    fs::create_dir(home.path("a.kdl")).unwrap();
    unknown(&home, "not a file");
}

#[test]
fn a_section_that_is_there_twice_in_one_file_cannot_be_told() {
    for section in ["layout", "input", "binds", "environment"] {
        let twice = format!("{section} {{ }}\n").repeat(2);
        unknown(&Home::new(&format!("{MIDGARD}{twice}")), section);
    }
    // Also in an included file.
    let home = Home::new("include \"a.kdl\"\n");
    home.write("a.kdl", "layout { }\nlayout { }\n");
    unknown(&home, "a.kdl has more than one `layout`");
    // One in each file is fine, and so are more of what adds up.
    home.write(
        "a.kdl",
        "layout { }\noutput \"a\" { }\noutput \"b\" { }\nwindow-rule { }\nwindow-rule { }\n\
         layer-rule { }\nlayer-rule { }\nworkspace \"a\"\nworkspace \"b\"\n\
         spawn-at-startup \"a\"\nspawn-at-startup \"b\"\nspawn-sh-at-startup \"a\"\n\
         spawn-sh-at-startup \"b\"\n",
    );
    home.write("config.kdl", "layout { }\ninclude \"a.kdl\"\n");
    assert_eq!(home.states(), [NotIncluded, NotIncluded]);
}

#[test]
fn a_reader_that_fails_reads_again_when_a_file_changes() {
    let home = Home::new("");
    let config = home.path("config.kdl");
    let found = parse(STACK, |seen| {
        seen.push((config.clone(), stamp(&config)));
        panic!("a test reader fails");
    });
    assert!(found.items.as_ref().unwrap_err().contains("a mistake"));
    assert!(!found.stale(), "nothing changed");
    home.write("config.kdl", MIDGARD);
    assert!(found.stale());
}

#[test]
fn a_reader_that_cannot_start_is_tried_again() {
    let read = |_: &mut Vec<_>| -> Found { unreachable!("no stack is so large") };
    let found = parse(1 << 60, read);
    assert!(found.items.as_ref().unwrap_err().contains("cannot be read"));
    assert!(found.stale());
}

#[test]
fn includes_go_nine_files_deep_and_no_deeper() {
    let home = Home::new("include \"1.kdl\"\n");
    for level in 1..9 {
        home.write(
            &format!("{level}.kdl"),
            &format!("include \"{}.kdl\"\n", level + 1),
        );
    }
    home.write("9.kdl", "include optional=true \"midgard.kdl\"\n");
    // `midgard.kdl` would be the tenth.
    unknown(&home, "too deep");
    home.write("9.kdl", "");
    assert_eq!(home.states(), [NotIncluded, NotIncluded]);
}

#[test]
fn a_config_that_is_too_much_to_read_cannot_be_told() {
    let large = "//".to_owned() + &"x".repeat(MAX_FILE);
    unknown(&Home::new(&large), "too large");

    // Each file is small, and together they are not.
    let home = Home::new(&"include \"a.kdl\"\n".repeat(10));
    home.write("a.kdl", &("//".to_owned() + &"x".repeat(MAX_FILE - 2)));
    unknown(&home, "too much");

    // Each level includes the next one many times.
    let home = Home::new(&"include \"1.kdl\"\n".repeat(20));
    home.write("1.kdl", &"include \"2.kdl\"\n".repeat(20));
    home.write("2.kdl", "");
    unknown(&home, "too much");
}

#[test]
fn deep_nesting_does_not_end_the_program() {
    let deep = |levels: usize| "a {\n".repeat(levels) + &"}\n".repeat(levels);
    // The most that is read, and one more.
    let home = Home::new(&deep(MAX_NESTING));
    assert_eq!(home.states(), [NotIncluded, NotIncluded]);
    home.write("config.kdl", &deep(MAX_NESTING + 1));
    unknown(&home, "too deeply");
    home.write("config.kdl", &"/*".repeat(MAX_FILE / 2));
    unknown(&home, "too deeply");
}

#[test]
fn a_pipe_in_place_of_a_file_is_not_waited_for() {
    let home = Home::new("include \"pipe.kdl\"\n");
    let pipe = home.path("pipe.kdl");
    assert!(Command::new("mkfifo").arg(pipe).status().unwrap().success());
    let (done, wait) = mpsc::channel();
    let places = home.places();
    thread::spawn(move || drop(done.send(read(&places))));
    let found = wait.recv_timeout(LIMIT).expect("the read ends");
    assert!(found.items.unwrap_err().contains("not a file"));
}

#[test]
fn the_config_is_found_as_niri_finds_it() {
    let home = Home::new(MIDGARD);
    let dir = home.dir.path();
    let system = dir.join("etc/niri/config.kdl");
    fs::create_dir_all(system.parent().unwrap()).unwrap();
    fs::write(&system, OUTPUTS).unwrap();

    // The user's own config comes before the system's.
    let found = home.read();
    assert_eq!(found.config, Some(home.path("config.kdl")));
    assert!(!found.system);

    // Without it, niri reads the system's. Midgard's files stay in the user's folder.
    fs::remove_file(home.path("config.kdl")).unwrap();
    let found = home.read();
    assert_eq!(found.config.as_deref(), Some(&*system));
    assert!(found.system);
    assert_eq!(*found.state(Outputs), NotIncluded);
    let line = format!("include {:?}\n", home.path("midgard.kdl"));
    home.write("midgard.kdl", "");
    fs::write(&system, line).unwrap();
    assert_eq!(*home.read().state(Main), Included);

    // `NIRI_CONFIG` comes before both, and Midgard's files are beside it.
    let own = dir.join("own.kdl");
    fs::write(&own, MIDGARD).unwrap();
    let places = Places {
        niri_config: Some(own.clone()),
        ..home.places()
    };
    let found = read(&places);
    assert_eq!(found.config, Some(own.clone()));
    assert_eq!(*found.state(Main), Included);
    // And it is the only one that is tried.
    fs::remove_file(&own).unwrap();
    let found = read(&places);
    assert!(found.items.unwrap_err().contains("does not exist"));

    let places = Places {
        niri_config: Some("own.kdl".into()),
        ..home.places()
    };
    assert!(read(&places).items.unwrap_err().contains("relative"));
}

#[test]
fn the_places_come_from_the_environment_as_niri_reads_it() {
    let places = |vars: &[(&str, &str)]| {
        let vars = vars.to_vec();
        let var = move |name: &str| {
            let found = vars.iter().find(|(var, _)| *var == name);
            found.map(|(_, value)| OsString::from(value))
        };
        Places::from_vars(var, Some("/home/a".into()))
    };
    let user = |found: Places| found.user_config().unwrap();
    assert_eq!(
        user(places(&[])),
        Path::new("/home/a/.config/niri/config.kdl")
    );
    let set = places(&[("XDG_CONFIG_HOME", "/x")]);
    assert_eq!(user(set), Path::new("/x/niri/config.kdl"));
    let relative = places(&[("XDG_CONFIG_HOME", "x")]);
    assert_eq!(user(relative), Path::new("/home/a/.config/niri/config.kdl"));
    assert_eq!(places(&[("NIRI_CONFIG", "")]).niri_config, None);
    let own = places(&[("NIRI_CONFIG", "/c.kdl")]);
    assert_eq!(own.niri_config, Some("/c.kdl".into()));
    assert_eq!(own.system, Path::new("/etc/niri/config.kdl"));
    assert_eq!(own.socket, None);
    let socket = places(&[("NIRI_SOCKET", "/run/niri.sock")]).socket;
    assert_eq!(socket, Some("/run/niri.sock".into()));
}

#[test]
fn a_change_of_any_file_is_followed_until_nobody_listens() {
    let home = Home::empty();
    let mut found = follow(&home.places());
    let (out, states) = mpsc::channel();
    let listener = thread::spawn(move || {
        while let Some(found) = block_on(found.next()) {
            if out.send(found.state(Main).clone()).is_err() {
                break;
            }
        }
    });
    let until = |wanted: &dyn Fn(&State) -> bool| {
        let end = Instant::now() + LIMIT;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if wanted(&states.recv_timeout(left).expect("a change is reported")) {
                break;
            }
        }
    };
    until(&|state| matches!(state, State::Unknown(_)));
    // The config appears, then an included file that was missing.
    home.write("config.kdl", "include optional=true \"a.kdl\"\n");
    until(&|state| *state == NotIncluded);
    home.write("a.kdl", MIDGARD);
    until(&|state| *state == Included);
    home.write("a.kdl", "");
    until(&|state| *state == NotIncluded);
    drop(states);
    // The listener ends at the next report, and with it the stream.
    home.write("a.kdl", MIDGARD);
    listener.join().unwrap();
}

#[test]
fn the_watching_ends_when_nothing_receives_it() {
    let home = Home::new("");
    let places = home.places();
    let (out, found) = iced::futures::channel::mpsc::unbounded();
    let (ended, wait) = mpsc::channel();
    thread::spawn(move || {
        watch(&places, &out);
        let _ = ended.send(());
    });
    // Nothing changes, so only the loss of the receiver can end it.
    drop(found);
    wait.recv_timeout(LIMIT).expect("the watching ends");
}
