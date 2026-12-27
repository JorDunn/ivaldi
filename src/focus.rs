//! Keyboard focus: [`focusable`] gives it to controls that iced gives none, such as
//! buttons, and [`scroll_into_view`] keeps the control that has it on screen.

use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
use iced::advanced::widget::operation::{Focusable, Outcome, Scrollable};
use iced::advanced::widget::{Id, Operation, Tree, operate, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::container;
use iced::{Border, Element, Event, Length, Rectangle, Size, Task, Vector, mouse, touch};
use midgard::{Chrome, Theme, style};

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
    })
    .discard()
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
        let (Some((view, scrolled)), Some(control)) = (self.view, self.control) else {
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
