//! Taking the keys of a binding from the keyboard: the name that niri has for a key that is
//! pressed, and the widget that takes the next press.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::{Element, Event, Length, Rectangle, Size, Vector, mouse, touch, window};
use midgard_config::niri::{Keys, Modifier};

/// A key press, as iced tells it.
#[derive(Clone, Debug)]
pub struct Press {
    /// The key without what the modifiers make of it, which is also what niri goes by.
    pub key: Key,
    pub physical: Physical,
    pub location: Location,
    pub modifiers: Modifiers,
}

/// What a press says.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// Only a modifier so far.
    Held,
    Keys(Keys),
    /// A key whose name cannot be told.
    Nameless,
}

impl Press {
    /// The keys of a binding that this press runs. The key that `Mod` stands for is written
    /// as `Mod`.
    pub fn said(&self, modifier: Modifier) -> Said {
        let name = match &self.key {
            Key::Named(
                Named::Shift
                | Named::Control
                | Named::Alt
                | Named::Super
                | Named::Meta
                | Named::Hyper
                | Named::AltGraph
                | Named::CapsLock
                | Named::NumLock
                | Named::Fn
                | Named::FnLock,
            ) => return Said::Held,
            Key::Named(named) if self.location == Location::Numpad => numpad(*named),
            Key::Named(named) => name(*named).map(str::to_owned),
            Key::Character(_) => {
                let letter = self.key.to_latin(self.physical);
                letter.and_then(|letter| character(letter, self.location))
            }
            Key::Unidentified => None,
        };
        let Some(name) = name else {
            return Said::Nameless;
        };
        let held = [
            (Modifiers::LOGO, Modifier::Super),
            (Modifiers::CTRL, Modifier::Ctrl),
            (Modifiers::ALT, Modifier::Alt),
            (Modifiers::SHIFT, Modifier::Shift),
        ];
        let held = held
            .into_iter()
            .filter(|(flag, _)| self.modifiers.contains(*flag));
        let held = held.map(|(_, held)| {
            if held == modifier {
                Modifier::Mod.as_str()
            } else {
                held.as_str()
            }
        });
        let parts: Vec<_> = held.chain([name.as_str()]).collect();
        match parts.join("+").parse() {
            Ok(keys) => Said::Keys(keys),
            Err(_) => Said::Nameless,
        }
    }
}

/// The name of the key that types `letter`, as in niri's own default config where it is
/// there.
fn character(letter: char, location: Location) -> Option<String> {
    if location == Location::Numpad {
        let name = match letter {
            '+' => "KP_Add",
            '-' => "KP_Subtract",
            '*' => "KP_Multiply",
            '/' => "KP_Divide",
            '=' => "KP_Equal",
            _ => return None,
        };
        return Some(name.to_owned());
    }
    let name = match letter {
        'a'..='z' | 'A'..='Z' => return Some(letter.to_ascii_uppercase().to_string()),
        '0'..='9' => return Some(letter.to_string()),
        ' ' => "Space",
        '!' => "Exclam",
        '"' => "QuoteDbl",
        '#' => "NumberSign",
        '$' => "Dollar",
        '%' => "Percent",
        '&' => "Ampersand",
        '\'' => "Apostrophe",
        '(' => "ParenLeft",
        ')' => "ParenRight",
        '*' => "Asterisk",
        '+' => "Plus",
        ',' => "Comma",
        '-' => "Minus",
        '.' => "Period",
        '/' => "Slash",
        ':' => "Colon",
        ';' => "Semicolon",
        '<' => "Less",
        '=' => "Equal",
        '>' => "Greater",
        '?' => "Question",
        '@' => "At",
        '[' => "BracketLeft",
        '\\' => "Backslash",
        ']' => "BracketRight",
        '^' => "AsciiCircum",
        '_' => "Underscore",
        '`' => "Grave",
        '{' => "BraceLeft",
        '|' => "Bar",
        '}' => "BraceRight",
        '~' => "AsciiTilde",
        // The letters of Latin-1, whose keys have the number of the letter.
        '\u{a1}'..='\u{ff}' => return Some(format!("U{:04X}", u32::from(letter))),
        _ => return None,
    };
    Some(name.to_owned())
}

