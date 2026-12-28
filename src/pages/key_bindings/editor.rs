//! The binding that the user is writing.

use midgard_config::niri::{Action, Arg, Keys};
use toml::Value;

use super::{ACTION, ARGS, Note, Place, arguments};

/// A new binding, or a change to one, until it is saved.
pub struct Editor {
    /// Where it was opened, which is what it changes.
    pub place: Place,
    pub keys: String,
    pub action: String,
    /// The arguments as one line: see [`arguments`].
    pub args: String,
    /// What was there when it was opened: the texts of the action and its arguments, and
    /// the arguments.
    was: (String, String, Vec<Arg>),
    /// The next key press goes into `keys`.
    pub capturing: bool,
    /// The last press was of a key whose name cannot be told.
    pub nameless: bool,
    /// The keys that niri is to be asked about: not those of each letter that is typed.
    pub asked: Option<Keys>,
    /// The user pressed Save, and niri has not answered yet.
    pub saving: bool,
    /// Why it was not saved.
    pub trouble: Option<String>,
    /// What the page says about it.
    pub notes: Vec<Note>,
}

impl Editor {
    /// `entry` is what the table has at `place`, also when that is no binding.
    pub fn new(place: Place, entry: Option<&Value>) -> Self {
        let action = entry.and_then(|entry| entry.get(ACTION)?.as_str());
        let action = action.unwrap_or_default().to_owned();
        let args = entry.and_then(|entry| entry.get(ARGS)?.as_array());
        let args = args.into_iter().flatten().filter_map(|arg| match arg {
            Value::String(text) => Some(Arg::Text(text.clone())),
            Value::Integer(number) => Some(Arg::Number(*number)),
            _ => None,
        });
        let args: Vec<_> = args.collect();
        let text = arguments::write(&action, &args);
        let keys = match &place {
            Place::Add => String::new(),
            Place::Entry(written) => written.clone(),
        };
        Self {
            asked: keys.parse().ok(),
            keys,
            place,
            action: action.clone(),
            args: text.clone(),
            was: (action, text, args),
            capturing: false,
            nameless: false,
            saving: false,
            trouble: None,
            notes: Vec::new(),
        }
    }

    pub fn keys(&self) -> Result<Keys, String> {
        // A space is no part of a name, but easily typed around a `+`.
        let text: String = self.keys.split_whitespace().collect();
        if text.is_empty() {
            return Err("press or type the keys first".to_owned());
        }
        text.parse()
            .map_err(|error: midgard_config::niri::Invalid| error.to_string())
    }

    /// The key in the table for these keys. An entry whose keys are the same keeps its
    /// spelling.
    pub fn written(&self, keys: &Keys) -> String {
        match &self.place {
            Place::Entry(written) if written.parse().as_ref() == Ok(keys) => written.clone(),
            _ => keys.to_string(),
        }
    }

    pub fn action(&self) -> Result<Action, String> {
        let name = self.action.trim();
        if name.is_empty() {
            return Err("choose an action first".to_owned());
        }
        let (was_name, was_text, was_args) = &self.was;
        let args = if (name, &self.args) == (was_name, was_text) {
            was_args.clone()
        } else if arguments::is_action(name) {
            arguments::read(name, &self.args)?
        } else {
            Vec::new()
        };
        Action::new(name, args).map_err(|error| error.to_string())
    }
}
