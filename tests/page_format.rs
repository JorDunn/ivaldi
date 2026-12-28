//! The rules in `docs/PAGE-FORMAT.md` that decide whether a page file is valid, and the
//! form model that a valid file gives.
//!
//! In the sources below, the comment `# <-` marks the line that the problem must name.
//! A source without the mark expects a problem without a line.

use ivaldi::page::{Choice, Control, Kind, Page, Problem, Reading, Section, parse};
use toml::Value;

const MARK: &str = "# <-";

const HEAD: &str = r#"schema = 1
title = "Example"
table = "example"
"#;

const SECTION: &str = r#"
[[section]]
[[section.control]]
type = "toggle"
key = "sounds"
label = "Play sounds"
default = true
"#;

const CHOICES: &str = r#"choices = [{ value = "a", label = "A" }, { value = "b", label = "B" }]
"#;

/// A page with one control, whose keys are `body`.
fn page(body: &str) -> String {
    format!("{HEAD}[[section]]\n[[section.control]]\n{body}\n")
}

/// As [`page`], but the mark is on the control's header, for a key that is missing.
fn page_missing(body: &str) -> String {
    format!("{HEAD}[[section]]\n[[section.control]] {MARK}\n{body}\n")
}

/// The keys of a control with the given type, and `more` after the common ones.
fn control(kind: &str, more: &str) -> String {
    format!("type = \"{kind}\"\nkey = \"size\"\nlabel = \"Size\"\n{more}")
}

fn problems(source: &str) -> Vec<Problem> {
    match parse(source.as_bytes()) {
        Ok(page) => panic!("accepted:\n{source}\n{page:?}"),
        Err(problems) => problems,
    }
}

/// Checks that `source` has one problem, on the marked line, that names `key`.
#[track_caller]
fn assert_fault(source: &str, key: &str) {
    let marked = source.lines().position(|line| line.contains(MARK));
    let problems = problems(source);
    let [problem] = &problems[..] else {
        panic!("expected one problem in:\n{source}\n{problems:#?}");
    };
    assert_eq!(
        problem.line,
        marked.map(|index| index + 1),
        "{problem:?} in:\n{source}"
    );
    assert!(
        problem.message.contains(&format!("`{key}`")),
        "{problem:?} does not name `{key}` in:\n{source}"
    );
    assert_eq!(problem.message.lines().count(), 1, "{problem:?}");
}

#[track_caller]
fn assert_valid(source: &str) -> Page {
    parse(source.as_bytes()).unwrap_or_else(|problems| panic!("{problems:#?} in:\n{source}"))
}

/// The only control of a valid page made with [`page`].
#[track_caller]
fn valid_kind(kind: &str, more: &str) -> Kind {
    let mut page = assert_valid(&page(&control(kind, more)));
    page.sections.remove(0).controls.remove(0).kind
}

fn choice(value: &str, label: &str) -> Choice {
    Choice {
        value: value.into(),
        label: label.into(),
    }
}

// The file

#[test]
fn a_file_must_be_utf8() {
    let mut source = format!("{HEAD}{SECTION}").into_bytes();
    source.extend_from_slice(b"# \xff\n");
    assert_eq!(parse(&source).unwrap_err().len(), 1);
}

#[test]
fn a_toml_error_is_the_only_problem_and_has_a_line() {
    for source in [
        // The unknown key on line 1 is not reported as well.
        "colour = 1\nschema = = 1\n",
        "schema = 1\nschema = 1\n",
    ] {
        let problems = problems(source);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].line, Some(2), "{problems:?}");
        assert_eq!(problems[0].message.lines().count(), 1, "{problems:?}");
    }
}

#[test]
fn every_problem_is_reported() {
    let source = format!(
        "colour = 1\n{HEAD}[[section]]\n[[section.control]]\n{}\n[[section.control]]\n{}\n",
        control("integer", "step = 0"),
        control("text", "default = 5").replace("size", "other"),
    );
    let mut lines: Vec<_> = problems(&source).iter().map(|p| p.line).collect();
    lines.sort_unstable();
    assert_eq!(lines, [Some(1), Some(10), Some(15)]);
}

// `schema`