/// niri goes by what a key of the number pad does without Num Lock.
fn numpad(named: Named) -> Option<String> {
    let name = match named {
        Named::Enter => "KP_Enter",
        Named::Home => "KP_Home",
        Named::End => "KP_End",
        Named::PageUp => "KP_Page_Up",
        Named::PageDown => "KP_Page_Down",
        Named::ArrowLeft => "KP_Left",
        Named::ArrowRight => "KP_Right",
        Named::ArrowUp => "KP_Up",
        Named::ArrowDown => "KP_Down",
        Named::Insert => "KP_Insert",
        Named::Delete => "KP_Delete",
        _ => return None,
    };
    Some(name.to_owned())
}

/// The name of a key that types nothing. Only where one key is meant: iced has one name for
/// some keys that niri tells apart.
fn name(named: Named) -> Option<&'static str> {
    Some(match named {
        Named::Enter => "Return",
        Named::Tab => "Tab",
        Named::Space => "Space",
        Named::Escape => "Escape",
        Named::Backspace => "BackSpace",
        Named::Delete => "Delete",
        Named::Insert => "Insert",
        Named::Home => "Home",
        Named::End => "End",
        Named::PageUp => "Page_Up",
        Named::PageDown => "Page_Down",
        Named::ArrowLeft => "Left",
        Named::ArrowRight => "Right",
        Named::ArrowUp => "Up",
        Named::ArrowDown => "Down",
        Named::PrintScreen => "Print",
        Named::ScrollLock => "Scroll_Lock",
        Named::Pause => "Pause",
        Named::ContextMenu => "Menu",
        Named::F1 => "F1",
        Named::F2 => "F2",
        Named::F3 => "F3",
        Named::F4 => "F4",
        Named::F5 => "F5",
        Named::F6 => "F6",
        Named::F7 => "F7",
        Named::F8 => "F8",
        Named::F9 => "F9",
        Named::F10 => "F10",
        Named::F11 => "F11",
        Named::F12 => "F12",
        Named::F13 => "F13",
        Named::F14 => "F14",
        Named::F15 => "F15",
        Named::F16 => "F16",
        Named::F17 => "F17",
        Named::F18 => "F18",
        Named::F19 => "F19",
        Named::F20 => "F20",
        Named::F21 => "F21",
        Named::F22 => "F22",
        Named::F23 => "F23",
        Named::F24 => "F24",
        Named::AudioVolumeUp => "XF86AudioRaiseVolume",
        Named::AudioVolumeDown => "XF86AudioLowerVolume",
        Named::AudioVolumeMute => "XF86AudioMute",
        Named::MediaPlay => "XF86AudioPlay",
        Named::MediaPause => "XF86AudioPause",
        Named::MediaStop => "XF86AudioStop",
        Named::MediaTrackNext => "XF86AudioNext",
        Named::MediaTrackPrevious => "XF86AudioPrev",
        Named::BrightnessUp => "XF86MonBrightnessUp",
        Named::BrightnessDown => "XF86MonBrightnessDown",
        Named::LaunchMail => "XF86Mail",
        Named::BrowserHome => "XF86HomePage",
        Named::BrowserSearch => "XF86Search",
        Named::Eject => "XF86Eject",
        _ => return None,
    })
}

/// While `active`, sends the next key press as `on_press` and lets `control` have none.
/// `on_cancel` is sent instead for Escape, for a press of the pointer, when the window loses
/// the keyboard, and for Tab and Shift+Tab, which then also move the focus. So the keyboard
/// always finds a way out.
pub fn capture<'a, M: Clone + 'a>(
    control: impl Into<Element<'a, M>>,
    active: bool,
    on_press: impl Fn(Press) -> M + 'a,
    on_cancel: M,
) -> Element<'a, M> {
    Element::new(Capture {
        control: control.into(),
        active,
        on_press: Box::new(on_press),
        on_cancel,
    })
}

