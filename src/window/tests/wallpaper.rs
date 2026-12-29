//! The Wallpaper page in the whole window, on folders of its own, with a stand-in for the
//! desktop's file picker.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::path::Path;

use iced_test::selector::Candidate;

use super::page_files::Trial;
use super::*;
use crate::pages::{Picked, Wallpaper};

/// What the stand-in picker answers, one for each press of the button.
pub(super) type Answers = Rc<RefCell<VecDeque<Picked>>>;

const CHOOSE: &str = "Choose image";
const REMOVE: &str = "Remove wallpaper";

/// The start of the files that the tests change: what the page must leave alone.
const KEPT: &str = "# Mine.\n[panel]\nheight = 30\n\n[wallpaper]\n# For the greeter.\n\
     use_on_login_screen = true\nlogin_screen_path = \"/srv/login.png\"\n";

fn image(path: &Path, format: ::image::ImageFormat) -> String {
    ::image::RgbImage::from_pixel(4, 2, ::image::Rgb([10, 20, 30]))
        .save_with_format(path, format)
        .unwrap();
    path.to_str().unwrap().to_owned()
}

fn png(dir: &Path, name: &str) -> String {
    image(&dir.join(name), ::image::ImageFormat::Png)
}

fn says(trial: &Trial, part: &str) -> bool {
    trial
        .ui()
        .find(|target: Candidate<'_>| match target {
            Candidate::Text { content, .. } => content.contains(part).then_some(()),
            _ => None,
        })
        .is_ok()
}

/// The page, open on `config`. `{dir}` in it stands for the test's folder.
pub(super) fn open(config: &str) -> (Trial, Answers) {
    let dir = tempfile::tempdir().unwrap();
    png(dir.path(), "first.png");
    let config = config.replace("{dir}", dir.path().to_str().unwrap());
    fs::write(dir.path().join("config.toml"), config).unwrap();
    let answers = Answers::default();
    let queue = answers.clone();
    let mut trial = Trial::with(dir, |store| {
        entry(Wallpaper::with_picker(store, move |_| {
            let answer = queue.borrow_mut().pop_front();
            Task::done(answer.expect("the test has an answer for the picker"))
        }))
    });
    trial.open(0);
    trial.until("the settings", |trial| says(trial, "login screen"));
    (trial, answers)
}

fn path_in(trial: &Trial, name: &str) -> String {
    trial.dir.path().join(name).to_str().unwrap().to_owned()
}

/// Presses the button, and the picker answers `answer`.
fn choose(trial: &mut Trial, answers: &Answers, answer: Picked) {
    answers.borrow_mut().push_back(answer);
    trial.click(CHOOSE);
}

#[test]
fn the_page_shows_the_image_in_force_and_what_is_set_elsewhere() {
    let (trial, _) = open("[wallpaper]\npath = \"{dir}/first.png\"\n");
    assert!(says(&trial, &path_in(&trial, "first.png")));
    assert!(trial.shows(CHOOSE) && trial.shows(REMOVE));
    assert!(!says(&trial, "The login screen is set separately"));
    assert!(!says(&trial, "a wallpaper of its own"));
    assert!(!says(&trial, "Can't read image"));
}

#[test]
fn a_wallpaper_of_the_lock_screen_is_named_and_nothing_speaks_for_that_screen() {
    let (mut trial, _) = open("[lockscreen]\nwallpaper = \"/srv/lock.png\"\n");
    trial.until("the lock screen", |trial| {
        says(trial, "a wallpaper of its own")
    });
    assert!(says(&trial, "/srv/lock.png"));
    assert!(!says(&trial, "does not use this image"));
    assert!(says(
        &trial,
        "No wallpaper. The desktop has a plain background."
    ));
    assert!(says(
        &trial,
        "The desktop changes at once when you choose another file."
    ));
    assert!(!says(&trial, "at the next lock"));
    let first = path_in(&trial, "first.png");
    let with_path =
        format!("[wallpaper]\npath = \"{first}\"\n[lockscreen]\nwallpaper = \"/srv/lock.png\"\n");
    trial.outside(&with_path, |trial| says(trial, &first));
    assert!(!says(&trial, "at the next lock"));
    assert!(says(&trial, "The lock screen does not use this image"));
    trial.outside("[lockscreen]\n", |trial| {
        !says(trial, "a wallpaper of its own") && says(trial, "No wallpaper")
    });
    assert!(says(
        &trial,
        "The desktop and the lock screen have a plain background."
    ));
    assert!(says(
        &trial,
        "The desktop changes at once when you choose another file, and the lock screen at the \
         next lock."
    ));
}

