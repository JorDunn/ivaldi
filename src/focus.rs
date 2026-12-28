//! Keyboard focus: [`focusable`] gives it to controls that iced gives none, such as
//! buttons, [`scroll_into_view`] keeps the control that has it on screen, [`focus_in`]
//! gives it to a control that a page names, [`on_leave`] tells when a field loses it, and
//! [`on_vanish`] and [`restore`] bring it back when the control that had it went away.

use std::hash::{DefaultHasher, Hash, Hasher};

use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
use iced::advanced::widget::operation::{Focusable, Outcome, Scrollable};
use iced::advanced::widget::{Id, Operation, Tree, operate, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::container;
use iced::{Border, Element, Event, Length, Rectangle, Size, Task, Vector, mouse, touch};
use midgard::{Chrome, Theme, style};

/// The widget id of the scrollable that holds the open page.
pub const PAGE: &str = "page";

/// Makes a control one stop in the order of the Tab key. While it has the focus it shows
/// the theme's ring, and Enter or Space sends `on_press`, which should be the message
/// that a click on the control sends.
///
/// For a control with the corners of a button (`radius.control`). Do not wrap a widget
/// that takes the focus itself, such as a text field, a pick list or a sidebar list.
///
/// The space of the ring is always reserved, so the focus moves nothing.
pub fn focusable<'a, M: Clone + 'a>(
    theme: &Theme,
    chrome: Chrome,
    on_press: M,
    control: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    // Zero in a theme that draws the ring inside the control.
    let reserved = style::container::focus_frame_padding(theme);
    Element::new(Stop {
        control: container(control).padding(reserved).into(),
        ring: style::focus_border(theme, chrome, theme.geometry.radius.control + reserved),
        on_press,
    })
}

/// Scrolls the scrollable with the id `page` down or up until the control in it that has
/// the focus is in view. A control that does not fit shows its top. Nothing moves when
/// the control is already in view, or when the focus is not in that scrollable.
pub fn scroll_into_view<M: Send + 'static>(page: &'static str) -> Task<M> {
    operate(Find {
        page: page.into(),
        entering: false,
        place: Place::default(),
        view: None,
        control: None,
        note: None,
        noted: None,
    })
    .discard()
}

/// As [`scroll_into_view`], for the container with the id `note`, such as a message under a
/// control. It scrolls no further than it must, so a control next to it stays in view.
pub fn reveal<M: Send + 'static>(note: impl Into<Id>) -> Task<M> {
    let note = note.into();
    let find = move || {
        operate(Find {
            page: PAGE.into(),
            entering: false,
            place: Place::default(),
            view: None,
            control: None,
            note: Some(note.clone()),
            noted: None,
        })
        .discard()
    };
    // Twice: libmidgard's `keep_focus_in_view` may scroll during the first pass, after
    // that pass has read how far the page is scrolled.
    find().chain(find())
}

/// Gives the focus to the first control in the container with the id `target`, and scrolls
/// the page to it. For a change that takes the control with the focus away or moves it.
pub fn focus_in<M: Send + 'static>(target: impl Into<Id>) -> Task<M> {
    operate(FocusIn::new(target.into()))
        .discard()
        .chain(scroll_into_view(PAGE))
}

/// As [`focus_in`], but only when no control in the window has the focus.
pub fn restore<M: Send + 'static>(target: impl Into<Id>) -> Task<M> {
    operate(Restore {
        target: target.into(),
        focused: false,
    })
    .discard()
    .chain(scroll_into_view(PAGE))
}

struct Restore {
    target: Id,
    focused: bool,
}

impl Operation for Restore {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        self.focused |= state.is_focused();
    }

    fn finish(&self) -> Outcome<()> {
        if self.focused {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(FocusIn::new(self.target.clone())))
    }
}

struct FocusIn {
    target: Id,
    /// The container that was just met is the target, so its content comes next.
    entering: bool,
    inside: bool,
    given: bool,
}

impl FocusIn {
    fn new(target: Id) -> Self {
        Self {
            target,
            entering: false,
            inside: false,
            given: false,
        }
    }
}

impl Operation for FocusIn {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let outer = self.inside;
        self.inside |= std::mem::take(&mut self.entering);
        operate(self);
        self.inside = outer;
    }

    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        self.entering = id == Some(&self.target);
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if self.inside && !self.given {
            self.given = true;
            state.focus();
        } else {
            state.unfocus();
        }
    }
}

/// Sends `message` when the focus leaves `field`, a text field, however it goes: with the
/// keyboard, with a press elsewhere, or because the app moves it. iced's text field has no
/// message for that.
///
/// It says nothing when the field itself goes away.
pub fn on_leave<'a, M: Clone + 'a>(field: impl Into<Element<'a, M>>, message: M) -> Element<'a, M> {
    Element::new(Leave {
        field: field.into(),
        message,
        always: true,
    })
}

/// Sends `message` when the control in `controls` that had the focus went away, or other
/// controls came or went and it lost the focus by that. Answer with [`restore`], which does
/// nothing when another control has the focus.
///
/// It says nothing when the focus only moves on, as with the Tab key.
pub fn on_vanish<'a, M: Clone + 'a>(
    controls: impl Into<Element<'a, M>>,
    message: M,
) -> Element<'a, M> {
    Element::new(Leave {
        field: controls.into(),
        message,
        always: false,
    })
}

struct Leave<'a, M> {
    field: Element<'a, M>,
    message: M,
    /// Also when the field itself lets the focus go, for a key or a press.
    always: bool,
}

/// What was in the field after the last event.
#[derive(Default)]
struct Had(Content);

