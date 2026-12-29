//! The themes in the whole window: the main layout of each page in Index, light and dark,
//! at the smallest window, and what Classic draws in another way.

use std::fs;

use midgard::style;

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
    nested: bool,
}

impl Layout {
    fn add(&mut self, what: &str, bounds: Rectangle) {
        if !self.nested {
            let bounds = if self.inside {
                bounds - self.scrolled
            } else {
                bounds
            };
            self.parts.push(Part {
                what: what.to_owned(),
                bounds,
                in_page: self.inside,
            });
        }
    }
}

impl Operation for Layout {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let outer = (self.inside, self.nested);
        self.inside |= std::mem::take(&mut self.entering);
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
            self.entering = true;
            self.scrolled = translation;
            self.view = bounds;
            self.scrolls = content.height > bounds.height;
        } else {
            self.add("a scrollable", bounds);
            self.nested |= self.inside;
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

    fn press_tab(&mut self) {
        self.key(Named::Tab);
        self.draw_again();
    }
}

/// The page that is open, in `theme` and at the smallest window: what it shows fits the
/// window, and Tab brings each of its controls into view. Returns how many there are.
#[track_caller]
fn check(window: &mut Harness, theme: Theme) -> usize {
    let name = format!("{} {:?}", theme.name, theme.mode);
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
    } in &layout.parts
    {
        let (from, to) = if *in_page {
            (view.x, right)
        } else {
            (0.0, room.width)
        };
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

/// The window with one of the built-in pages, on a folder of its own.
fn built_in(title: &str) -> Trial {
    let dir = tempfile::tempdir().unwrap();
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

#[test]
fn the_about_page_fits_the_smallest_window_in_index() {
    check_page(|| built_in("About"), env!("CARGO_PKG_VERSION"), 0);
}

#[test]
fn the_appearance_page_fits_the_smallest_window_in_index() {
    check_page(|| built_in("Appearance"), "Classic", 4);
}

#[test]
fn the_wallpaper_page_fits_the_smallest_window_in_index() {
    let config = "[wallpaper]\npath = \"{dir}/first.png\"\n";
    check_page(|| super::wallpaper::open(config).0, "Remove wallpaper", 2);
}

#[test]
fn the_input_page_fits_the_smallest_window_in_index() {
    check_page(|| super::input::open(""), "Touchpad", 16);
}

#[test]
fn the_displays_page_fits_the_smallest_window_in_index() {
    check_page(|| super::displays::Open::new("").trial, "Rotation", 10);
}

#[test]
fn the_layout_page_fits_the_smallest_window_in_index() {
    let config = "[layout]\ndefault-column-width = { fixed = 600 }\n\
         preset-column-widths = [{ fixed = 700 }]\n";
    check_page(|| super::layout::open(config), "Preset widths", 10);
}

#[test]
fn the_key_bindings_page_fits_the_smallest_window_in_index() {
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"close-window\" }\n";
    check_page(|| super::key_bindings::open(config), "Add binding", 2);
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

#[test]
fn the_niri_page_fits_the_smallest_window_in_index() {
    for theme in index() {
        let mut open = super::niri::Open::new("", theme.clone());
        assert_eq!(check(&mut open.window, theme), 2);
    }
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