#[test]
fn schema_is_required() {
    let source = format!("{HEAD}{SECTION}").replace("schema = 1\n", "");
    assert_fault(&source, "schema");
}

#[test]
fn schema_must_be_an_integer_of_1_or_more() {
    for value in ["0", "-1", "1.0", "\"1\"", "true"] {
        let source =
            format!("{HEAD}{SECTION}").replace("schema = 1", &format!("schema = {value} {MARK}"));
        assert_fault(&source, "schema");
    }
}

#[test]
fn a_newer_schema_is_the_only_problem_and_names_both_versions() {
    let source = "colour = 1\nschema = 27\n";
    let problems = problems(source);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].line, Some(2));
    let message = &problems[0].message;
    let numbers: Vec<_> = message
        .split(|c: char| !c.is_ascii_digit())
        .filter(|number| !number.is_empty())
        .collect();
    assert!(message.contains("`schema`"), "{message}");
    assert!(
        numbers.contains(&"27") && numbers.contains(&"2"),
        "{message}"
    );
}

// Keys that every table has

#[test]
fn required_keys_of_the_page() {
    for (line, key) in [
        ("title = \"Example\"\n", "title"),
        ("table = \"example\"\n", "table"),
    ] {
        assert_fault(&format!("{HEAD}{SECTION}").replace(line, ""), key);
    }
    assert_fault(HEAD, "section");
    assert_fault(&format!("{HEAD}section = [] {MARK}\n"), "section");
}

#[test]
fn a_section_needs_a_control() {
    assert_fault(&format!("{HEAD}[[section]] {MARK}\n"), "control");
    assert_fault(
        &format!("{HEAD}[[section]]\ncontrol = [] {MARK}\n"),
        "control",
    );
}

#[test]
fn required_keys_of_a_control() {
    for key in ["type", "key", "label"] {
        let body: String = control("toggle", "default = true")
            .lines()
            .filter(|line| !line.starts_with(&format!("{key} =")))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_fault(&page_missing(&body), key);
    }
}

#[test]
fn an_unknown_key_is_a_problem_in_any_table() {
    assert_fault(&format!("colour = 1 {MARK}\n{HEAD}{SECTION}"), "colour");
    assert_fault(
        &format!("{HEAD}{SECTION}").replace("[[section]]\n", "[[section]]\ncolour = 1 # <-\n"),
        "colour",
    );
    assert_fault(
        &page(&control("toggle", "default = true\ncolour = 1 # <-")),
        "colour",
    );
    assert_fault(
        &page(&control(
            "choice",
            "choices = [\n{ value = \"a\", label = \"A\", colour = 1 }, # <-\n]",
        )),
        "colour",
    );
}

#[test]
fn a_key_must_have_the_right_type() {
    for (old, new, key) in [
        ("title = \"Example\"", "title = 1", "title"),
        ("table = \"example\"", "table = 1", "table"),
        ("[[section]]", "help = 1\n[[section]]", "help"),
        (
            "[[section]]",
            "keywords = \"word\"\n[[section]]",
            "keywords",
        ),
        ("[[section]]", "keywords = [1]\n[[section]]", "keywords"),
        ("[[section]]", "[[section]]\ntitle = 1", "title"),
        ("[[section]]", "[[section]]\nhelp = 1", "help"),
        ("type = \"toggle\"", "type = 1", "type"),
        ("key = \"sounds\"", "key = 1", "key"),
        ("label = \"Play sounds\"", "label = 1", "label"),
        ("default = true", "default = true\nhelp = 1", "help"),
    ] {
        // Marks the line of `new` that has the wrong value, not a header.
        let marked: Vec<_> = new
            .lines()
            .map(|line| {
                if line.starts_with(&format!("{key} =")) && line != "default = true" {
                    format!("{line} {MARK}")
                } else {
                    line.to_owned()
                }
            })
            .collect();
        let source = format!("{HEAD}{SECTION}").replacen(old, &marked.join("\n"), 1);
        assert_fault(&source, key);
    }
    assert_fault(&format!("{HEAD}section = 1 {MARK}\n"), "section");
    assert_fault(
        &format!("{HEAD}[[section]]\ncontrol = 1 {MARK}\n"),
        "control",
    );
    assert_fault(
        &page(&control("text", "unset-label = 1 # <-")),
        "unset-label",
    );
}

