//! The arguments of a niri action as one line of text, and back.
//!
//! What an action takes is asked of [`Action::new`], so that niri's rules are written down
//! in `midgard-config` only.

use midgard_config::niri::{Action, Arg};

/// How the text of the arguments of an action is read.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Nothing,
    /// Words with spaces between them: a program and its arguments.
    Words,
    /// The whole text is one argument.
    One {
        number: bool,
        text: bool,
    },
}

fn shape(name: &str) -> Shape {
    let takes = |args: Vec<Arg>| Action::new(name, args).is_ok();
    let word = || Arg::from("a");
    let text = takes(vec![word()]);
    if takes(Vec::new()) && !text {
        Shape::Nothing
    } else if takes(vec![word(), word()]) {
        Shape::Words
    } else {
        let number = takes(vec![Arg::Number(1)]);
        Shape::One { number, text }
    }
}

/// What the action takes, in the words of `midgard-config`. `None` when it takes nothing, or
/// is no action.
pub fn wants(name: &str) -> Option<String> {
    if !is_action(name) || shape(name) == Shape::Nothing {
        return None;
    }
    // No action takes these two together.
    let refused = Action::new(name, vec![Arg::Number(-1), Arg::from("")]);
    refused.err().map(|wants| wants.to_string())
}

pub fn is_action(name: &str) -> bool {
    Action::names().any(|known| known == name)
}

/// Whether the text takes words, some of which can need quotes.
pub fn is_words(name: &str) -> bool {
    is_action(name) && shape(name) == Shape::Words
}

/// The action in one line, for the user to read.
pub fn action(action: &Action) -> String {
    line(action.name(), &write(action.name(), action.args()))
}

pub fn line(name: &str, args: &str) -> String {
    [name, args].join(" ").trim_end().to_owned()
}

/// The text for `args`, which [`read`] reads as the same arguments.
pub fn write(name: &str, args: &[Arg]) -> String {
    let shape = shape(name);
    let words = args.iter().map(|arg| match arg {
        Arg::Number(number) => number.to_string(),
        Arg::Text(text) => {
            let is_quoted = unquoted(text).is_some();
            let quotes = match shape {
                Shape::One { number: true, .. } => text.trim().parse::<i64>().is_ok() || is_quoted,
                Shape::One { .. } => false,
                Shape::Words | Shape::Nothing => {
                    text.is_empty() || text.contains(|c: char| c.is_whitespace() || c == '"')
                }
            };
            match (quotes, shape) {
                (false, _) => text.clone(),
                (true, Shape::One { .. }) => format!("\"{text}\""),
                (true, _) => {
                    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
                    format!("\"{escaped}\"")
                }
            }
        }
    });
    words.collect::<Vec<_>>().join(" ")
}

/// The arguments that `text` says. [`Action::new`] then says whether the action takes them.
pub fn read(name: &str, text: &str) -> Result<Vec<Arg>, String> {
    let (number, takes_text) = match shape(name) {
        Shape::Nothing => return Ok(Vec::new()),
        Shape::Words => return Ok(words(text)?.into_iter().map(Arg::Text).collect()),
        Shape::One { number, text } => (number, text),
    };
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    if number {
        if let Ok(number) = text.parse() {
            return Ok(vec![Arg::Number(number)]);
        }
        if takes_text && let Some(inner) = unquoted(text) {
            return Ok(vec![inner.into()]);
        }
    }
    Ok(vec![text.into()])
}

fn unquoted(text: &str) -> Option<&str> {
    text.strip_prefix('"')?.strip_suffix('"')
}

/// Splits at white space. Double quotes keep it, and in them `\"` and `\\` are the
/// characters themselves. Nothing else has a meaning, as niri starts a program without a
/// shell.
fn words(text: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => {
                let next = chars.next_if(|next| matches!(next, '"' | '\\'));
                word.get_or_insert_default().push(next.unwrap_or(c));
            }
            c if c.is_whitespace() && !quoted => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    if quoted {
        return Err("a double quote is missing".to_owned());
    }
    words.extend(word);
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(name: &str, text: &str) -> Vec<Arg> {
        let args = read(name, text).unwrap();
        Action::new(name, args).unwrap().args().to_vec()
    }

    #[test]
    fn each_action_gets_the_kind_of_argument_that_it_takes() {
        for (name, text, args) in [
            ("close-window", "ignored", vec![]),
            (
                "spawn",
                "sh -c \"a  \\\"b\\\" 5\" 5",
                vec!["sh".into(), "-c".into(), "a  \"b\" 5".into(), "5".into()],
            ),
            (
                "spawn-sh",
                "a | b \"c d\"",
                vec![Arg::from("a | b \"c d\"")],
            ),
            ("focus-workspace", "3", vec![Arg::Number(3)]),
            ("focus-workspace", "\"3\"", vec!["3".into()]),
            ("focus-workspace", "web", vec!["web".into()]),
            ("focus-column", " 2 ", vec![Arg::Number(2)]),
            ("set-column-width", "+10%", vec!["+10%".into()]),
            ("set-column-width", "800", vec!["800".into()]),
            ("switch-layout", "1", vec!["1".into()]),
            ("set-dynamic-cast-monitor", "", vec![]),
            ("set-dynamic-cast-monitor", "DP-1", vec!["DP-1".into()]),
        ] {
            assert_eq!(made(name, text), args, "{name} {text}");
        }
    }

    #[test]
    fn what_an_action_does_not_take_is_refused_with_what_it_wants() {
        for (name, text) in [
            ("spawn", ""),
            ("spawn-sh", " "),
            ("focus-workspace", "300"),
            ("focus-column", "web"),
            ("set-column-width", "wide"),
        ] {
            let refused = read(name, text).map(|args| Action::new(name, args));
            assert!(refused.unwrap().is_err(), "{name} {text}");
            assert!(wants(name).unwrap().starts_with("this action takes"));
        }
        assert!(read("spawn", "a \"b").is_err());
        assert_eq!(wants("close-window"), None);
        assert_eq!(wants("no-action"), None);
    }

    #[test]
    fn a_text_reads_back_as_the_arguments_that_it_was_written_for() {
        let texts = [
            "a", "", " a b ", "\"", "\\", "\\\"", "a\\b c", "3", "'x'", "\"3\"",
        ];
        for text in texts {
            let args = vec!["run".into(), Arg::from(text)];
            assert_eq!(read("spawn", &write("spawn", &args)), Ok(args), "{text:?}");
        }
        for args in [
            vec![Arg::Number(3)],
            vec!["3".into()],
            vec!["\"3\"".into()],
            vec!["a b".into()],
        ] {
            let name = "focus-workspace";
            assert_eq!(read(name, &write(name, &args)), Ok(args));
        }
    }

    #[test]
    fn every_action_says_what_it_takes_or_takes_nothing() {
        for name in Action::names() {
            let nothing = Action::new(name, Vec::new()).is_ok();
            assert!(nothing || wants(name).is_some(), "{name}");
        }
    }
}
