//! The niri page in the whole window: the keyboard, and what is drawn.

use std::fs;
use std::path::PathBuf;

use iced::advanced::subscription::into_recipes;
use iced_test::selector::Candidate;
use iced_test::simulator::Simulator;
use ivaldi::niri::Places;
use midgard::theme::Color;
use tempfile::TempDir;

use super::*;

/// Far longer than any step takes, so that only a step that never comes reaches it.
const LIMIT: Duration = Duration::from_secs(20);

const OUTPUTS: &str = "include optional=true \"midgard-outputs.kdl\"";
const MAIN: &str = "include optional=true \"midgard.kdl\"";

/// The stops before the page's: the close button, the search field and the list.
const OUTSIDE: usize = 3;

/// Room for the whole page.
const TALL: Size = Size::new(700.0, 1000.0);

/// The window with the built-in pages and the niri page open, on folders of its own.
pub(super) struct Open {
    pub(super) window: Harness,
    dir: TempDir,
    sent: mpsc::Receiver<Message>,
}

impl Open {
    pub(super) fn new(config: &str, theme: Theme) -> Self {
        Self::within(tempfile::tempdir().unwrap(), config, theme)
    }

    /// As `new`, in this folder.
    fn within(dir: TempDir, config: &str, theme: Theme) -> Self {
        fs::create_dir_all(dir.path().join("config/niri")).unwrap();
        fs::write(dir.path().join("config/niri/config.kdl"), config).unwrap();
        let pages = pages::registry(&Store::in_dir(dir.path()), &Places::in_dir(dir.path()));
        let page = pages
            .iter()
            .position(|page| page.title() == "niri")
            .unwrap();
        let mut window = Harness::with_pages(theme, pages, Log::default());
        window.send(Message::Open(page));
        let (out, sent) = mpsc::channel();
        for recipe in into_recipes(window.app.events()) {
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
        let mut open = Self { window, dir, sent };
        open.until("the first look", |open| !open.says("Checking"));
        open
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config/niri/config.kdl")
    }

    fn ui(&self) -> Simulator<'_, Message> {
        Simulator::with_size(iced::Settings::default(), TALL, self.window.app.view())
    }

    pub(super) fn says(&self, part: &str) -> bool {
        self.ui()
            .find(|target: Candidate<'_>| match target {
                Candidate::Text { content, .. } => content.contains(part).then_some(()),
                _ => None,
            })
            .is_ok()
    }

    /// Takes what the subscription sends until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + LIMIT;
        while !done(self) {
            let left = end.saturating_duration_since(Instant::now());
            let next = self.sent.recv_timeout(left);
            self.window
                .send(next.unwrap_or_else(|_| panic!("never: {what}")));
        }
    }

    /// Changes the config as an editor does, and waits until the page has it.
    fn outside(&mut self, config: &str, part: &str) {
        fs::write(self.config(), config).unwrap();
        self.until(part, |open| open.says(part));
    }

    /// The page as it is drawn, and how much of it is in `color`.
    fn drawn(&mut self, color: Color) -> usize {
        let theme = midgard::to_iced_theme(&self.window.app.theme, CHROME);
        let cursor = mouse::Cursor::Unavailable;
        let mut ui = UserInterface::build(
            self.window.app.view(),
            TALL,
            Cache::default(),
            &mut self.window.renderer,
        );
        ui.draw(&mut self.window.renderer, &theme, &Style::default(), cursor);
        let pixels = self.window.renderer.screenshot(
            Size::new(TALL.width as u32, TALL.height as u32),
            1.0,
            iced::Color::TRANSPARENT,
        );
        let wanted = color.into_iced().into_rgba8();
        let near = |pixel: &&[u8; 4]| (0..3).all(|at| pixel[at].abs_diff(wanted[at]) <= 2);
        pixels.as_chunks::<4>().0.iter().filter(near).count()
    }
}

#[test]
fn the_search_finds_the_page_by_the_name_of_a_file() {
    let mut open = Open::new("", crate::testing::theme());
    for search in ["niri", "midgard.kdl", "overview"] {
        open.window.send(Message::Search(search.to_owned()));
        assert!(open.window.listed().contains(&"niri"), "{search}");
    }
}