#[test]
fn text_must_not_be_blank_or_have_control_characters() {
    let whole = format!("{HEAD}{SECTION}");
    for bad in [
        r#""""#,
        r#""  ""#,
        r#""a\nb""#,
        r#""a\tb""#,
        r#""a\u0007b""#,
    ] {
        for (source, key) in [
            (
                whole.replace("\"Example\"", &format!("{bad} {MARK}")),
                "title",
            ),
            (
                whole.replace(
                    "\n[[section]]",
                    &format!("help = {bad} {MARK}\n[[section]]"),
                ),
                "help",
            ),
            (
                whole.replace(
                    "\n[[section]]",
                    &format!("keywords = [\"good\", {bad}] {MARK}\n[[section]]"),
                ),
                "keywords",
            ),
            (
                whole.replace("[[section]]", &format!("[[section]]\ntitle = {bad} {MARK}")),
                "title",
            ),
            (
                whole.replace("[[section]]", &format!("[[section]]\nhelp = {bad} {MARK}")),
                "help",
            ),
            (
                whole.replace("\"Play sounds\"", &format!("{bad} {MARK}")),
                "label",
            ),
            (format!("{whole}help = {bad} {MARK}\n"), "help"),
            (
                page(&control("text", &format!("unset-label = {bad} {MARK}"))),
                "unset-label",
            ),
            (
                page(&control("integer", &format!("unit = {bad} {MARK}"))),
                "unit",
            ),
            (
                page(&control(
                    "choice",
                    &format!("choices = [{{ value = \"a\", label = {bad} }}] {MARK}"),
                )),
                "label",
            ),
        ] {
            assert_fault(&source, key);
        }
    }
}

// Table and key

#[test]
fn table_must_be_one_name() {
    for bad in ["", "a.b", "a b", "größe", "a/b"] {
        let source = format!("{HEAD}{SECTION}")
            .replace("table = \"example\"", &format!("table = \"{bad}\" {MARK}"));
        assert_fault(&source, "table");
    }
}

#[test]
fn key_must_be_names_joined_by_dots() {
    for bad in ["", ".", ".a", "a.", "a..b", "a b", "größe", "a/b"] {
        let source = format!("{HEAD}{SECTION}")
            .replace("key = \"sounds\"", &format!("key = \"{bad}\" {MARK}"));
        assert_fault(&source, "key");
    }
}

/// A page with two text controls, in one section or in two, for `first` and `second`.
fn page_with_keys(first: &str, second: &str, between: &str) -> String {
    format!(
        "{HEAD}[[section]]\n\
         [[section.control]]\ntype = \"text\"\nkey = \"{first}\"\nlabel = \"First\"\n\
         {between}\
         [[section.control]]\ntype = \"text\"\nkey = \"{second}\" {MARK}\nlabel = \"Second\"\n"
    )
}

#[test]
fn a_key_may_appear_only_once() {
    for between in ["", "[[section]]\n"] {
        assert_fault(&page_with_keys("size", "size", between), "key");
        assert_fault(&page_with_keys("bar.size", "bar.size", between), "key");
    }
}

#[test]
fn a_key_cannot_be_the_table_of_another() {
    assert_fault(&page_with_keys("bar", "bar.size", ""), "key");
    assert_fault(&page_with_keys("bar.size", "bar", ""), "key");
    assert_fault(&page_with_keys("a", "a.b.c", "[[section]]\n"), "key");
}

#[test]
fn keys_that_only_look_alike_are_valid() {
    assert_valid(&page_with_keys("bar.size", "bar.edge", ""));
    assert_valid(&page_with_keys("bar", "bar-size", ""));
    assert_valid(&page_with_keys("Bar_2", "bar_2", ""));
}

// `type`, `default` and `unset-label`

#[test]
fn type_must_be_a_control_type() {
    // The other keys of the control cannot be judged without a type.
    let source = page(&control("slider", "min = 1")).replace("\"slider\"", "\"slider\" # <-");
    assert_fault(&source, "type");
}

