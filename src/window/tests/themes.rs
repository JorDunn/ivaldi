//! The themes in the whole window: the main layout of each page in Index, light and dark,
//! at the smallest window, and what Classic draws in another way.

use std::fs;

use midgard::style;

use tempfile::TempDir;

use super::page_files::Trial;
use super::*;

/// Half a pixel, for what rounding adds.
const SLACK: f32 = 0.5;

/// Both modes of Index.
fn index() -> [Theme; 2] {
    [Theme::index(Mode::Light), Theme::index(Mode::Dark)]
}

/// The smallest window that the compositor may give.
fn smallest() -> Size {
    window_settings().min_size.expect("the window has a limit")
}

/// Something in the window, where it is on the screen.
#[derive(Debug)]
struct Part {
    what: String,
    bounds: Rectangle,
    in_page: bool,
    /// It is in something that scrolls, so it need not be in the window's height.
    scrolls: bool,
}

/// Reads where the controls and the texts are. What a scrollable inside the page holds is
/// cut off by it, so only the scrollable itself counts.
#[derive(Default)]
struct Layout {
    view: Rectangle,
    /// The page is taller than its view, so it has a scroll bar.
    scrolls: bool,
    parts: Vec<Part>,
    /// The controls of the page that take the focus.
    stops: usize,
    entering: bool,
    inside: bool,
    scrolled: Vector,
    /// A scrollable that is not the page's was just met.
    nesting: bool,
    nested: bool,
}

impl Layout {
    fn add(&mut self, what: &str, bounds: Rectangle) {
        if self.inside && self.nested {
            return;
        }
        let bounds = if self.inside {
            bounds - self.scrolled
        } else {
            bounds
        };
        self.parts.push(Part {
            what: what.to_owned(),
            bounds,
            in_page: self.inside,
            scrolls: self.inside || self.nested,
        });
    }
}

impl Operation for Layout {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let outer = (self.inside, self.nested);
        self.inside |= std::mem::take(&mut self.entering);
        self.nested |= std::mem::take(&mut self.nesting);
        operate(self);
        (self.inside, self.nested) = outer;
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::from(PAGE)) {
            self.add("the page", bounds);
            self.entering = true;
            self.scrolled = translation;
            self.view = bounds;
            self.scrolls = content.height > bounds.height;
        } else {
            self.add("a scrollable", bounds);
            self.nesting = true;
        }
    }

    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, _state: &mut dyn Focusable) {
        self.stops += usize::from(self.inside);
        self.add("a control", bounds);
    }

    fn text(&mut self, _id: Option<&Id>, bounds: Rectangle, text: &str) {
        if !text.is_empty() {
            self.add(text, bounds);
        }
    }
}

impl Harness {
    fn layout(&mut self) -> Layout {
        let mut layout = Layout::default();
        self.with_ui(|ui, renderer| ui.operate(renderer, &mut layout));
        layout
    }

    fn draw_again(&mut self) {
        let redraw = window::Event::RedrawRequested(Instant::now());
        self.events(&[Event::Window(redraw)]);
    }

    /// Presses the first button `button` that comes after a text that `is_heading`.
    #[track_caller]
    fn open_part(&mut self, is_heading: fn(&str) -> bool, button: &str) {
        self.draw_again();
        let parts = self.layout().parts;
        let at = parts
            .iter()
            .position(|part| part.in_page && is_heading(&part.what))
            .expect("the page has the heading");
        let found = parts[at..].iter().find(|part| part.what == button);
        let place = found.expect("the heading has a button").bounds.center();
        self.button(place, true);
        self.button(place, false);
        self.draw_again();
    }

    fn press_tab(&mut self) {
        self.key(Named::Tab);
        self.draw_again();
    }
}