#[test]
fn the_keyboard_copies_each_line_and_every_stop_shows_its_focus() {
    let mut open = Open::new("", crate::testing::theme());
    let mut looks = Vec::new();
    for _ in 0..OUTSIDE {
        open.window.key(Named::Tab);
        looks.push(open.window.pixels());
    }
    for line in [OUTPUTS, MAIN] {
        open.window.key(Named::Tab);
        let look = open.window.pixels();
        assert!(!looks.contains(&look), "no focus is shown");
        looks.push(look);
        let Shown { view, control, .. } = open.window.shown();
        let control = control.expect("the stop is on the page");
        assert!(control.y >= view.y && control.y + control.height <= view.y + view.height);
        open.window.key(Named::Enter);
        assert_eq!(open.window.copied.pop().as_deref(), Some(line));
    }
    // There is no other stop on the page.
    open.window.key(Named::Tab);
    assert!(open.window.shown().control.is_none());
}

#[test]
fn a_change_from_outside_keeps_the_focus_where_it_is() {
    let mut open = Open::new("", crate::testing::theme());
    for _ in 0..OUTSIDE + 2 {
        open.window.key(Named::Tab);
    }
    let states = [
        (format!("{MAIN}\n"), "niri includes midgard.kdl."),
        (
            format!("{MAIN}\nlayout {{ gaps 1; }}\n"),
            "come after the line",
        ),
        ("layout {".to_owned(), "cannot be told"),
        (String::new(), "niri does not include midgard.kdl"),
    ];
    for (config, part) in states {
        open.outside(&config, part);
        open.window.key(Named::Enter);
        assert_eq!(open.window.copied.pop().as_deref(), Some(MAIN), "{part}");
        // And the next Tab goes on from there.
        open.window.shift_tab();
        open.window.key(Named::Enter);
        assert_eq!(open.window.copied.pop().as_deref(), Some(OUTPUTS), "{part}");
        open.window.key(Named::Tab);
    }
}

#[test]
fn each_state_is_drawn_in_the_color_of_its_status() {
    // Classic too: it has grounds of its own for windows, with their own status colors.
    for theme in [
        Theme::index(Mode::Light),
        Theme::index(Mode::Dark),
        Theme::classic(Mode::Light),
        Theme::classic(Mode::Dark),
    ] {
        let status = theme.ground(CHROME).status;
        let both = format!("{OUTPUTS}\n{MAIN}\n");
        let cases = [
            (both.as_str(), status.success),
            ("", status.warning),
            (
                "include optional=true \"midgard.kdl\"\nlayout { gaps 1; }\noutput \"a\" {}\n\
                 include optional=true \"midgard-outputs.kdl\"\n",
                status.warning,
            ),
            ("layout {", status.danger),
        ];
        for (config, color) in cases {
            let mut open = Open::new(config, theme.clone());
            for other in [status.success, status.warning, status.danger] {
                let found = open.drawn(other);
                if other == color {
                    // The marks of two messages, whose strokes are thin.
                    assert!(found > 10, "{config:?}: {found} of {other:?}");
                } else {
                    assert_eq!(found, 0, "{config:?}: {other:?}");
                }
            }
        }
    }
}

#[test]
fn long_names_and_paths_stay_inside_the_narrowest_window() {
    let long = "Unbroken".repeat(40);
    let config = format!("output \"{long}\" {{ }}\n{OUTPUTS}\n{MAIN}\nbinds {{ {long} {{ }}; }}\n");
    // Far more letters than fit on the few lines that the words around the path need.
    let outer = tempfile::tempdir().unwrap();
    let folder = outer.path().join(&long[..200]).join(&long[..200]);
    fs::create_dir_all(&folder).unwrap();
    let dir = tempfile::Builder::new()
        .prefix(&long[..160])
        .tempdir_in(folder)
        .unwrap();
    let path = dir.path().display().to_string();
    let open = Open::within(dir, &config, crate::testing::theme());
    let place = |width: f32, part: &str| {
        let size = Size::new(width, 4000.0);
        let mut ui = Simulator::with_size(iced::Settings::default(), size, open.window.app.view());
        ui.find(|target: Candidate<'_>| match target {
            Candidate::Text {
                content, bounds, ..
            } if content.contains(part) => Some(bounds),
            _ => None,
        })
        .expect("the text is on the page")
    };
    let narrow = window_settings().min_size.unwrap().width;
    for part in ["do not apply", "win over", &path, OUTPUTS, MAIN] {
        let place = place(narrow, part);
        assert!(place.x + place.width <= narrow, "{part}: {place:?}");
    }
    // A path that does not break is one line that is cut off.
    let line = place(40_000.0, &path).height;
    let lines = place(narrow, &path).height / line;
    assert!(lines > 8.0, "it is cut off after {lines} lines");
}