#[test]
fn each_message_is_closed_by_its_own_button() {
    // How many stops the button of the message is before the first button of the page.
    for (back, closed, left) in [
        (2, "The change was not saved", "was not set"),
        (1, "was not set", "The change was not saved"),
    ] {
        let (mut trial, answers) = open("");
        let first = path_in(&trial, "first.png");
        answers.borrow_mut().push_back(Ok(Some(first)));
        trial.without_access(|trial| trial.click(CHOOSE));
        let missing = path_in(&trial, "missing.png");
        choose(&mut trial, &answers, Ok(Some(missing)));
        assert!(says(&trial, closed) && says(&trial, left));
        trial.focus("wallpaper-actions".to_owned());
        for _ in 0..back {
            let tab = Key::Named(Named::Tab);
            trial.window.key_with(tab, Modifiers::SHIFT);
        }
        trial.window.key(Named::Enter);
        assert!(!says(&trial, closed), "{closed}");
        assert!(says(&trial, left), "{left}");
    }
}

#[test]
fn an_image_in_force_that_cannot_be_read_says_so() {
    let (mut trial, _) = open("[wallpaper]\npath = \"{dir}/gone.png\"\n");
    trial.until("the preview", |trial| says(trial, "Can't read image"));
}

#[test]
fn choosing_an_image_saves_only_its_path_and_a_second_one_replaces_it() {
    let (mut trial, answers) = open(KEPT);
    let first = path_in(&trial, "first.png");
    let second = image(
        &trial.dir.path().join("second.jpg"),
        ::image::ImageFormat::Jpeg,
    );
    let third = image(
        &trial.dir.path().join("third.webp"),
        ::image::ImageFormat::WebP,
    );
    for chosen in [first, second, third] {
        choose(&mut trial, &answers, Ok(Some(chosen.clone())));
        assert_eq!(
            trial.config(),
            format!("{KEPT}path = \"{chosen}\"\n"),
            "{chosen}"
        );
        assert!(says(&trial, &chosen));
    }
}

#[test]
fn a_file_that_midgard_cannot_read_is_refused_and_nothing_changes() {
    let (mut trial, answers) = open("[wallpaper]\npath = \"{dir}/first.png\"\n");
    let before = trial.config();
    let dir = trial.dir.path().to_owned();
    let text = dir.join("notes.png");
    fs::write(&text, "not an image").unwrap();
    let gif = dir.join("moving.gif");
    fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    let cut = dir.join("cut.png");
    let whole = fs::read(dir.join("first.png")).unwrap();
    fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
    for (file, reason) in [
        (text, "not a JPEG, PNG or WebP image"),
        (gif, "not a JPEG, PNG or WebP image"),
        (cut, "damaged"),
        (dir.clone(), "not a file"),
        (dir.join("missing.png"), "cannot be read"),
    ] {
        choose(
            &mut trial,
            &answers,
            Ok(Some(file.to_str().unwrap().to_owned())),
        );
        assert!(says(&trial, "was not set"), "{file:?}");
        assert!(says(&trial, reason), "{file:?}: {reason}");
        assert_eq!(trial.config(), before, "{file:?}");
    }
    // The next choice takes the message away.
    let second = png(&dir, "second.png");
    choose(&mut trial, &answers, Ok(Some(second.clone())));
    assert!(!says(&trial, "was not set"));
    assert!(trial.config().contains(&second));
}

#[test]
fn closing_the_picker_changes_nothing_and_a_picker_that_fails_says_why() {
    let (mut trial, answers) = open(KEPT);
    choose(&mut trial, &answers, Ok(None));
    assert_eq!(trial.config(), KEPT);
    choose(&mut trial, &answers, Err("No picker here".to_owned()));
    assert!(says(&trial, "No picker here"));
    // The button works again.
    let first = path_in(&trial, "first.png");
    choose(&mut trial, &answers, Ok(Some(first.clone())));
    assert!(trial.config().contains(&first));
}

#[test]
fn removing_the_wallpaper_removes_only_its_path() {
    let (mut trial, _) = open(&format!("{KEPT}path = \"{{dir}}/first.png\"\n"));
    trial.click(REMOVE);
    assert_eq!(trial.config(), KEPT);
    assert!(says(&trial, "No wallpaper"));
    assert!(!says(&trial, "first.png"));
}