#[test]
fn toggle_and_list_need_a_default() {
    assert_fault(&page_missing(&control("toggle", "")), "default");
    assert_fault(&page_missing(&control("list", CHOICES)), "default");
}

#[test]
fn unset_label_and_default_exclude_each_other() {
    for (kind, more) in [
        ("toggle", "default = true"),
        ("integer", "default = 1"),
        ("text", "default = \"a\""),
    ] {
        let body = control(kind, &format!("{more}\nunset-label = \"Never\" {MARK}"));
        assert_fault(&page(&body), "unset-label");
    }
}

#[test]
fn default_must_have_the_type_that_the_control_saves() {
    for (kind, bad) in [
        ("toggle", "\"true\""),
        ("choice", "1"),
        ("integer", "1.0"),
        ("integer", "\"1\""),
        ("decimal", "\"1\""),
        ("text", "1"),
        ("file", "1"),
        ("folder", "1"),
        ("list", "\"a\""),
        ("list", "[1]"),
    ] {
        let choices = match kind {
            "choice" | "list" => CHOICES,
            _ => "",
        };
        let body = control(kind, &format!("{choices}default = {bad} {MARK}"));
        assert_fault(&page(&body), "default");
    }
}

#[test]
fn a_key_of_another_type_is_a_problem() {
    for (kind, valid, key, value) in [
        ("toggle", "default = true\n", "min", "1"),
        ("toggle", "default = true\n", "choices", "[]"),
        ("choice", CHOICES, "unit", "\"px\""),
        ("integer", "", "custom", "true"),
        ("decimal", "", "extensions", "[\"png\"]"),
        ("text", "", "max", "1"),
        ("file", "", "step", "1"),
        ("folder", "", "extensions", "[\"png\"]"),
        ("list", "default = []\n", "custom", "true"),
    ] {
        let choices = if kind == "list" { CHOICES } else { "" };
        let body = control(kind, &format!("{valid}{choices}{key} = {value} {MARK}"));
        assert_fault(&page(&body), key);
    }
}

// `choice` and `list`

#[test]
fn choices_is_required_and_not_empty() {
    assert_fault(&page_missing(&control("choice", "")), "choices");
    assert_fault(&page_missing(&control("list", "default = []")), "choices");
    assert_fault(&page(&control("choice", "choices = [] # <-")), "choices");
    assert_fault(
        &page(&control("list", "default = []\nchoices = [] # <-")),
        "choices",
    );
}

#[test]
fn choices_must_be_tables_with_a_value_and_a_label() {
    for (choices, key) in [
        ("\"a\"", "choices"),
        ("[\"a\"]", "choices"),
        ("[{ label = \"A\" }]", "value"),
        ("[{ value = \"a\" }]", "label"),
        ("[{ value = 1, label = \"A\" }]", "value"),
        ("[{ value = \"a\", label = 1 }]", "label"),
    ] {
        let body = control("choice", &format!("choices = {choices} {MARK}"));
        assert_fault(&page(&body), key);
    }
}

#[test]
fn a_choice_value_is_one_line_and_not_empty() {
    for bad in [r#""""#, r#""a\nb""#, r#""a\u0007b""#] {
        for (kind, more) in [("choice", ""), ("list", "default = []\n")] {
            let body = control(
                kind,
                &format!("{more}choices = [{{ value = {bad}, label = \"A\" }}] {MARK}"),
            );
            assert_fault(&page(&body), "value");
        }
    }
}

#[test]
fn a_choice_value_may_appear_only_once() {
    let choices = "choices = [\n\
                   { value = \"a\", label = \"A\" },\n\
                   { value = \"a\", label = \"B\" }, # <-\n\
                   ]";
    assert_fault(&page(&control("choice", choices)), "value");
    assert_fault(
        &page(&control("list", &format!("default = []\n{choices}"))),
        "value",
    );
}

#[test]
fn the_default_of_a_choice_must_be_one_of_the_values() {
    for custom in ["", "custom = false\n"] {
        let body = control(
            "choice",
            &format!("{CHOICES}{custom}default = \"c\" {MARK}"),
        );
        assert_fault(&page(&body), "default");
    }
}

