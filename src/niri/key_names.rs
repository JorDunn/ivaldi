//! Which key names niri knows, and which of them are names of one key, such as `Page_Up`
//! and `Prior`.
//!
//! The names are those of libxkbcommon, and only niri says what it makes of them. So
//! [`KeyNames::learn`] gives `niri validate` small configs that bind the names, on its
//! standard input. That command reads nothing else and reaches no niri that runs. Only its
//! exit code counts, because its words are for people.

#[cfg(test)]
mod tests;

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use iced::futures::channel::oneshot;
use midgard_config::niri::Keys;

/// How long niri may take for one config. It normally takes milliseconds.
const LIMIT: Duration = Duration::from_secs(10);
/// How often it is looked at meanwhile.
const LOOK: Duration = Duration::from_millis(5);

/// Whether niri accepts a config that binds each of these names, or why it did not say.
type Accepts = dyn Fn(&[String]) -> Result<bool, String> + Send + Sync;

/// Whom to ask about names.
#[derive(Clone)]
pub struct Judge(Arc<Accepts>);

impl Judge {
    /// The niri at this path, or on the `PATH`.
    pub fn program(niri: impl Into<PathBuf>) -> Self {
        let niri = niri.into();
        Self::new(move |names| validate(&niri, &config(names), LIMIT))
    }

    /// `accepts` stands in for niri. For tests.
    pub fn new(
        accepts: impl Fn(&[String]) -> Result<bool, String> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(accepts))
    }
}

/// A niri config that binds each name to something harmless. A name holds only letters,
/// digits and `_`; the quotes are for one like `3`.
fn config(names: &[String]) -> String {
    let lines = names
        .iter()
        .map(|name| format!("    \"{name}\" {{ toggle-overview; }}\n"));
    format!("binds {{\n{}}}\n", lines.collect::<String>())
}

/// Whether `niri validate` accepts `config`. It is ended when it takes longer than `limit`.
fn validate(niri: &PathBuf, config: &str, limit: Duration) -> Result<bool, String> {
    let failed = |error| format!("niri validate failed: {error}");
    let mut child = Command::new(niri)
        .args(["validate", "-c", "/dev/stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound => "niri is not installed".to_owned(),
            _ => failed(error),
        })?;
    let input = child.stdin.take();
    let answer = thread::scope(|scope| {
        // Apart, so that a program that does not read cannot hold this up.
        let writer = thread::Builder::new().spawn_scoped(scope, move || {
            // One that ends early has answered.
            input.map(|mut input| input.write_all(config.as_bytes()))
        });
        let end = Instant::now() + limit;
        let answer = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < end => thread::sleep(LOOK),
                Ok(None) => break Err("niri validate did not end in time".to_owned()),
                Err(error) => break Err(failed(error)),
            }
        };
        // Also ends the writer.
        let _ = child.kill();
        let _ = child.wait();
        writer.map_err(failed).and(answer)
    })?;
    match answer.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        // 2 is a mistake in the command line, so another version of niri.
        _ => Err(format!("niri validate failed: {answer}")),
    }
}

/// What is known about the names so far.
#[derive(Debug, Clone, Default)]
pub struct KeyNames {
    /// Each name that was asked about, as keys without modifiers, and the place of its key
    /// in `keys`. `None` where niri does not know the name.
    names: Vec<(Keys, Option<usize>)>,
    /// One name for each key.
    keys: Vec<String>,
}

impl KeyNames {
    /// Whether niri knows the name of the key that is pressed last. `None` before it was
    /// asked.
    pub fn knows(&self, keys: &Keys) -> Option<bool> {
        self.find(keys).map(|key| key.is_some())
    }

    /// The same keys, with the one name for the last of them that all its names share. Two
    /// that are equal after this are one binding for niri.
    pub fn plain(&self, keys: &Keys) -> Keys {
        let Some(Some(key)) = self.find(keys) else {
            return keys.clone();
        };
        renamed(keys, &self.keys[key]).unwrap_or_else(|| keys.clone())
    }

    fn find(&self, keys: &Keys) -> Option<Option<usize>> {
        let name = bare(keys)?;
        let mut names = self.names.iter();
        names.find(|(known, _)| *known == name).map(|(_, key)| *key)
    }

    /// Asks about the names in `keys` that are not known yet. It takes as long as the
    /// programs that it starts, so never call it on the UI thread: see
    /// [`learned`](Self::learned).
    pub fn learn(&mut self, keys: &[Keys], judge: &Judge) -> Result<(), String> {
        let mut new: Vec<Keys> = Vec::new();
        for keys in keys {
            if let Some(name) = bare(keys)
                && self.find(&name).is_none()
                && !new.contains(&name)
            {
                new.push(name);
            }
        }
        // Mostly all of them are keys of their own, which one question tells. Else each half
        // is asked about.
        let mut groups = vec![new];
        while let Some(mut group) = groups.pop() {
            if group.is_empty() {
                continue;
            }
            let names = group.iter().map(|name| name.key().to_owned());
            let names: Vec<_> = self.keys.iter().cloned().chain(names).collect();
            if judge.0(&names)? {
                for name in group {
                    self.names.push((name, Some(self.keys.len())));
                    self.keys.push(names[self.keys.len()].clone());
                }
            } else if let [name] = &group[..] {
                let key = self.place(name.key(), judge)?;
                self.names.push((name.clone(), key));
            } else {
                let second = group.split_off(group.len() / 2);
                groups.extend([second, group]);
            }
        }
        Ok(())
    }

    /// The key that also has this name, for a name that niri does not take beside `keys`.
    fn place(&self, name: &str, judge: &Judge) -> Result<Option<usize>, String> {
        if !judge.0(&[name.to_owned()])? {
            return Ok(None);
        }
        let mut among = 0..self.keys.len();
        while among.len() > 1 {
            let middle = among.start + among.len() / 2;
            let mut half = self.keys[among.start..middle].to_vec();
            half.push(name.to_owned());
            among = if judge.0(&half)? {
                middle..among.end
            } else {
                among.start..middle
            };
        }
        Ok(among.next())
    }

    /// As [`learn`](Self::learn), on a thread of its own.
    pub async fn learned(mut self, keys: Vec<Keys>, judge: Judge) -> Result<Self, String> {
        let (answer, wait) = oneshot::channel();
        thread::Builder::new()
            .name("key-names".to_owned())
            .spawn(move || {
                let learned = self.learn(&keys, &judge);
                let _ = answer.send(learned.map(|()| self));
            })
            .map_err(|error| error.to_string())?;
        wait.await
            .unwrap_or_else(|_| Err("the program made a mistake".to_owned()))
    }
}

/// The last key alone.
fn bare(keys: &Keys) -> Option<Keys> {
    keys.key().parse().ok()
}

fn renamed(keys: &Keys, name: &str) -> Option<Keys> {
    let held = keys.modifiers().iter().map(|held| held.as_str());
    let parts: Vec<_> = held.chain([name]).collect();
    parts.join("+").parse().ok()
}