/// Finds out whether a control has the focus, and which controls there are.
#[derive(Default)]
struct Content {
    focused: bool,
    /// Of the controls and the containers with an id, in their order. Two equal values are
    /// the same controls at the same places.
    shape: DefaultHasher,
}

impl Content {
    fn same_shape(&self, other: &Self) -> bool {
        self.shape.finish() == other.shape.finish()
    }
}

impl Operation for Content {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        if let Some(id) = id {
            id.hash(&mut self.shape);
        }
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        self.focused |= state.is_focused();
        "control".hash(&mut self.shape);
    }
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for Leave<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Had>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Had::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.field)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.field));
    }

    fn size(&self) -> Size<Length> {
        self.field.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let field = self.field.as_widget_mut();
        field.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let field = self.field.as_widget_mut();
        field.operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let field = self.field.as_widget_mut();
        let child = &mut tree.children[0];
        let Had(had) = tree.state.downcast_mut::<Had>();
        if !self.always && had.focused {
            // The view may be a new one since the last event.
            let mut has = Content::default();
            field.operate(child, layout, renderer, &mut has);
            if !has.focused && !has.same_shape(had) {
                shell.publish(self.message.clone());
            }
        }
        field.update(
            child, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        // An operation, such as that of the Tab key, cannot send a message. The window is
        // drawn again after it, and that is an event too.
        let mut has = Content::default();
        field.operate(child, layout, renderer, &mut has);
        if self.always && had.focused && !has.focused {
            shell.publish(self.message.clone());
        }
        *had = has;
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let field = self.field.as_widget();
        field.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let field = self.field.as_widget();
        field.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let field = self.field.as_widget_mut();
        field.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// Finds the focused control in the page, then scrolls to it.
struct Find {
    page: Id,
    /// The scrollable that was just met is the page, so its content comes next.
    entering: bool,
    /// Where the operation is now.
    place: Place,
    /// The visible part of the page, and how far the page is scrolled.
    view: Option<(Rectangle, Vector)>,
    /// The focused control, where the layout has it: not moved by the page's scrolling.
    control: Option<Rectangle>,
    /// A container to bring into view instead, and where that is.
    note: Option<Id>,
    noted: Option<Rectangle>,
}

#[derive(Clone, Copy, Default)]
struct Place {
    in_page: bool,
    /// Inside a scrollable of the page's own, such as a list: where it is. It scrolls
    /// to its own entry, so the page brings the whole of it into view.
    list: Option<Rectangle>,
}

impl Operation for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let outer = self.place;
        self.place.in_page |= std::mem::take(&mut self.entering);
        operate(self);
        self.place = outer;
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if self.place.in_page && id.is_some() && id == self.note.as_ref() {
            self.noted = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.page) {
            self.entering = true;
            self.view = Some((bounds, translation));
        } else if self.place.in_page {
            // The outermost one is where the layout says, whatever is inside it.
            self.place.list.get_or_insert(bounds);
        }
    }

    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if self.place.in_page && state.is_focused() {
            self.control = Some(self.place.list.unwrap_or(bounds));
        }
    }

    fn finish(&self) -> Outcome<()> {
        let Some((view, scrolled)) = self.view else {
            return Outcome::None;
        };
        let target = match self.note {
            Some(_) => self.noted,
            None => self.control,
        };
        let Some(control) = target else {
            return Outcome::None;
        };
        let top = control.y - view.y;
        let bottom = top + control.height;
        // Rounded outwards, because iced draws the page at a whole offset.
        let offset = if top < scrolled.y {
            top.floor()
        } else if bottom > scrolled.y + view.height {
            (bottom - view.height).ceil().min(top.floor())
        } else {
            return Outcome::None;
        };
        let offset = AbsoluteOffset {
            x: None,
            y: Some(offset),
        };
        Outcome::Chain(Box::new(scroll_to(self.page.clone(), offset)))
    }
}

struct Stop<'a, M> {
    control: Element<'a, M>,
    ring: Border,
    on_press: M,
}

#[derive(Default)]
struct Focus(bool);

impl Focusable for Focus {
    fn is_focused(&self) -> bool {
        self.0
    }

    fn focus(&mut self) {
        self.0 = true;
    }

    fn unfocus(&mut self) {
        self.0 = false;
    }
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for Stop<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Focus>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Focus::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.control)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.control));
    }

    fn size(&self) -> Size<Length> {
        self.control.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let control = self
            .control
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(control.size(), vec![control])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.focusable(None, layout.bounds(), tree.state.downcast_mut::<Focus>());
        operation.traverse(&mut |operation| {
            self.control.as_widget_mut().operate(
                &mut tree.children[0],
                layout.child(0),
                renderer,
                operation,
            );
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.control.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.child(0),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        let focus = tree.state.downcast_mut::<Focus>();
        if !focus.0 {
            return;
        }
        match event {
            // The pointer takes over, wherever it presses.
            Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                focus.unfocus();
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Enter | Named::Space),
                modifiers,
                repeat,
                ..
            }) if modifiers.is_empty() && !shell.is_event_captured() => {
                // A key held down presses once.
                if !repeat {
                    shell.publish(self.on_press.clone());
                }
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.control.as_widget().mouse_interaction(
            &tree.children[0],
            layout.child(0),
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.control.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.child(0),
            cursor,
            viewport,
        );
        if tree.state.downcast_ref::<Focus>().0 {
            // A layer of its own, or an icon in the control could cover the ring.
            renderer.with_layer(*viewport, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: layout.bounds(),
                        border: self.ring,
                        ..renderer::Quad::default()
                    },
                    iced::Color::TRANSPARENT,
                );
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.control.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.child(0),
            renderer,
            viewport,
            translation,
        )
    }
}