#[test]
fn the_default_of_a_custom_choice_is_any_line_that_is_not_empty() {
    for bad in [r#""""#, r#""a\nb""#] {
        let body = control(
            "choice",
            &format!("{CHOICES}custom = true\ndefault = {bad} {MARK}"),
        );
        assert_fault(&page(&body), "default");
    }
    assert_eq!(
        valid_kind(
            "choice",
            &format!("{CHOICES}custom = true\ndefault = \"c\"")
        ),
        Kind::Choice {
            default: Some("c".into()),
            choices: vec![choice("a", "A"), choice("b", "B")],
            custom: true,
        }
    );
}

#[test]
fn custom_must_be_a_boolean() {
    let body = control("choice", &format!("{CHOICES}custom = \"yes\" {MARK}"));
    assert_fault(&page(&body), "custom");
}

#[test]
fn the_default_of_a_list_has_values_from_choices_each_once() {
    for bad in ["[\"a\", \"c\"]", "[\"a\", \"a\"]"] {
        let body = control("list", &format!("{CHOICES}default = {bad} {MARK}"));
        assert_fault(&page(&body), "default");
    }
    for (value, default) in [("[]", vec![]), ("[\"b\", \"a\"]", vec!["b", "a"])] {
        assert_eq!(
            valid_kind("list", &format!("{CHOICES}default = {value}")),
            Kind::List {
                default: default.into_iter().map(String::from).collect(),
                choices: vec![choice("a", "A"), choice("b", "B")],
            }
        );
    }
}

// `integer` and `decimal`

#[test]
fn the_numbers_of_an_integer_are_integers() {
    for key in ["min", "max", "step"] {
        for bad in ["1.0", "\"1\"", "inf"] {
            let body = control("integer", &format!("{key} = {bad} {MARK}"));
            assert_fault(&page(&body), key);
        }
    }
}

#[test]
fn the_numbers_of_a_decimal_are_finite() {
    for key in ["min", "max", "step", "default"] {
        for bad in ["inf", "-inf", "nan", "true"] {
            let body = control("decimal", &format!("{key} = {bad} {MARK}"));
            assert_fault(&page(&body), key);
        }
    }
}

#[test]
fn unit_must_be_text() {
    for kind in ["integer", "decimal"] {
        assert_fault(&page(&control(kind, "unit = 1 # <-")), "unit");
    }
}

#[test]
fn min_must_be_lower_than_max() {
    for (kind, min, max) in [
        ("integer", "5", "5"),
        ("integer", "6", "5"),
        ("decimal", "0.5", "0.5"),
        ("decimal", "1", "0.5"),
    ] {
        let body = control(kind, &format!("min = {min} {MARK}\nmax = {max}"));
        assert_fault(&page(&body), "min");
    }
}

#[test]
fn step_must_be_above_0() {
    for (kind, step) in [
        ("integer", "0"),
        ("integer", "-1"),
        ("decimal", "0.0"),
        ("decimal", "-0.1"),
    ] {
        let body = control(kind, &format!("step = {step} {MARK}"));
        assert_fault(&page(&body), "step");
    }
}

#[test]
fn a_number_default_must_be_inside_the_range() {
    for (kind, range, default) in [
        ("integer", "min = 1\nmax = 5", "0"),
        ("integer", "min = 1\nmax = 5", "6"),
        ("integer", "min = 1", "0"),
        ("decimal", "min = 1\nmax = 5", "0.9"),
        ("decimal", "min = 1\nmax = 5", "5.1"),
        ("decimal", "max = 5", "6"),
    ] {
        let body = control(kind, &format!("{range}\ndefault = {default} {MARK}"));
        assert_fault(&page(&body), "default");
    }
}

#[test]
fn min_and_max_are_allowed_as_a_default() {
    for default in [1, 5] {
        assert_eq!(
            valid_kind(
                "integer",
                &format!("min = 1\nmax = 5\ndefault = {default}\nunit = \"px\"")
            ),
            Kind::Integer {
                default: Some(default),
                min: Some(1),
                max: Some(5),
                step: 1,
                step_start: None,
                unit: Some("px".into()),
            }
        );
    }
}

