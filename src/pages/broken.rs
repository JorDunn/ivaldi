//! The page that says why page files do not load.

use std::fmt::Write as _;
use std::io::Write;

use iced::widget::text::Wrapping;
use iced::widget::{column, container};
use iced::{Element, Fill};
use ivaldi::page::Problem;
use ivaldi::page_files::Broken;
use midgard::widget::{self, text};
use midgard::{Chrome, Icon, Theme};

use super::{Page, clip};
use crate::check_page::one_line;

const CHROME: Chrome = Chrome::Window;

const INTRO: &str = "Each app describes its settings in a page file. These files do not \
                     load, so their pages are not in the list. The other pages still work.";

/// How many problems of one file are shown. One mistake can make many.
const SHOWN: usize = 5;

pub struct BrokenFiles {
    /// The path of each file, and its problems on lines of their own.
    files: Vec<(String, String)>,
}

impl BrokenFiles {
    pub fn new(broken: &[Broken]) -> Self {
        let files = broken.iter().map(|file| {
            let path = one_line(&file.path);
            let mut reasons = String::new();
            for (index, problem) in file.problems.iter().take(SHOWN).enumerate() {
                let start = if index == 0 { "" } else { "\n" };
                // It may quote the file, which can have a very long name in it.
                let message = clip(&problem.message, 300);
                let _ = match problem.line {
                    Some(line) => write!(reasons, "{start}Line {line}: {message}"),
                    None => write!(reasons, "{start}{message}"),
                };
            }
            let more = file.problems.len().saturating_sub(SHOWN);
            if more > 0 {
                let _ = write!(
                    reasons,
                    "\nThere are {more} more. To see them all, run: ivaldi check-page {path}"
                );
            }
            (path, reasons)
        });
        Self {
            files: files.collect(),
        }
    }
}

/// Writes the problems to `err`, in the form of `ivaldi check-page`.
pub fn report(broken: &[Broken], mut err: impl Write) {
    for file in broken {
        let path = one_line(&file.path);
        for Problem { line, message } in file.problems.iter().take(SHOWN) {
            // `eprintln!` would panic when stderr is closed.
            let _ = match line {
                Some(line) => writeln!(err, "ivaldi: {path}:{line}: {message}"),
                None => writeln!(err, "ivaldi: {path}: {message}"),
            };
        }
    }
}

impl Page for BrokenFiles {
    type Message = std::convert::Infallible;

    fn title(&self) -> &str {
        "Page files"
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::TriangleAlert)
    }

    fn keywords(&self) -> Vec<&str> {
        let names = self.files.iter().map(|(path, _)| path.as_str());
        ["problem", "error", "broken"]
            .into_iter()
            .chain(names)
            .collect()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Self::Message> {
        let wrapped =
            |line: iced::widget::Text<'a>| line.width(Fill).wrapping(Wrapping::WordOrGlyph);
        let mut list =
            column![wrapped(text::secondary(theme, CHROME, INTRO))].spacing(theme.sizes.pill_gap);
        for (path, reasons) in &self.files {
            let words = column![
                wrapped(text::body(theme, CHROME, path.as_str())),
                wrapped(text::secondary(theme, CHROME, reasons.as_str())),
            ]
            .spacing(theme.sizes.gap_tight);
            let entry = container(words).width(Fill).padding(theme.sizes.pill_gap);
            // A stop that does nothing, so that the keyboard scrolls to it.
            list = list.push(widget::focus_stop(theme, CHROME, entry, |_| None));
        }
        list.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_the_file_and_the_line_and_is_not_endless() {
        let problem = |line| Problem {
            line,
            message: "wrong".to_owned(),
        };
        let mut problems = vec![problem(Some(3)), problem(None)];
        problems.resize_with(100, || problem(None));
        let file = Broken {
            path: "/a\nb.toml".into(),
            problems,
        };
        let mut out = Vec::new();
        report(&[file], &mut out);
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<_> = out.lines().collect();
        assert_eq!(lines.len(), SHOWN);
        assert!(lines[0].starts_with("ivaldi: /a") && lines[0].ends_with("b.toml:3: wrong"));
        assert!(lines[1].ends_with("b.toml: wrong"));
    }

    #[test]
    fn the_page_shortens_long_reasons_and_says_how_many_more_there_are() {
        let long = "word ".repeat(1000);
        let problem = |message: &str| Problem {
            line: Some(7),
            message: message.to_owned(),
        };
        let reasons = |problems| {
            let path = "/a.toml".into();
            BrokenFiles::new(&[Broken { path, problems }])
                .files
                .remove(0)
                .1
        };
        let mut problems = vec![problem(&long)];
        problems.resize_with(SHOWN, || problem("wrong"));
        let text = reasons(problems.clone());
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), SHOWN);
        assert!(lines[0].starts_with("Line 7: word word") && lines[0].ends_with('…'));
        assert!(lines[0].chars().count() < 320, "{}", lines[0]);

        problems.push(problem("the sixth"));
        problems.push(problem("the seventh"));
        let text = reasons(problems);
        assert!(!text.contains("the sixth"));
        let more = "There are 2 more. To see them all, run: ivaldi check-page /a.toml";
        assert_eq!(text.lines().last(), Some(more));
    }
}
