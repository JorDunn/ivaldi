//! How the editor's rows make room for their words in a narrow window: the control goes
//! under them. Each widget keeps its parts in the same places at every width, so the
//! control with the focus keeps it when the window is resized.
//!
//! [`color_row`] is a row with its own words and Reset. [`make_room`] is for the control of
//! a libmidgard settings row. That row gives a control that takes the width it is given half
//! of the row, however narrow that is, and leaves another beside words that have only a
//! third of it. It cannot be told otherwise:
//! <https://github.com/MidgardDesktop/libmidgard/issues/343>. The gap and the third here
//! are copies of the library's, to be checked when its tag changes.

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};
use midgard::Theme;

/// The words of a color, its control and its Reset, on one line while there is room for
/// the words, and else with the control and Reset on a line under them.
pub fn color_row<'a, M: 'a>(
    theme: &Theme,
    words: impl Into<Element<'a, M>>,
    control: impl Into<Element<'a, M>>,
    reset: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    Element::new(Parts {
        parts: vec![words.into(), control.into(), reset.into()],
        arrange: Arrange::Color {
            gap: theme.sizes.pill_gap,
            under: theme.sizes.gap_tight,
            // A slider with its value can still be set in this much.
            least: theme.sizes.tab_min_width,
        },
    })
}

/// The control of a settings row, so that the row puts it under its words when there is no
/// room beside them. One that takes the width it is given gets half of the row, as the row
/// would give it, while that half is as wide as the narrowest pane, and else all of it. One
/// with a width of its own stays beside words that keep the width of the narrowest tab.
pub fn make_room<'a, M: 'a>(theme: &Theme, control: Element<'a, M>) -> Element<'a, M> {
    let fills = control.as_widget().size().width.is_fill();
    // What the settings row leaves between its words and its control.
    let gap = theme.sizes.island_gap;
    let arrange = if fills {
        Arrange::Half {
            gap,
            least: theme.sizes.pane_min_width,
        }
    } else {
        Arrange::Own {
            gap,
            least: theme.sizes.tab_min_width,
        }
    };
    Element::new(Parts {
        parts: vec![control],
        arrange,
    })
}

#[derive(Clone, Copy)]
enum Arrange {
    Color { gap: f32, under: f32, least: f32 },
    Half { gap: f32, least: f32 },
    Own { gap: f32, least: f32 },
}

struct Parts<'a, M> {
    parts: Vec<Element<'a, M>>,
    arrange: Arrange,
}

impl<M> Parts<'_, M> {
    fn lay_out(
        &mut self,
        part: usize,
        width: f32,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits =
            layout::Limits::new(Size::ZERO, Size::new(width.max(0.0), limits.max().height));
        self.parts[part]
            .as_widget_mut()
            .layout(&mut tree.children[part], renderer, &limits)
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Parts<'_, M> {
    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.parts);
    }

    fn size(&self) -> Size<Length> {
        let width = match self.arrange {
            Arrange::Color { .. } => Length::Fill,
            // So that the settings row offers all of its width.
            Arrange::Half { .. } | Arrange::Own { .. } => Length::Shrink,
        };
        Size::new(width, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let width = limits.max().width;
        let (gap, under, least) = match self.arrange {
            Arrange::Half { gap, least } => {
                let half = (width - gap) / 2.0;
                let given = if half >= least { half } else { width };
                let control = self.lay_out(0, given, tree, renderer, limits);
                return layout::Node::with_children(control.size(), vec![control]);
            }
            Arrange::Own { gap, least } => {
                let control = self.lay_out(0, width, tree, renderer, limits);
                let size = control.size();
                // As wide as the row, so that the row puts it under its words.
                let taken = if width - gap - size.width < least {
                    width
                } else {
                    size.width
                };
                let size = Size::new(taken, size.height);
                return layout::Node::with_children(size, vec![control]);
            }
            Arrange::Color { gap, under, least } => (gap, under, least),
        };

        let reset = self.lay_out(2, width, tree, renderer, limits);
        let rest = width - reset.size().width - 2.0 * gap;
        let fills = self.parts[1].as_widget().size().width.is_fill();
        // The room for the words, and the control where it goes beside them. A control
        // that fills shares what is left with them.
        let beside = if fills {
            let share = rest / 2.0;
            (share >= least).then(|| (share, self.lay_out(1, share, tree, renderer, limits)))
        } else {
            let control = self.lay_out(1, width, tree, renderer, limits);
            let words = rest - control.size().width;
            // As libmidgard's settings row decides it.
            (words >= width / 3.0).then_some((words, control))
        };

        if let Some((room, control)) = beside {
            let words = self.lay_out(0, room, tree, renderer, limits);
            let parts = [&words, &control, &reset];
            let height = parts.map(|part| part.size().height);
            let height = height.into_iter().fold(0.0, f32::max);
            let at = |part: layout::Node, x: f32| {
                let y = (height - part.size().height) / 2.0;
                part.move_to(Point::new(x, y))
            };
            let reset_x = width - reset.size().width;
            let parts = vec![at(words, 0.0), at(control, room + gap), at(reset, reset_x)];
            return layout::Node::with_children(Size::new(width, height), parts);
        }

        let words = self.lay_out(0, width, tree, renderer, limits);
        let after = reset.size().width + gap;
        let given = if fills { width - after } else { width };
        let control = self.lay_out(1, given, tree, renderer, limits);
        let top = words.size().height + under;
        let (control_size, reset_size) = (control.size(), reset.size());
        let (control_at, reset_at, height) = if control_size.width + after <= width {
            let line = control_size.height.max(reset_size.height);
            (
                Point::new(0.0, top + (line - control_size.height) / 2.0),
                Point::new(
                    control_size.width + gap,
                    top + (line - reset_size.height) / 2.0,
                ),
                top + line,
            )
        } else {
            let second = top + control_size.height + gap;
            (
                Point::new(0.0, top),
                Point::new(0.0, second),
                second + reset_size.height,
            )
        };
        let parts = vec![words, control.move_to(control_at), reset.move_to(reset_at)];
        layout::Node::with_children(Size::new(width, height), parts)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            let parts = self.parts.iter_mut().zip(&mut tree.children);
            for ((part, tree), layout) in parts.zip(layout.children()) {
                part.as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            }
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
        let parts = self.parts.iter_mut().zip(&mut tree.children);
        for ((part, tree), layout) in parts.zip(layout.children()) {
            part.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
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
        let parts = self.parts.iter().zip(&tree.children);
        parts
            .zip(layout.children())
            .map(|((part, tree), layout)| {
                part.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        let parts = self.parts.iter().zip(&tree.children);
        for ((part, tree), layout) in parts.zip(layout.children()) {
            part.as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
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
        overlay::from_children(
            &mut self.parts,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