struct Capture<'a, M> {
    control: Element<'a, M>,
    active: bool,
    on_press: Box<dyn Fn(Press) -> M + 'a>,
    on_cancel: M,
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for Capture<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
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
        let control = self.control.as_widget_mut();
        control.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let control = self.control.as_widget_mut();
        control.operate(&mut tree.children[0], layout, renderer, operation);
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
        if self.active {
            match event {
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key,
                    physical_key,
                    location,
                    modifiers,
                    repeat,
                    ..
                }) => {
                    let plain = modifiers.is_empty();
                    match key {
                        // Not taken, so that the window moves the focus.
                        Key::Named(Named::Tab) if plain || *modifiers == Modifiers::SHIFT => {
                            shell.publish(self.on_cancel.clone());
                            return;
                        }
                        Key::Named(Named::Escape) if plain => {
                            shell.publish(self.on_cancel.clone());
                        }
                        // The key that started this can still be down.
                        _ if *repeat => {}
                        _ => shell.publish((self.on_press)(Press {
                            key: key.clone(),
                            physical: *physical_key,
                            location: *location,
                            modifiers: *modifiers,
                        })),
                    }
                    shell.capture_event();
                    return;
                }
                // A press on the control itself is the control's to answer.
                Event::Mouse(mouse::Event::ButtonPressed(_))
                | Event::Touch(touch::Event::FingerPressed { .. })
                    if !cursor.is_over(layout.bounds()) =>
                {
                    shell.publish(self.on_cancel.clone());
                }
                Event::Window(window::Event::Unfocused) => {
                    shell.publish(self.on_cancel.clone());
                }
                _ => {}
            }
        }
        self.control.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let control = self.control.as_widget();
        control.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        let control = self.control.as_widget_mut();
        control.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Code;

    use super::*;

    fn press(key: Key, modifiers: Modifiers) -> Press {
        Press {
            key,
            physical: Physical::Code(Code::KeyC),
            location: Location::Standard,
            modifiers,
        }
    }

    fn said(key: Key, modifiers: Modifiers, modifier: Modifier) -> String {
        match press(key, modifiers).said(modifier) {
            Said::Keys(keys) => keys.to_string(),
            other => panic!("{other:?}"),
        }
    }

    fn letter(text: &str) -> Key {
        Key::Character(text.into())
    }

    #[test]
    fn keys_get_the_names_that_niri_reads() {
        let all = Modifiers::LOGO | Modifiers::SHIFT;
        for (key, expected) in [
            (letter("/"), "Mod+Shift+Slash"),
            (letter("q"), "Mod+Shift+Q"),
            (letter("3"), "Mod+Shift+3"),
            (letter("\u{e9}"), "Mod+Shift+U00E9"),
            // By the place of the key, where the layout has no Latin letters.
            (letter("\u{441}"), "Mod+Shift+C"),
            (Key::Named(Named::Enter), "Mod+Shift+Return"),
            (Key::Named(Named::PageUp), "Mod+Shift+Page_Up"),
            (
                Key::Named(Named::AudioVolumeMute),
                "Mod+Shift+XF86AudioMute",
            ),
        ] {
            assert_eq!(said(key, all, Modifier::Super), expected);
        }
    }

    #[test]
    fn the_key_of_the_mod_key_setting_is_written_as_mod() {
        let all = Modifiers::LOGO | Modifiers::ALT | Modifiers::CTRL;
        for (modifier, expected) in [
            (Modifier::Super, "Mod+Ctrl+Alt+Q"),
            (Modifier::Alt, "Mod+Super+Ctrl+Q"),
            (Modifier::Ctrl, "Mod+Super+Alt+Q"),
            (Modifier::IsoLevel3Shift, "Super+Ctrl+Alt+Q"),
        ] {
            assert_eq!(said(letter("q"), all, modifier), expected);
        }
    }

    #[test]
    fn the_number_pad_has_keys_of_its_own() {
        for (key, expected) in [
            (Key::Named(Named::End), "KP_End"),
            (Key::Named(Named::Enter), "KP_Enter"),
            (letter("+"), "KP_Add"),
        ] {
            let press = Press {
                location: Location::Numpad,
                ..press(key, Modifiers::empty())
            };
            let expected = expected.parse().unwrap();
            assert_eq!(press.said(Modifier::Super), Said::Keys(expected));
        }
    }

    #[test]
    fn a_modifier_alone_is_no_binding_and_a_key_without_a_name_says_so() {
        let said = |key| press(key, Modifiers::LOGO).said(Modifier::Super);
        assert_eq!(said(Key::Named(Named::Super)), Said::Held);
        assert_eq!(said(Key::Named(Named::Shift)), Said::Held);
        assert_eq!(said(Key::Unidentified), Said::Nameless);
        assert_eq!(said(Key::Named(Named::Power)), Said::Nameless);
    }
}
