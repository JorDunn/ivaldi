use std::io::BufRead;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::{Mutex, mpsc as std_mpsc};

use iced::futures::StreamExt;
use iced::futures::executor::block_on;
use socket2::{Domain, SockAddr, Socket, Type};
use tempfile::TempDir;

use super::*;

/// Far longer than any step takes.
const PATIENCE: Duration = Duration::from_secs(20);

/// What niri 26.04 says about two monitors. The second one is off.
const TWO: &str = r#"{"Ok":{"Outputs":{
"eDP-1":{"name":"eDP-1","make":"BOE","model":"0x0BCA","serial":null,"physical_size":[300,190],
 "modes":[{"width":1920,"height":1200,"refresh_rate":60001,"is_preferred":true},
          {"width":2256,"height":1504,"refresh_rate":48000,"is_preferred":false},
          {"width":2256,"height":1504,"refresh_rate":59999,"is_preferred":false},
          {"width":2256,"height":1504,"refresh_rate":59999,"is_preferred":false}],
 "current_mode":1,"is_custom_mode":false,"vrr_supported":false,"vrr_enabled":false,
 "logical":{"x":0,"y":-20,"width":1504,"height":1003,"scale":1.5,"transform":"Normal"}},
"DP-3":{"name":"DP-3","make":"Dell Inc.","model":"U2720Q","serial":"1234","physical_size":null,
 "modes":[{"width":3840,"height":2160,"refresh_rate":59997,"is_preferred":true}],
 "current_mode":null,"is_custom_mode":false,"vrr_supported":false,"vrr_enabled":false,
 "logical":null}}}}"#;

/// A socket that answers each question with the text that is set.
struct Fake {
    dir: TempDir,
    answer: Arc<Mutex<String>>,
    asked: std_mpsc::Receiver<String>,
}

impl Fake {
    fn new(answer: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(dir.path().join("niri.sock")).unwrap();
        let answer = Arc::new(Mutex::new(answer.replace('\n', "")));
        let (out, asked) = std_mpsc::channel();
        let says = answer.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut question = String::new();
                let _ = io::BufReader::new(&stream).read_line(&mut question);
                // First, so that who has the answer finds the question.
                if out.send(question).is_err() {
                    break;
                }
                let _ = writeln!(stream, "{}", says.lock().unwrap());
            }
        });
        Self { dir, answer, asked }
    }

    fn places(&self) -> Places {
        Places::in_dir(self.dir.path())
    }
}

fn output(connector: &str, make: &str, model: &str, serial: Option<&str>) -> Output {
    Output {
        connector: connector.to_owned(),
        make: make.to_owned(),
        model: model.to_owned(),
        serial: serial.map(str::to_owned),
        modes: Vec::new(),
        mode: None,
        shown: None,
    }
}

#[test]
fn the_monitors_have_their_modes_and_what_is_shown() {
    let fake = Fake::new(TWO);
    let found = read(&fake.places()).unwrap();
    let [dell, laptop] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(dell.connector, "DP-3");
    assert_eq!((&dell.mode, &dell.shown), (&None, &None));
    assert_eq!(laptop.connector, "eDP-1");
    let modes: Vec<_> = laptop.modes.iter().map(ToString::to_string).collect();
    assert_eq!(
        modes,
        ["2256x1504@59.999", "2256x1504@48.000", "1920x1200@60.001"]
    );
    assert_eq!(laptop.mode.unwrap().to_string(), "2256x1504@48.000");
    let shown = Shown {
        x: 0,
        y: -20,
        scale: 1.5,
    };
    assert_eq!(laptop.shown, Some(shown));
    // It asks for the outputs and for nothing else.
    assert_eq!(fake.asked.recv_timeout(PATIENCE).unwrap(), "\"Outputs\"\n");
}

#[test]
fn a_monitor_is_named_as_in_niri() {
    let dell = output("DP-3", "Dell Inc.", "U2720Q", Some("1234"));
    for name in [
        "DP-3",
        "dp-3",
        "Dell Inc. U2720Q 1234",
        "DELL inc. u2720q 1234",
    ] {
        assert!(dell.is_named(name), "{name}");
    }
    for name in ["", "DP-30", "Dell Inc. U2720Q", "Dell Inc. U2720Q Unknown"] {
        assert!(!dell.is_named(name), "{name}");
    }
    let laptop = output("eDP-1", "BOE", "0x0BCA", None);
    assert!(laptop.is_named("BOE 0x0BCA Unknown"));
    // niri does not take the name of a monitor that tells nothing.
    let nameless = output("HDMI-A-1", "Unknown", "Unknown", None);
    assert!(!nameless.is_named("Unknown Unknown Unknown"));
}

#[test]
fn new_settings_get_the_name_that_is_sure_to_mean_the_monitor() {
    let dell = output("DP-3", "Dell Inc.", "U2720Q", Some("1234"));
    let laptop = output("eDP-1", "BOE", "0x0BCA", None);
    let all = [dell.clone(), laptop.clone()];
    assert_eq!(dell.best_name(&all), "Dell Inc. U2720Q 1234");
    assert_eq!(laptop.best_name(&all), "eDP-1");
    // Two monitors that say the same.
    let twin = output("DP-4", "Dell Inc.", "U2720Q", Some("1234"));
    assert_eq!(twin.best_name(&[dell, twin.clone()]), "DP-4");
}