#[test]
fn a_decimal_takes_integers_and_steps_by_a_tenth() {
    assert_eq!(
        valid_kind("decimal", "min = 1\nmax = 5.5\ndefault = 5"),
        Kind::Decimal {
            default: Some(5.0),
            min: Some(1.0),
            max: Some(5.5),
            step: 0.1,
            step_start: None,
            unit: None,
        }
    );
}

// `text`, `file` and `folder`

#[test]
fn the_default_of_a_text_is_one_line_and_not_empty() {
    for bad in [r#""""#, r#""a\nb""#, r#""a\u0007b""#] {
        let body = control("text", &format!("default = {bad} {MARK}"));
        assert_fault(&page(&body), "default");
    }
}

#[test]
fn a_path_default_starts_at_the_root_or_the_home_folder() {
    for kind in ["file", "folder"] {
        for bad in ["", "me.png", "./me.png", "~", "~me/me.png", "$HOME/me.png"] {
            let body = control(kind, &format!("default = \"{bad}\" {MARK}"));
            assert_fault(&page(&body), "default");
        }
        let body = control(kind, &format!("default = \"/a\\nb\" {MARK}"));
        assert_fault(&page(&body), "default");
        for good in ["/srv/me.png", "~/me.png"] {
            assert_valid(&page(&control(kind, &format!("default = \"{good}\""))));
        }
    }
}

#[test]
fn extensions_are_lowercase_without_a_dot() {
    for bad in [
        "\"png\"",
        "[]",
        "[1]",
        "[\"\"]",
        "[\"png\", \".jpg\"]",
        "[\"tar.gz\"]",
        "[\"PNG\"]",
        "[\"p g\"]",
    ] {
        let body = control("file", &format!("extensions = {bad} {MARK}"));
        assert_fault(&page(&body), "extensions");
    }
    assert_eq!(
        valid_kind("file", "extensions = [\"png\", \"mp4\"]"),
        Kind::File {
            default: None,
            extensions: vec!["png".into(), "mp4".into()],
        }
    );
}

// The form model

#[test]
fn a_valid_file_gives_the_form_model_in_the_order_of_the_file() {
    let source = r#"
schema = 1
title = "Example"
table = "example"
help = """\
    One. \
    Two."""
keywords = ["sample", "demo"]

[[section]]
title = "Look"
help = "How it looks."

[[section.control]]
type = "toggle"
key = "bar.shown"
label = "Show the bar"
help = "Applies at the next login."
default = false

[[section.control]]
type = "integer"
key = "bar.size"
label = "Size"
unset-label = "Set by the theme"

[[section]]

[[section.control]]
type = "folder"
key = "save-dir"
label = "Save in"
default = "~/Pictures"

[[section.control]]
type = "text"
key = "launcher"
label = "Launcher"
"#;
    let control = |key: &str, label: &str, kind| Control {
        key: key.into(),
        label: label.into(),
        help: None,
        unset_label: None,
        kind,
    };
    let expected = Page {
        title: "Example".into(),
        table: "example".into(),
        help: Some("One. Two.".into()),
        keywords: vec!["sample".into(), "demo".into()],
        sections: vec![
            Section {
                title: Some("Look".into()),
                help: Some("How it looks.".into()),
                controls: vec![
                    Control {
                        help: Some("Applies at the next login.".into()),
                        ..control("bar.shown", "Show the bar", Kind::Toggle { default: false })
                    },
                    Control {
                        unset_label: Some("Set by the theme".into()),
                        ..control(
                            "bar.size",
                            "Size",
                            Kind::Integer {
                                default: None,
                                min: None,
                                max: None,
                                step: 1,
                                step_start: None,
                                unit: None,
                            },
                        )
                    },
                ],
            },
            Section {
                title: None,
                help: None,
                controls: vec![
                    control(
                        "save-dir",
                        "Save in",
                        Kind::Folder {
                            default: Some("~/Pictures".into()),
                        },
                    ),
                    control("launcher", "Launcher", Kind::Text { default: None }),
                ],
            },
        ],
    };
    assert_eq!(assert_valid(source), expected);
}