/// The page that is open, in `theme` and at the smallest window: what it shows fits the
/// window, and Tab brings each of its controls into view. Returns how many there are.
#[track_caller]
fn check(window: &mut Harness, theme: Theme) -> usize {
    let page = window.app.pages[window.app.open].title();
    let name = format!("{page}, {} {:?}", theme.name, theme.mode);
    let changed = AppearanceEvent::Changed(Arc::new(theme));
    window.send(Message::Appearance(changed));
    window.room = smallest();
    window.draw_again();

    let layout = window.layout();
    let room = window.room;
    let view = layout.view;
    assert!(
        view.width > 0.0 && view.x + view.width <= room.width + SLACK,
        "{name}: the page is at {view:?} in a window of {room:?}"
    );
    // A scroll bar takes the right edge of the page.
    let bar = window.app.theme.sizes.progress_girth;
    let right = view.x + view.width - if layout.scrolls { bar } else { 0.0 };
    for Part {
        what,
        bounds,
        in_page,
        scrolls,
    } in &layout.parts
    {
        let (from, to) = if *in_page {
            (view.x, right)
        } else {
            (0.0, room.width)
        };
        assert!(
            *scrolls || bounds.y >= -SLACK && bounds.y + bounds.height <= room.height + SLACK,
            "{name}: {what} at {bounds:?} is not in the height of {room:?}"
        );
        assert!(
            bounds.width > SLACK && bounds.height > SLACK,
            "{name}: {what} has no room: {bounds:?}"
        );
        assert!(
            bounds.x >= from - SLACK && bounds.x + bounds.width <= to + SLACK,
            "{name}: {what} at {bounds:?} is not between {from} and {to}"
        );
    }

    // The close button, the search field and the list.
    for _ in 0..OUTSIDE {
        window.press_tab();
    }
    for stop in 1..=layout.stops {
        window.press_tab();
        let Shown { view, control, .. } = window.shown();
        let control = control.unwrap_or_else(|| panic!("{name}: stop {stop} has no focus"));
        // iced scrolls to a whole pixel.
        let top = control.y - view.y;
        let below = control.y + control.height - (view.y + view.height);
        let seen = if control.height > view.height {
            top.abs() < 1.0
        } else {
            top > -1.0 && below < 1.0
        };
        assert!(
            seen,
            "{name}: stop {stop} at {control:?} is not in {view:?}"
        );
    }
    window.press_tab();
    assert!(
        window.shown().control.is_none(),
        "{name}: the page has more stops than {}",
        layout.stops
    );
    layout.stops
}

/// [`check`] in both modes of Index, each on a window of its own from `open`. The page
/// must show `shows`, so that it is checked with its content.
#[track_caller]
fn check_page(open: impl Fn() -> Trial, shows: &str, least_stops: usize) {
    for theme in index() {
        let mut trial = open();
        trial.until(shows, |trial| trial.shows(shows));
        let stops = check(&mut trial.window, theme);
        assert!(stops >= least_stops, "only {stops} stops");
    }
}

/// The window with one of the built-in pages, on this folder.
fn built_in_on(dir: TempDir, title: &str) -> Trial {
    let places = Places::in_dir(dir.path());
    let mut trial = Trial::with(dir, |store| {
        let mut pages = pages::registry(store, &places).into_iter();
        pages
            .find(|page| page.title() == title)
            .expect("the page is built in")
    });
    trial.open(0);
    trial
}

fn built_in(title: &str) -> Trial {
    built_in_on(tempfile::tempdir().unwrap(), title)
}

/// The built-in pages are those of the registry, so that a page added there fails here
/// until it has a check.
#[test]
fn every_built_in_page_fits_the_smallest_window_in_index() {
    let dir = tempfile::tempdir().unwrap();
    let pages = pages::registry(&Store::in_dir(dir.path()), &Places::in_dir(dir.path()));
    for page in &pages {
        match page.title() {
            "About" => check_page(|| built_in("About"), env!("CARGO_PKG_VERSION"), 0),
            "Appearance" => check_page(|| built_in("Appearance"), "Classic", 4),
            "Wallpaper" => {
                let config = "[wallpaper]\npath = \"{dir}/first.png\"\n";
                check_page(|| super::wallpaper::open(config).0, "Remove wallpaper", 2);
            }
            "Input" => check_page(|| super::input::open(""), "Touchpad", 16),
            "Displays" => check_page(|| super::displays::Open::new("").trial, "Rotation", 10),
            "Layout" => {
                let config = "[layout]\ndefault-column-width = { fixed = 600 }\n\
                     preset-column-widths = [{ fixed = 700 }]\n";
                check_page(|| super::layout::open(config), "Preset widths", 10);
            }
            "Key bindings" => {
                let config = "[key-bindings]\n\"Mod+Q\" = { action = \"close-window\" }\n";
                check_page(|| super::key_bindings::open(config), "Add binding", 2);
            }
            "niri" => {
                for theme in index() {
                    let mut open = super::niri::Open::new("", theme.clone());
                    assert_eq!(check(&mut open.window, theme), 2);
                }
            }
            title => panic!("the page {title} has no layout check"),
        }
    }
}