#[test]
fn without_a_niri_that_answers_there_is_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let places = Places::in_dir(dir.path());
    assert!(read(&places).unwrap_err().contains("No such file"));
    let none = Places {
        socket: None,
        ..places
    };
    assert!(read(&none).unwrap_err().contains("NIRI_SOCKET"));

    for (answer, reason) in [
        (r#"{"Err":"it is busy"}"#, "it is busy"),
        (r#"{"Ok":"Handled"}"#, "something else"),
        ("{", "cannot be understood"),
    ] {
        let fake = Fake::new(answer);
        let error = read(&fake.places()).unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
    let fake = Fake::new(&"x".repeat(MOST + 1));
    assert!(read(&fake.places()).unwrap_err().contains("too long"));
}

/// A socket whose connections `serve` handles.
fn serving(serve: impl Fn(UnixStream) + Send + 'static) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("niri.sock");
    let listener = UnixListener::bind(&path).unwrap();
    thread::spawn(move || {
        listener
            .incoming()
            .for_each(|stream| serve(stream.unwrap()))
    });
    (dir, path)
}

#[test]
fn a_niri_that_hangs_or_is_slow_is_not_waited_for() {
    // It accepts no connection.
    let dir = tempfile::tempdir().unwrap();
    let hangs = dir.path().join("niri.sock");
    let _listener = UnixListener::bind(&hangs).unwrap();
    // It answers a byte at a time, and never a whole line.
    let (_dir, slow) = serving(|mut stream| {
        while stream.write_all(b" ").is_ok() {
            thread::sleep(Duration::from_millis(5));
        }
    });
    for socket in [hangs, slow] {
        let (done, wait) = std_mpsc::channel();
        thread::spawn(move || done.send(ask(&socket, Duration::from_millis(100))));
        let answer = wait.recv_timeout(PATIENCE).expect("the wait has a limit");
        assert_eq!(answer.unwrap_err(), "it does not answer");
    }
    // It ends in the middle.
    let (_dir, ends) = serving(|mut stream| {
        let _ = stream.read(&mut [0; 64]);
        let _ = stream.write_all(b"{");
    });
    let error = ask(&ends, PATIENCE).unwrap_err();
    assert!(error.contains("closed"), "{error}");
}

#[test]
fn a_niri_that_accepts_nothing_is_not_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("niri.sock");
    let address = SockAddr::unix(&path).unwrap();
    let full = Socket::new(Domain::UNIX, Type::STREAM, None).unwrap();
    full.bind(&address).unwrap();
    full.listen(0).unwrap();
    // Until the system takes no more, without waiting for it.
    let mut waiting = Vec::new();
    loop {
        let next = Socket::new(Domain::UNIX, Type::STREAM, None).unwrap();
        next.set_nonblocking(true).unwrap();
        if next.connect(&address).is_err() {
            break;
        }
        waiting.push(next);
    }
    let (done, wait) = std_mpsc::channel();
    thread::spawn(move || done.send(ask(&path, Duration::from_millis(100))));
    let answer = wait.recv_timeout(PATIENCE).expect("the wait has a limit");
    assert_eq!(answer.unwrap_err(), "it does not answer");
}

#[test]
fn a_monitor_that_comes_or_goes_is_followed_until_nobody_listens() {
    let fake = Fake::new(TWO);
    let mut answers = follow(&fake.places());
    let (out, found) = std_mpsc::channel();
    thread::spawn(move || {
        while let Some(answer) = block_on(answers.next()) {
            if out.send(answer).is_err() {
                break;
            }
        }
    });
    let next = || found.recv_timeout(PATIENCE).expect("a change is reported");
    assert_eq!(next().as_ref().as_ref().unwrap().len(), 2);
    *fake.answer.lock().unwrap() = r#"{"Ok":{"Outputs":{}}}"#.to_owned();
    assert_eq!(*next(), Ok(Vec::new()));
    // niri goes, and comes back.
    *fake.answer.lock().unwrap() = "{".to_owned();
    assert!(next().is_err());
    *fake.answer.lock().unwrap() = TWO.replace('\n', "");
    assert_eq!(next().as_ref().as_ref().unwrap().len(), 2);
}

#[test]
fn the_asking_ends_when_nothing_receives_it() {
    let fake = Fake::new(TWO);
    let (out, answers) = mpsc::unbounded();
    let (ended, wait) = std_mpsc::channel();
    let places = fake.places();
    thread::spawn(move || {
        watch(&places, &out);
        let _ = ended.send(());
    });
    drop(answers);
    wait.recv_timeout(PATIENCE).expect("the asking ends");
}

/// Runs itself in a second process that has a `NIRI_SOCKET` of its own.
#[test]
fn the_socket_is_the_one_that_is_given_and_not_that_of_the_environment() {
    const NAME: &str = "niri::outputs::tests::the_socket_is_the_one_that_is_given_and_not_\
                        that_of_the_environment";
    const CHILD: &str = "IVALDI_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let given = Fake::new(TWO);
        assert_eq!(read(&given.places()).unwrap().len(), 2);
        // What the process has is taken only where that is asked for.
        assert_eq!(read(&Places::from_process()), Ok(Vec::new()));
        return;
    }
    let other = Fake::new(r#"{"Ok":{"Outputs":{}}}"#);
    let output = assert_cmd::Command::new(std::env::current_exe().unwrap())
        .args([NAME, "--exact", "--nocapture"])
        .env(CHILD, "1")
        .env("NIRI_SOCKET", other.dir.path().join("niri.sock"))
        .timeout(PATIENCE)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("1 passed"), "{text}");
    assert_eq!(other.asked.try_iter().count(), 1);
}
