use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

fn keys(text: &str) -> Keys {
    text.parse().unwrap()
}

/// Knows two names for two keys, and no name with `foo` in it.
fn fake() -> Judge {
    Judge::new(|names| {
        let mut seen = Vec::new();
        Ok(names.iter().all(|name| {
            let key = match name.to_lowercase().as_str() {
                "prior" => "page_up".to_owned(),
                "next" => "page_down".to_owned(),
                name => name.to_owned(),
            };
            let new = !seen.contains(&key) && !key.contains("foo");
            seen.push(key);
            new
        }))
    })
}

fn learned(texts: &[&str]) -> KeyNames {
    let mut names = KeyNames::default();
    let texts: Vec<_> = texts.iter().map(|text| keys(text)).collect();
    names.learn(&texts, &fake()).unwrap();
    names
}

#[test]
fn a_name_is_known_unknown_or_was_not_asked_about() {
    let names = learned(&["Mod+T", "Foo", "Mod+Shift+Slash", "Super+Foobar", "3"]);
    for known in ["T", "Ctrl+t", "Slash", "3"] {
        assert_eq!(names.knows(&keys(known)), Some(true), "{known}");
    }
    assert_eq!(names.knows(&keys("Mod+Foo")), Some(false));
    assert_eq!(names.knows(&keys("foobar")), Some(false));
    assert_eq!(names.knows(&keys("Mod+Q")), None);
}

#[test]
fn two_names_of_one_key_are_the_same_keys_and_others_are_not() {
    let all = [
        "Mod+A",
        "B",
        "Next",
        "Mod+Page_Up",
        "C",
        "Page_Down",
        "Shift+Prior",
        "Foo",
        "D",
    ];
    // Whatever is asked first.
    for start in 0..all.len() {
        let mut texts = all;
        texts.rotate_left(start);
        let names = learned(&texts);
        let plain = |text: &str| names.plain(&keys(text));
        assert_eq!(plain("Mod+Prior"), plain("Mod+Page_Up"), "{texts:?}");
        assert_eq!(plain("Next"), plain("page_down"), "{texts:?}");
        assert_ne!(plain("Mod+Prior"), plain("Prior"));
        assert_ne!(plain("Prior"), plain("Next"));
        assert_ne!(plain("A"), plain("B"));
        assert_eq!(plain("Mod+Foo"), keys("Mod+Foo"));
    }
}

#[test]
fn names_learned_later_are_compared_with_the_ones_before() {
    let mut names = learned(&["Mod+Page_Up", "A"]);
    names.learn(&[keys("Prior"), keys("A")], &fake()).unwrap();
    assert_eq!(names.plain(&keys("Prior")), names.plain(&keys("Page_Up")));
    assert_ne!(names.plain(&keys("Prior")), names.plain(&keys("A")));
}

#[test]
fn many_good_names_take_one_question_and_known_ones_none() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let judge = Judge::new(move |_| {
        counted.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    });
    let all: Vec<_> = (1..=60).map(|at| keys(&format!("F{at}"))).collect();
    let mut names = KeyNames::default();
    names.learn(&all, &judge).unwrap();
    names.learn(&all, &judge).unwrap();
    assert_eq!(asked.load(Ordering::Relaxed), 1);
}

#[test]
fn no_answer_is_an_error_with_the_reason() {
    let mut names = KeyNames::default();
    let judge = Judge::program("/nonexistent/niri");
    let error = names.learn(&[keys("A")], &judge).unwrap_err();
    assert_eq!(error, "niri is not installed");
    assert_eq!(names.knows(&keys("A")), None);
}

/// A program that stands in for niri: it refuses a config with `Foo` in it.
fn stand_in() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fakes/niri")
}

#[test]
fn the_program_gets_the_names_on_its_standard_input() {
    let mut names = KeyNames::default();
    let judge = Judge::program(stand_in());
    names
        .learn(&[keys("Mod+A"), keys("Mod+Foo"), keys("3")], &judge)
        .unwrap();
    assert_eq!(names.knows(&keys("A")), Some(true));
    assert_eq!(names.knows(&keys("Foo")), Some(false));
    assert_eq!(names.knows(&keys("3")), Some(true));
}

#[test]
fn a_program_that_fails_in_another_way_is_no_answer() {
    let error = validate(&stand_in(), "crash", LIMIT).unwrap_err();
    assert!(error.contains("niri validate failed"), "{error}");
}

#[test]
fn a_program_that_hangs_is_ended_and_said_to_be_too_slow() {
    let start = Instant::now();
    let limit = Duration::from_millis(200);
    let error = validate(&stand_in(), "hang", limit).unwrap_err();
    assert_eq!(error, "niri validate did not end in time");
    // It sleeps for a minute, and `validate` waits for it to end.
    assert!(start.elapsed() < LIMIT / 2, "{:?}", start.elapsed());
}