#[test]
fn a_failed_save_says_so_and_the_page_shows_the_image_of_the_file() {
    let (mut trial, answers) = open("[wallpaper]\npath = \"{dir}/first.png\"\n");
    let first = path_in(&trial, "first.png");
    let second = png(trial.dir.path(), "second.png");
    answers.borrow_mut().push_back(Ok(Some(second.clone())));
    trial.without_access(|trial| trial.click(CHOOSE));
    assert!(says(&trial, "The change was not saved"));
    assert!(says(&trial, &first) && !says(&trial, &second));
    trial.without_access(|trial| trial.click(REMOVE));
    assert!(says(&trial, "The change was not saved"));
    assert!(says(&trial, &first));
}

#[test]
fn the_buttons_work_from_the_keyboard() {
    let (mut trial, answers) = open("[wallpaper]\npath = \"{dir}/first.png\"\n");
    let second = png(trial.dir.path(), "second.png");
    answers.borrow_mut().push_back(Ok(Some(second.clone())));
    trial.press("wallpaper-actions".to_owned(), Named::Enter);
    assert!(trial.config().contains(&second));
    trial.focus("wallpaper-actions".to_owned());
    trial.tab();
    trial.window.key(Named::Space);
    assert!(!trial.config().contains(&second));
}

const CHOOSE_LOGIN: &str = "Choose login image";
const REMOVE_LOGIN: &str = "Remove login image";

const NONE_OF_YOURS: &str = "The login screen shows no image of yours.";
const EVEN_OFF: &str = "uses the separate login image, even when the switch is off";

/// The start of the line about the image that the login screen gets.
fn shows_on_login(path: &str) -> String {
    format!("The login screen uses {path}")
}

fn switch(trial: &mut Trial) {
    trial.press("wallpaper-login-switch".to_owned(), Named::Space);
}

/// Presses the button for the login image, and the picker answers with `file`.
fn choose_login(trial: &mut Trial, answers: &Answers, file: &str) {
    answers.borrow_mut().push_back(Ok(Some(file.to_owned())));
    trial.click(CHOOSE_LOGIN);
}

const WITH_FIRST: &str = "# Mine.\n[wallpaper]\npath = \"{dir}/first.png\"\n";

#[test]
fn the_switch_turns_the_login_screen_on_and_off() {
    let (mut trial, _) = open(WITH_FIRST);
    let first = path_in(&trial, "first.png");
    let before = trial.config();
    assert!(says(&trial, NONE_OF_YOURS));
    switch(&mut trial);
    assert_eq!(
        trial.config(),
        format!("{before}use_on_login_screen = true\n")
    );
    assert!(says(&trial, &shows_on_login(&first)));
    switch(&mut trial);
    assert_eq!(
        trial.config(),
        format!("{before}use_on_login_screen = false\n")
    );
    assert!(says(&trial, NONE_OF_YOURS));
}

#[test]
fn the_page_says_that_a_copy_leaves_the_home_folder_and_who_can_see_it() {
    let (trial, _) = open("");
    assert!(says(
        &trial,
        "a copy of the image, outside your home folder"
    ));
    assert!(says(
        &trial,
        "Anyone at the login screen can see it without a password."
    ));
}

#[test]
fn the_switch_follows_a_change_from_outside() {
    let (mut trial, _) = open(WITH_FIRST);
    let first = path_in(&trial, "first.png");
    let on = format!("[wallpaper]\npath = \"{first}\"\nuse_on_login_screen = true\n");
    trial.outside(&on, |trial| says(trial, &shows_on_login(&first)));
    // It is shown as on, so this turns it off.
    switch(&mut trial);
    assert!(trial.config().contains("use_on_login_screen = false"));
}

#[test]
fn a_failed_save_of_the_switch_says_so_and_it_stays_as_the_file_says() {
    let (mut trial, _) = open(WITH_FIRST);
    trial.without_access(switch);
    assert!(says(&trial, "The change was not saved"));
    assert!(says(&trial, NONE_OF_YOURS));
    // It is shown as off, so this turns it on.
    switch(&mut trial);
    assert!(trial.config().contains("use_on_login_screen = true"));
}

#[test]
fn without_a_wallpaper_the_switch_is_off_limits_and_a_login_image_can_be_chosen() {
    let (mut trial, answers) = open("");
    assert!(says(&trial, "Choose a wallpaper to use the switch."));
    switch(&mut trial);
    assert_eq!(trial.config(), "");
    let login = png(trial.dir.path(), "login.png");
    choose_login(&mut trial, &answers, &login);
    assert!(
        trial
            .config()
            .contains(&format!("login_screen_path = \"{login}\""))
    );
    assert!(says(&trial, &format!("{EVEN_OFF}: {login}")));
}