/// The rows of the editor are closed until asked for. One part of each kind is opened.
#[test]
fn the_theme_editor_fits_the_smallest_window_in_index() {
    let open = || {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("themes")).unwrap();
        let theme = "schema = 2\nid = \"mine\"\nextends = \"index\"\nname = \"Mine\"\n";
        fs::write(dir.path().join("themes/mine.toml"), theme).unwrap();
        fs::write(dir.path().join("theme.toml"), "theme = \"mine\"\n").unwrap();
        let mut trial = built_in_on(dir, "Appearance");
        trial.until("the editor", |trial| trial.shows("Show colors"));
        // As tall as all of it, so that each button can be pressed where it is.
        trial.window.room = Size::new(smallest().width, 40_000.0);
        // Colors, a type role, corners, strokes, the shadows of a ground and a motion.
        let parts: [fn(&str) -> bool; 6] = [
            |_| true,
            |heading| heading.ends_with("(clock)"),
            |heading| heading == "Corners",
            |heading| heading == "Strokes",
            |heading| heading == "Shadows and outlines of the ground light",
            |heading| heading.ends_with("(popover)"),
        ];
        for (at, part) in parts.into_iter().enumerate() {
            let button = if at == 0 { "Show colors" } else { "Show" };
            trial.window.open_part(part, button);
        }
        let shown = trial.window.layout().parts;
        let count = |what: &str| shown.iter().filter(|part| part.what == what).count();
        assert_eq!((count("Hide colors"), count("Hide")), (1, 5));
        trial
    };
    // Far more stops than the closed editor has.
    check_page(open, "Hide colors", 100);
}

#[test]
fn the_page_of_a_page_file_fits_the_smallest_window_in_index() {
    check_page(|| Trial::example(""), "Screen edge", 10);
}

#[test]
fn the_page_about_broken_page_files_fits_the_smallest_window_in_index() {
    let open = || {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("xdg-data/midgard/pages");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("broken.toml"), "schema = 3\n").unwrap();
        let mut trial = Trial::with(dir, |store| {
            let task = pages::from_files(store);
            let mut actions = task::into_stream(task).expect("the files are read");
            let Some(Action::Output(late)) = block_on(actions.next()) else {
                panic!("the page files are not read");
            };
            late.entries().remove(0)
        });
        trial.window.send(Message::Open(0));
        trial
    };
    let reason = "Line 1: `schema` is 3, and this ivaldi reads up to 2";
    check_page(open, reason, 1);
}

/// What differs: the two themes put the ring of a control on other sides of its edge.
#[test]
fn classic_draws_the_focus_ring_inside_the_control_and_index_keeps_room_outside_it() {
    // The room between the text of the page's button and the edge of its focus stop.
    let room = |theme: Theme| {
        let log = Log::default();
        let page = entry(TestPage {
            title: "Page",
            keywords: &[],
            log: log.clone(),
        });
        let parts = Harness::with_pages(theme, vec![page], log).layout().parts;
        let in_page = |what: &str| {
            let part = parts.iter().find(|part| part.in_page && part.what == what);
            part.expect("the page has a button").bounds
        };
        in_page("Press").x - in_page("a control").x
    };
    let classic = Theme::classic(Mode::Dark);
    let index = crate::testing::theme();
    assert!(classic.geometry.stroke.ring_offset < 0.0);
    assert_eq!(style::container::focus_frame_padding(&classic), 0.0);
    let outside = style::container::focus_frame_padding(&index);
    assert!(outside > 0.0);
    assert_eq!(room(index), room(classic) + outside);
}

/// What differs: only Index has a mark before a section heading.
#[test]
fn classic_puts_no_mark_before_a_section_heading_and_index_does() {
    for (theme, marked) in [
        (Theme::classic(Mode::Dark), false),
        (crate::testing::theme(), true),
    ] {
        let name = theme.name.clone();
        let open = super::niri::Open::new("", theme);
        assert_eq!(open.says("\u{a7}"), marked, "{name}");
    }
}

/// A page with a scrollable of its own, and a text after it.
struct ScrollingPart;

impl Page for ScrollingPart {
    type Message = &'static str;

    fn title(&self) -> &str {
        "Scrolling part"
    }

    fn view<'a>(&'a self, _theme: &'a Theme) -> Element<'a, Self::Message> {
        let inside = iced::widget::scrollable(iced::widget::text("Inside")).height(40.0);
        iced::widget::column![inside, iced::widget::text("After")].into()
    }
}

#[test]
fn the_fit_check_still_reads_what_comes_after_a_scrollable_of_the_page() {
    let theme = crate::testing::theme();
    let page = entry(ScrollingPart);
    let parts = Harness::with_pages(theme, vec![page], Log::default())
        .layout()
        .parts;
    let read = |what: &str| parts.iter().any(|part| part.what == what);
    assert!(read("After"), "{parts:?}");
    assert!(!read("Inside"), "{parts:?}");
}
