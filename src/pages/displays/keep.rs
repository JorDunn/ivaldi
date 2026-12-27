//! The Keep button, which knows what it was pressed for.
//!
//! A press of the mouse takes the focus from a field, and that saves what was typed in it. So
//! by the time the button is let go, there can be a change that the user did not see. iced
//! sends the message then, from a view that already counts that change. This keeps the count
//! from the press.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, renderer};
use iced::{Element, Event, Length, Rectangle, Size, mouse, touch};

use super::Message;

/// `button` sends [`Message::Keep`]. When it was pressed with the pointer, that is for the
/// changes up to the press: `changes` is how many there are in this view.
pub fn keep<'a>(button: Element<'a, Message>, changes: u64) -> Element<'a, Message> {
    Element::new(Keep { button, changes })
}

struct Keep<'a> {
    button: Element<'a, Message>,
    changes: u64,
}

/// How many changes there were at the last press.
#[derive(Default)]
struct Pressed(Option<u64>);

impl Widget<Message, iced::Theme, iced::Renderer> for Keep<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Pressed>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Pressed::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.button)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.button));
    }

    fn size(&self) -> Size<Length> {
        self.button.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let button = self.button.as_widget_mut();
        button.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let button = self.button.as_widget_mut();
        button.operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Pressed(pressed) = tree.state.downcast_mut::<Pressed>();
        let changes = match event {
            Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                *pressed = Some(self.changes);
                self.changes
            }
            Event::Mouse(_) | Event::Touch(_) => pressed.unwrap_or(self.changes),
            // A key is pressed and answered at once.
            _ => self.changes,
        };
        let mut messages = Vec::new();
        let mut inner = Shell::new(&mut messages);
        let button = self.button.as_widget_mut();
        let child = &mut tree.children[0];
        button.update(
            child, event, layout, cursor, renderer, clipboard, &mut inner, viewport,
        );
        shell.merge(inner, |message| match message {
            Message::Keep(_) => Message::Keep(changes),
            other => other,
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let button = self.button.as_widget();
        button.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        let button = self.button.as_widget();
        let child = &tree.children[0];
        button.draw(child, renderer, theme, style, layout, cursor, viewport);
    }
}