#[test]
fn a_separate_login_image_is_set_and_cleared_with_the_switch_on_and_off() {
    for on in [false, true] {
        let config = format!("{WITH_FIRST}use_on_login_screen = {on}\n");
        let (mut trial, answers) = open(&config);
        let before = trial.config();
        let first = path_in(&trial, "first.png");
        let login = png(trial.dir.path(), "login.png");
        assert!(!says(&trial, EVEN_OFF), "{on}");
        choose_login(&mut trial, &answers, &login);
        assert_eq!(
            trial.config(),
            format!("{before}login_screen_path = \"{login}\"\n"),
            "{on}"
        );
        assert!(says(&trial, &format!("{EVEN_OFF}: {login}")), "{on}");
        trial.click(REMOVE_LOGIN);
        assert_eq!(trial.config(), before, "{on}");
        assert!(!says(&trial, &login) && !says(&trial, EVEN_OFF), "{on}");
        let left = match on {
            true => shows_on_login(&first),
            false => NONE_OF_YOURS.to_owned(),
        };
        assert!(says(&trial, &left), "{on}");
    }
}

#[test]
fn a_failed_save_of_the_login_image_says_so() {
    let (mut trial, answers) = open(WITH_FIRST);
    let login = png(trial.dir.path(), "login.png");
    trial.without_access(|trial| choose_login(trial, &answers, &login));
    assert!(says(&trial, "The change was not saved"));
    assert!(says(&trial, NONE_OF_YOURS) && !says(&trial, &login));
}

/// A PNG file of `width` by `height` pixels, made `bytes` long if that is given.
fn sized(dir: &Path, name: &str, width: u32, height: u32, bytes: Option<u64>) -> String {
    let file = dir.join(name);
    ::image::GrayImage::new(width, height)
        .save_with_format(&file, ::image::ImageFormat::Png)
        .unwrap();
    if let Some(bytes) = bytes {
        // What comes after the end of a PNG is not part of the image.
        let open = fs::File::options().write(true).open(&file).unwrap();
        open.set_len(bytes).unwrap();
    }
    file.to_str().unwrap().to_owned()
}

/// Said of an image that is too large, which the session app still makes smaller.
const OVER: &str = "over the limits";
const SMALLER: &str = "A smaller copy of it may still be made for the login screen.";

const MOST_BYTES: u64 = 16 * 1024 * 1024;

#[test]
fn an_image_that_the_login_screen_would_refuse_is_not_saved_and_the_page_says_why() {
    let (mut trial, answers) = open(WITH_FIRST);
    let before = trial.config();
    let dir = trial.dir.path().to_owned();
    let gif = dir.join("moving.gif");
    fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    for (file, reason) in [
        (
            sized(&dir, "heavy.png", 4, 2, Some(MOST_BYTES + 1)),
            "over 16 MiB",
        ),
        (
            sized(&dir, "wide.png", 7681, 1, None),
            "over 7680 pixels on a side",
        ),
        (
            sized(&dir, "tall.png", 1, 7681, None),
            "over 7680 pixels on a side",
        ),
        (
            gif.to_str().unwrap().to_owned(),
            "not a JPEG, PNG or WebP image",
        ),
        (path_in(&trial, "missing.png"), "cannot be read"),
        (dir.to_str().unwrap().to_owned(), "not a file"),
    ] {
        choose_login(&mut trial, &answers, &file);
        assert!(says(&trial, "was not set as the login image"), "{file}");
        assert!(says(&trial, reason), "{file}: {reason}");
        assert_eq!(trial.config(), before, "{file}");
    }
}

#[test]
fn an_image_at_the_limits_of_the_login_screen_is_saved() {
    let (mut trial, answers) = open(WITH_FIRST);
    let dir = trial.dir.path().to_owned();
    for file in [
        sized(&dir, "heavy.png", 4, 2, Some(MOST_BYTES)),
        sized(&dir, "wide.png", 7680, 1, None),
        sized(&dir, "tall.png", 1, 7680, None),
    ] {
        choose_login(&mut trial, &answers, &file);
        assert!(trial.config().contains(&file), "{file}");
        assert!(!says(&trial, "was not set"), "{file}");
        assert!(!says(&trial, OVER), "{file}");
    }
}

