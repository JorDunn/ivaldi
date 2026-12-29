//! The themes in the whole window: the main layout of each page in Index, light and dark,
//! at the smallest window, and what Classic draws in another way.

use std::fs;

use iced::advanced::text::{self, Paragraph as _, Renderer};
use iced::alignment;
use iced::widget::text::{LineHeight, Wrapping};
use midgard::theme::TypeRole;
use midgard::{convert, style};
use tempfile::TempDir;

use super::page_files::Trial;
use super::*;

/// Half a pixel, for what rounding adds.
const SLACK: f32 = 0.5;

/// Both modes of Index.
fn index() -> [Theme; 2] {
    [Theme::index(Mode::Light), Theme::index(Mode::Dark)]
}

/// Taller than the theme editor with its parts open.
const TALL: f32 = 40_000.0;

/// The smallest window that the compositor may give.
fn smallest() -> Size {
    window_settings().min_size.expect("the window has a limit")
}

/// The width of the widest word of `says` where `theme` draws it narrowest: a text with
/// less room than this breaks a word. A word ends at anything but a letter or a digit, so
/// that a key or a path may wrap at its dots and slashes.
fn word_room(theme: &Theme, says: &str) -> f32 {
    type Paragraph = <iced::Renderer as Renderer>::Paragraph;
    let width = |word: &str, role| {
        let size = Pixels(theme.typography.role(role).size);
        let text = text::Text {
            content: word,
            bounds: Size::INFINITE,
            size,
            line_height: LineHeight::default(),
            font: convert::font(theme, role),
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: Wrapping::None,
        };
        Paragraph::with_text(text).min_width()
    };
    says.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let narrowest = TypeRole::ALL.into_iter().map(|role| width(word, role));
            narrowest.fold(f32::INFINITY, f32::min)
        })
        .fold(0.0, f32::max)
}

/// The places where `says` breaks between two letters of a word, as `text::secondary` draws
/// it in the room of `drawn`. A part of a key may have underscores.
#[track_caller]
fn broken_words(theme: &Theme, says: &str, drawn: Size) -> Vec<String> {
    type Paragraph = <iced::Renderer as Renderer>::Paragraph;
    let size = Pixels(theme.typography.role(TypeRole::Secondary).size);
    let paragraph = Paragraph::with_text(text::Text {
        content: says,
        bounds: Size::new(drawn.width + SLACK, f32::INFINITY),
        size,
        line_height: LineHeight::default(),
        font: convert::font(theme, TypeRole::Secondary),
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: Wrapping::WordOrGlyph,
    });
    // So that the lines read here are those on the page.
    let height = paragraph.min_bounds().height;
    assert!(
        (height - drawn.height).abs() < SLACK,
        "{says:?} is {height} high here and {} on the page",
        drawn.height
    );
    let line = LineHeight::default().to_absolute(size).0;
    let letter = |c: char| c.is_alphanumeric() || c == '_';
    (1..(height / line).round() as usize)
        .filter_map(|at| {
            let start = Point::new(SLACK, (at as f32 + 0.5) * line);
            let Some(text::Hit::CharOffset(from)) = paragraph.hit_test(start) else {
                panic!("{says:?} has no line {at}");
            };
            let (before, after) = says.split_at(from);
            let inside = before.ends_with(letter) && after.starts_with(letter);
            inside.then(|| format!("{before:?} | {after:?}"))
        })
        .collect()
}

/// Whether `says` shows a dotted key.
fn has_key(says: &str) -> bool {
    let says = says.replace('\u{200b}', "");
    let mut around = says.split('.').collect::<Vec<_>>().into_iter();
    let mut before = around.next().unwrap_or_default();
    around.any(|after| {
        let dotted =
            before.ends_with(char::is_alphabetic) && after.starts_with(char::is_alphabetic);
        before = after;
        dotted
    })
}