#[test]
fn a_key_that_appears_twice_is_named() {
    for (source, key) in [
        (
            format!("{HEAD}title = \"Again\" {MARK}\n{SECTION}"),
            "title",
        ),
        // A quoted key is the same key.
        (
            format!("{HEAD}\"title\" = \"Again\" {MARK}\n{SECTION}"),
            "title",
        ),
        (format!("{HEAD}a.b = 1\na.b = 2 {MARK}\n"), "b"),
        (format!("{HEAD}a = {{ c = 1, c = 2 }} {MARK}\n"), "c"),
        (format!("{HEAD}[twice]\n[twice] {MARK}\n"), "twice"),
        // A line break in the name does not split the message.
        (format!("\"a\\nb\" = 1\n\"a\\nb\" = 2 {MARK}\n"), r"a\nb"),
    ] {
        assert_fault(&source, key);
    }
}

#[test]
fn a_problem_is_never_on_a_line_past_the_end_of_the_file() {
    for end in ["", "\n", "\n\n\n", "\r\n\r\n"] {
        let source = format!("{HEAD}help = \"\"\"never closed{end}");
        let problems = problems(&source);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(
            problems[0].line,
            Some(source.lines().count()),
            "{problems:?} in {source:?}"
        );
    }
}

#[test]
fn a_bad_byte_at_the_start_of_a_line_is_on_that_line() {
    let mut source = HEAD.as_bytes().to_vec();
    source.extend_from_slice(b"\xff\n");
    let problems = parse(&source).unwrap_err();
    assert_eq!(problems[0].line, Some(4), "{problems:?}");
}

#[test]
fn a_section_or_control_entry_that_is_not_a_table_is_a_problem() {
    assert_fault(&format!("{HEAD}section = [1] {MARK}\n"), "section");
    assert_fault(
        &format!("{HEAD}[[section]]\ncontrol = [1] {MARK}\n"),
        "control",
    );
}

#[test]
fn a_quote_in_a_key_is_shown_as_it_is() {
    for key in ["it's", "say \"x\""] {
        let quoted = format!("\"{}\"", key.replace('"', "\\\""));
        assert_fault(&format!("{HEAD}{quoted} = 1 {MARK}\n{SECTION}"), key);
        assert_fault(&format!("{HEAD}{quoted} = 1\n{quoted} = 2 {MARK}\n"), key);
    }
}

// Schema 2 and `step-start`

/// As [`page`], in schema 2.
fn page2(body: &str) -> String {
    page(body).replace("schema = 1", "schema = 2")
}

/// The only control of a valid page.
#[track_caller]
fn only_control(source: &str) -> Control {
    assert_valid(source).sections.remove(0).controls.remove(0)
}

/// What one press down and one press up give for `control` while its key is unset.
fn steps(control: &Control) -> [Option<Value>; 2] {
    [false, true].map(|up| control.stepped(&Reading::Unset, up))
}

#[test]
fn an_unset_number_steps_one_step_from_step_start() {
    let integers = |a, b| [Some(Value::Integer(a)), Some(Value::Integer(b))];
    let floats = |a, b| [Some(Value::Float(a)), Some(Value::Float(b))];
    for (kind, more, expected) in [
        ("integer", "step-start = 48", integers(47, 49)),
        ("integer", "step-start = 48\nstep = 8", integers(40, 56)),
        ("decimal", "step-start = 48", floats(47.9, 48.1)),
        ("decimal", "step-start = 0.2\nstep = 0.1", floats(0.1, 0.3)),
        // The range holds the result, also from a start at one of its ends.
        (
            "integer",
            "step-start = 9\nmin = 1\nmax = 9",
            integers(8, 9),
        ),
        (
            "integer",
            "step-start = 1\nmin = 1\nmax = 9\nstep = 5",
            integers(1, 6),
        ),
        (
            "decimal",
            "step-start = 1\nmin = 1\nmax = 1.5\nstep = 1",
            floats(1.0, 1.5),
        ),
    ] {
        let control = only_control(&page2(&control(kind, more)));
        assert_eq!(steps(&control), expected, "{kind}: {more}");
    }
}