#[test]
fn a_wallpaper_over_the_limits_is_named_only_while_the_login_screen_gets_it() {
    for (name, width, bytes, reason) in [
        ("wide.png", 7681, None, "over 7680 pixels on a side"),
        ("heavy.png", 4, Some(MOST_BYTES + 1), "over 16 MiB"),
    ] {
        let (mut trial, answers) = open("");
        let file = sized(trial.dir.path(), name, width, 1, bytes);
        choose(&mut trial, &answers, Ok(Some(file.clone())));
        assert!(!says(&trial, OVER), "{name}");
        switch(&mut trial);
        assert!(says(&trial, OVER), "{name}");
        assert!(says(&trial, reason), "{name}");
        assert!(says(&trial, SMALLER), "{name}");
        // A login image of its own takes its place.
        let login = png(trial.dir.path(), "login.png");
        choose_login(&mut trial, &answers, &login);
        assert!(!says(&trial, OVER), "{name}");
        trial.click(REMOVE_LOGIN);
        assert!(says(&trial, OVER), "{name}");
        switch(&mut trial);
        assert!(!says(&trial, OVER), "{name}");
    }
}

#[test]
fn the_login_buttons_work_from_the_keyboard() {
    let (mut trial, answers) = open(WITH_FIRST);
    let login = png(trial.dir.path(), "login.png");
    answers.borrow_mut().push_back(Ok(Some(login.clone())));
    trial.press("wallpaper-login-actions".to_owned(), Named::Enter);
    assert!(trial.config().contains(&login));
    trial.focus("wallpaper-login-actions".to_owned());
    trial.tab();
    trial.window.key(Named::Space);
    assert!(!trial.config().contains(&login));
}

#[test]
fn a_refused_login_image_is_closed_back_to_its_buttons() {
    let (mut trial, answers) = open(WITH_FIRST);
    let missing = path_in(&trial, "missing.png");
    choose_login(&mut trial, &answers, &missing);
    trial.focus("wallpaper-actions".to_owned());
    trial
        .window
        .key_with(Key::Named(Named::Tab), Modifiers::SHIFT);
    trial.window.key(Named::Enter);
    assert!(!says(&trial, "was not set"));
    let login = png(trial.dir.path(), "login.png");
    answers.borrow_mut().push_back(Ok(Some(login.clone())));
    trial.window.key(Named::Enter);
    assert!(trial.config().contains(&login));
}

const STILL_ON: &str = "The switch is on: a wallpaper that you choose now also goes to the login \
     screen.";
const ON_BEHIND_ITS_OWN: &str = "The switch is on: if you remove the login image, a wallpaper \
     that you choose also goes to the login screen.";
const NEEDS_ONE: &str = "Choose a wallpaper to use the switch.";

/// The switch is on and there is no wallpaper: the page says what a choice would do, and the
/// switch can be turned off, but not on again.
fn turns_off_and_not_on(trial: &mut Trial) {
    assert!(says(trial, STILL_ON));
    assert!(!says(trial, NEEDS_ONE));
    switch(trial);
    let off = trial.config();
    assert!(off.contains("use_on_login_screen = false"));
    assert!(!says(trial, STILL_ON));
    assert!(says(trial, NEEDS_ONE));
    switch(trial);
    assert_eq!(trial.config(), off);
}

#[test]
fn a_switch_that_the_file_has_on_without_a_wallpaper_says_so_and_can_be_turned_off() {
    let (mut trial, _) = open("[wallpaper]\nuse_on_login_screen = true\n");
    turns_off_and_not_on(&mut trial);
}

#[test]
fn removing_the_wallpaper_with_the_switch_on_says_that_it_stays_on() {
    let (mut trial, _) = open(&format!("{WITH_FIRST}use_on_login_screen = true\n"));
    assert!(!says(&trial, STILL_ON));
    trial.click(REMOVE);
    turns_off_and_not_on(&mut trial);
}

#[test]
fn a_login_image_of_its_own_is_what_stands_between_a_new_wallpaper_and_the_login_screen() {
    let (mut trial, answers) = open("[wallpaper]\nuse_on_login_screen = true\n");
    let login = png(trial.dir.path(), "login.png");
    choose_login(&mut trial, &answers, &login);
    assert!(says(&trial, ON_BEHIND_ITS_OWN));
    assert!(!says(&trial, STILL_ON));
}

#[test]
fn an_image_that_cannot_be_copied_is_not_called_too_large() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.png");
    fs::write(&text, "not an image").unwrap();
    for (file, reason) in [
        (dir.path().join("gone.png"), "cannot be read"),
        (dir.path().to_owned(), "not a file"),
        (text, "not a JPEG, PNG or WebP image"),
    ] {
        let file = file.to_str().unwrap();
        let (mut trial, _) = open(&format!("[wallpaper]\nlogin_screen_path = \"{file}\"\n"));
        trial.until("the check", |trial| says(trial, reason));
        assert!(says(
            &trial,
            "This image cannot be copied for the login screen"
        ));
        assert!(says(&trial, "If an older copy of it is there, it stays."));
        assert!(!says(&trial, OVER) && !says(&trial, SMALLER), "{file}");
    }
}
