//! What the tests of the program share.

use midgard::Theme;
use midgard::theme::Mode;

/// The theme that a test draws in: Index, the one that matters most. A test that needs
/// another theme or mode says so in its name or in a comment.
pub fn theme() -> Theme {
    Theme::index(Mode::Dark)
}