/// Something in the window, where it is on the screen.
#[derive(Debug)]
struct Part {
    what: String,
    bounds: Rectangle,
    in_page: bool,
    /// It is in something that scrolls, so it need not be in the window's height.
    scrolls: bool,
    /// It is a text, `what` says which.
    is_text: bool,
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
    fn add(&mut self, what: &str, bounds: Rectangle, is_text: bool) {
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
            is_text,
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
            self.add("the page", bounds, false);
            self.entering = true;
            self.scrolled = translation;
            self.view = bounds;
            self.scrolls = content.height > bounds.height;
        } else {
            self.add("a scrollable", bounds, false);
            self.nesting = true;
        }
    }

    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, _state: &mut dyn Focusable) {
        self.stops += usize::from(self.inside);
        self.add("a control", bounds, false);
    }

    fn text(&mut self, _id: Option<&Id>, bounds: Rectangle, text: &str) {
        if !text.is_empty() {
            self.add(text, bounds, true);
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
    // All of them, so that one run names each.
    let mut cramped = Vec::new();
    for Part {
        what,
        bounds,
        in_page,
        scrolls,
        is_text,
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
        if *is_text {
            let least = word_room(&window.app.theme, what);
            if bounds.width < least - SLACK {
                cramped.push(format!("{what:?} is {} wide, not {least}", bounds.width));
            }
        } else if *in_page && what == "a control" {
            // A squeezed slider or menu has a width too, but not one to use it by.
            let least = window.app.theme.sizes.hit_target_touch;
            if bounds.width < least - SLACK {
                cramped.push(format!("a control at {bounds:?} is not {least} wide"));
            }
        }
        assert!(
            bounds.x >= from - SLACK && bounds.x + bounds.width <= to + SLACK,
            "{name}: {what} at {bounds:?} is not between {from} and {to}"
        );
    }

    assert!(
        cramped.is_empty(),
        "{name}: no room for its words or controls: {cramped:#?}"
    );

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

/// The window with one of the built-in pages, on a new folder.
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

/// The heading of a part, and the button under it that opens it.
type Opened = (fn(&str) -> bool, &'static str);

/// The Appearance page with the editor of a user theme that extends Index. The rows of the
/// editor are closed until asked for: one part of each kind is opened.
fn editor() -> Trial {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("themes")).unwrap();
    let theme = "schema = 2\nid = \"mine\"\nextends = \"index\"\nname = \"Mine\"\n";
    fs::write(dir.path().join("themes/mine.toml"), theme).unwrap();
    fs::write(dir.path().join("theme.toml"), "theme = \"mine\"\n").unwrap();
    let mut trial = built_in_on(dir, "Appearance");
    trial.until("the editor", |trial| trial.shows("Show colors"));
    // As tall as all of it, so that each button can be pressed where it is.
    trial.window.room = Size::new(smallest().width, TALL);
    // The colors of a ground, which hold its opacities, terminal colors, a type role,
    // corners, strokes, the shadows of a ground and a motion.
    let parts: [Opened; 7] = [
        (
            |heading| heading.starts_with("Colors of the ground"),
            "Show colors",
        ),
        (
            |heading| heading.starts_with("Terminal colors"),
            "Show colors",
        ),
        (|heading| heading.ends_with("(clock)"), "Show"),
        (|heading| heading == "Corners", "Show"),
        (|heading| heading == "Strokes", "Show"),
        (
            |heading| heading == "Shadows and outlines of the ground light",
            "Show",
        ),
        (|heading| heading.ends_with("(popover)"), "Show"),
    ];
    for (part, button) in parts {
        trial.window.open_part(part, button);
    }
    let shown = trial.window.layout().parts;
    let count = |what: &str| shown.iter().filter(|part| part.what == what).count();
    assert_eq!((count("Hide colors"), count("Hide")), (2, 5));
    trial
}

#[test]
fn the_theme_editor_fits_the_smallest_window_in_index() {
    // Far more stops than the closed editor has.
    check_page(editor, "Hide colors", 100);
}

/// A key is one long word to the layout, so that it needs a place to break after each dot.
#[test]
fn a_key_in_the_theme_editor_breaks_only_between_its_parts() {
    for theme in index() {
        let mut trial = editor();
        let window = &mut trial.window;
        let changed = AppearanceEvent::Changed(Arc::new(theme.clone()));
        window.send(Message::Appearance(changed));
        window.draw_again();
        let parts = window.layout().parts;
        let keys: Vec<&Part> = parts
            .iter()
            .filter(|part| part.in_page && part.is_text && has_key(&part.what))
            .collect();
        assert!(keys.len() > 100, "only {} keys", keys.len());
        let broken: Vec<String> = keys
            .iter()
            .flat_map(|part| broken_words(&theme, &part.what, part.bounds.size()))
            .collect();
        assert!(broken.is_empty(), "{:?}: {broken:#?}", theme.mode);
    }
}

/// A row puts its control beside its name where there is room for both, and under it where
/// there is not. The window can be resized, and the control with the focus keeps it.
#[test]
fn the_rows_of_the_theme_editor_follow_the_width_of_the_window() {
    let mut trial = editor();
    let window = &mut trial.window;
    // A color, an opacity, a number and a color that has no Reset.
    let rows = ["Background", "Starting up", "Line height", "Shadow color"];
    let beside = |window: &mut Harness, width: f32| {
        window.room = Size::new(width, TALL);
        window.draw_again();
        let parts = window.layout().parts;
        rows.map(|name| {
            let at = parts.iter().position(|part| part.what == name);
            let at = at.expect("the editor has the row");
            let control = parts[at..].iter().find(|part| part.what == "a control");
            let control = control.expect("the row has a control").bounds;
            control.y < parts[at].bounds.y + parts[at].bounds.height
        })
    };
    let wide = 2.0 * smallest().width + window.app.theme.sizes.pane_min_width;
    assert_eq!(beside(window, wide), [true; 4]);
    // The first stop after those outside the page and the first of the page.
    for _ in 0..=OUTSIDE {
        window.press_tab();
    }
    assert!(window.shown().control.is_some());
    assert_eq!(beside(window, smallest().width), [false; 4]);
    assert!(window.shown().control.is_some());
    assert_eq!(beside(window, wide), [true; 4]);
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

/// A page with one long word, in a column as wide as given or as wide as the word.
struct Word(Option<f32>);

impl Page for Word {
    type Message = &'static str;

    fn title(&self) -> &str {
        "Word"
    }

    fn view<'a>(&'a self, _theme: &'a Theme) -> Element<'a, Self::Message> {
        let text = iced::widget::text("Background").wrapping(Wrapping::WordOrGlyph);
        match self.0 {
            Some(width) => container(text).width(width).into(),
            None => text.into(),
        }
    }
}

fn check_word(width: Option<f32>) {
    for theme in index() {
        let page = entry(Word(width));
        let mut window = Harness::with_pages(theme.clone(), vec![page], Log::default());
        check(&mut window, theme);
    }
}

#[test]
fn the_fit_check_passes_a_text_with_room_for_its_word() {
    check_word(None);
}

/// A column this narrow still has a width, and wraps the word one letter or so per line.
#[test]
#[should_panic(expected = "no room for its words or controls")]
fn the_fit_check_fails_a_text_squeezed_narrower_than_its_word() {
    check_word(Some(2.0 * crate::testing::theme().sizes.gap_tight));
}