#[test]
fn step_start_counts_only_where_there_is_no_number_to_step_from() {
    let control = only_control(&page2(&control("integer", "step-start = 48")));
    let step = |value: &str| {
        let table = toml::from_str(&format!("size = {value}")).unwrap();
        control.stepped(&control.read(&table), true)
    };
    assert_eq!(step("5"), Some(Value::Integer(6)));
    // Text in the place of the number is no number, so it is not 0 either.
    assert_eq!(step("'tall'"), Some(Value::Integer(49)));
    // A fraction is no number of an `integer`.
    assert_eq!(step("5.5"), Some(Value::Integer(49)));
}

#[test]
fn schema_2_reads_a_page_without_step_start_as_schema_1_does() {
    for more in ["min = 1\nstep = 60", "default = 5"] {
        let body = control("integer", more);
        let old = assert_valid(&page(&body));
        assert_eq!(assert_valid(&page2(&body)), old);
    }
    let old = only_control(&page(&control("integer", "")));
    assert_eq!(
        steps(&old),
        [Some(Value::Integer(-1)), Some(Value::Integer(1))]
    );
}

#[test]
fn step_start_is_an_unknown_key_in_schema_1() {
    for body in [
        control("integer", "step-start = 48 # <-"),
        // Nothing more is said about its value or its place.
        control("decimal", "step-start = \"x\" # <-\ndefault = 1"),
        control("text", "step-start = 48 # <-"),
    ] {
        assert_fault(&page(&body), "step-start");
        let message = &problems(&page(&body))[0].message;
        assert!(message.contains("not a known key"), "{message}");
    }
}

#[test]
fn schema_2_is_advised_only_where_it_takes_step_start() {
    for (kind, advised) in [("integer", true), ("decimal", true), ("text", false)] {
        let source = page(&control(kind, "step-start = 1 # <-"));
        let message = &problems(&source)[0].message;
        assert_eq!(message.contains("`schema = 2`"), advised, "{message}");
    }
}

#[test]
fn step_start_cannot_be_used_together_with_default() {
    for kind in ["integer", "decimal"] {
        let body = control(kind, "default = 5\nstep-start = 5 # <-");
        assert_fault(&page2(&body), "step-start");
        let message = &problems(&page2(&body))[0].message;
        assert!(message.contains("`default`"), "{message}");
    }
}

#[test]
fn step_start_belongs_only_to_the_number_types() {
    for kind in ["toggle", "choice", "text", "file", "folder", "list"] {
        let more = match kind {
            "toggle" => "default = true\n".to_owned(),
            "choice" => CHOICES.to_owned(),
            "list" => format!("default = []\n{CHOICES}"),
            _ => String::new(),
        };
        let body = control(kind, &format!("{more}step-start = 1 # <-"));
        assert_fault(&page2(&body), "step-start");
    }
}

#[test]
fn step_start_has_the_number_type_of_its_control() {
    for (kind, bad) in [
        ("integer", "1.5"),
        ("integer", "48.0"),
        ("integer", "\"48\""),
        ("decimal", "\"48\""),
        ("decimal", "true"),
        ("decimal", "inf"),
        ("decimal", "nan"),
    ] {
        let body = control(kind, &format!("step-start = {bad} # <-"));
        assert_fault(&page2(&body), "step-start");
    }
}

#[test]
fn step_start_must_be_inside_the_range() {
    for (kind, range, start) in [
        ("integer", "min = 1\nmax = 5", "0"),
        ("integer", "min = 1\nmax = 5", "6"),
        ("integer", "min = 1", "0"),
        ("decimal", "min = 1\nmax = 5", "0.9"),
        ("decimal", "max = 5", "5.1"),
    ] {
        let body = control(kind, &format!("{range}\nstep-start = {start} # <-"));
        assert_fault(&page2(&body), "step-start");
    }
    for start in [1, 5] {
        let more = format!("min = 1\nmax = 5\nstep-start = {start}");
        assert_valid(&page2(&control("integer", &more)));
    }
}

#[test]
fn a_schema_above_2_is_still_refused() {
    let source = page2(&control("integer", "step-start = 48")).replace("schema = 2", "schema = 3");
    let problems = problems(&source);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].message.contains("reads up to 2"),
        "{problems:?}"
    );
}
