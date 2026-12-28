//! Which binding niri uses where several are pressed with the same keys: those of the page,
//! and those of the user's own niri config.
//!
//! `docs/NIRI-INCLUDE.md` has the experiments behind this. niri takes the files in order. A
//! binding takes the place of an earlier one with the same keys, where `Mod` is a key of its
//! own. When keys are pressed, `Mod` is the key that the `mod-key` setting names, and the
//! first binding in the list that fits runs.

use ivaldi::niri::key_names::KeyNames;
use ivaldi::niri::{Item, Midgard, Node, Snapshot};
use midgard_config::niri::{Keys, Modifier};

use super::super::niri::elsewhere;
use super::arguments;

/// What niri takes for `Mod` without a `mod-key` setting. niri in a window has another one,
/// which this does not follow: the desktop's own niri is meant.
const MOD: Modifier = Modifier::Super;

/// A binding of the user's own.
#[derive(Clone, Debug, PartialEq)]
pub struct Theirs {
    pub keys: Keys,
    /// The keys as they are written there.
    written: String,
    /// What it does, and where it is when that is not the main file.
    does: String,
}

impl std::fmt::Display for Theirs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.written, self.does)
    }
}

/// Everything in the user's niri config that has to do with key bindings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    /// `None` where the bindings of the page are.
    bindings: Vec<Option<Theirs>>,
    modifier: Option<Modifier>,
}

/// What becomes of a binding of the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// It runs, and nothing else is bound to these keys.
    Alone,
    /// It runs, and this one of the user's would without it.
    TakesOver(Theirs),
    /// This one of the user's runs.
    Beaten(Theirs),
    /// The binding at this place of the page's runs.
    Behind(usize),
}

impl Config {
    pub fn read(found: &Snapshot) -> Self {
        let mut config = Self::default();
        for item in found.items.iter().flatten() {
            match item {
                Item::Include(Midgard::Main) => config.bindings.push(None),
                Item::Include(Midgard::Outputs) => {}
                Item::Node(node) if node.name == "binds" => {
                    let bindings = node.children.iter();
                    let bindings = bindings.filter_map(|binding| theirs(found, binding));
                    config.bindings.extend(bindings.map(Some));
                }
                Item::Node(node) if node.name == "input" => {
                    let keys = node.children.iter().filter(|child| child.name == "mod-key");
                    let mut named = keys.filter_map(|key| modifier(key.arguments.first()?));
                    // The later one wins.
                    config.modifier = named.next_back().or(config.modifier);
                }
                Item::Node(_) => {}
            }
        }
        config
    }

    /// The key that `Mod` stands for.
    pub fn modifier(&self) -> Modifier {
        self.modifier.unwrap_or(MOD)
    }

    /// The keys of all bindings of the user's.
    pub fn keys(&self) -> impl Iterator<Item = &Keys> {
        self.bindings.iter().flatten().map(|theirs| &theirs.keys)
    }

    /// The keys that are pressed for a binding, in one spelling.
    pub fn pressed(&self, names: &KeyNames, keys: &Keys) -> Keys {
        names.plain(keys).with_mod(self.modifier())
    }

    /// What becomes of each binding in `mine`, the keys of the page's in their order.
    pub fn outcomes(&self, names: &KeyNames, mine: &[Keys]) -> Vec<Outcome> {
        let all = self.merged(names, mine);
        let theirs = self.merged(names, &[]);
        let pressed = mine.iter().map(|keys| self.pressed(names, keys));
        pressed
            .enumerate()
            .map(|(at, pressed)| {
                let first = |all: &[Bound]| {
                    let mut all = all.iter();
                    all.find(|bound| bound.pressed == pressed)
                        .map(|bound| bound.whose.clone())
                };
                match (first(&all), first(&theirs)) {
                    (Some(Whose::User(theirs)), _) => Outcome::Beaten(theirs),
                    (Some(Whose::Page(other)), _) if other != at => Outcome::Behind(other),
                    (_, Some(Whose::User(theirs))) => Outcome::TakesOver(theirs),
                    _ => Outcome::Alone,
                }
            })
            .collect()
    }

    /// The user's binding that runs for these keys when the page has none.
    pub fn without(&self, names: &KeyNames, keys: &Keys) -> Option<Theirs> {
        let pressed = self.pressed(names, keys);
        let mut all = self.merged(names, &[]).into_iter();
        let bound = all.find(|bound| bound.pressed == pressed)?;
        match bound.whose {
            Whose::User(theirs) => Some(theirs),
            Whose::Page(_) => None,
        }
    }

    /// niri's list of bindings.
    fn merged(&self, names: &KeyNames, mine: &[Keys]) -> Vec<Bound> {
        let mut page: Vec<Bound> = Vec::new();
        for (at, keys) in mine.iter().enumerate() {
            let bound = self.bound(names, keys, Whose::Page(at));
            // Of two that niri takes for one, the session app leaves the later one out.
            if page.iter().all(|other| other.plain != bound.plain) {
                page.push(bound);
            }
        }
        let mut all: Vec<Bound> = Vec::new();
        let mut add = |new: Bound| {
            all.retain(|bound| bound.plain != new.plain);
            all.push(new);
        };
        for binding in &self.bindings {
            match binding {
                Some(theirs) => add(self.bound(names, &theirs.keys, Whose::User(theirs.clone()))),
                None => page.iter().cloned().for_each(&mut add),
            }
        }
        // Without a line that includes them, they are where the line belongs: at the end.
        if !self.bindings.contains(&None) {
            page.into_iter().for_each(add);
        }
        all
    }

    fn bound(&self, names: &KeyNames, keys: &Keys, whose: Whose) -> Bound {
        Bound {
            plain: names.plain(keys),
            pressed: self.pressed(names, keys),
            whose,
        }
    }
}

#[derive(Clone)]
struct Bound {
    /// The keys as niri compares two bindings when it reads them.
    plain: Keys,
    /// The keys as niri compares them with the ones that are pressed.
    pressed: Keys,
    whose: Whose,
}

#[derive(Clone)]
enum Whose {
    User(Theirs),
    Page(usize),
}

fn theirs(found: &Snapshot, node: &Node) -> Option<Theirs> {
    let keys = node.name.parse().ok()?;
    let does = match node.children.first() {
        Some(action) => {
            let args = action.arguments.iter().map(|arg| arg.as_str().into());
            let args: Vec<_> = args.collect();
            arguments::line(&action.name, &arguments::write(&action.name, &args))
        }
        None => "nothing".to_owned(),
    };
    Some(Theirs {
        keys,
        written: node.name.clone(),
        does: format!("{does}{}", elsewhere(found, node)),
    })
}

/// The modifier that `mod-key` names, which has the names of one in the keys of a binding.
fn modifier(name: &str) -> Option<Modifier> {
    let keys: Keys = format!("{name}+a").parse().ok()?;
    let mut held = keys.modifiers().iter().copied();
    let only = held.next().filter(|held| *held != Modifier::Mod)?;
    held.next().is_none().then_some(only)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ivaldi::niri::key_names::Judge;
    use ivaldi::niri::{self, Places};

    use super::*;

    const LINE: &str = "include optional=true \"midgard.kdl\"\n";

    fn keys(text: &str) -> Keys {
        text.parse().unwrap()
    }

    /// The config `niri`, which can include `more.kdl` with `more` in it.
    fn config(niri: &str, more: &str) -> Config {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("config/niri");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("config.kdl"), niri).unwrap();
        fs::write(folder.join("more.kdl"), more).unwrap();
        let found = niri::read(&Places::in_dir(dir.path()));
        assert!(found.items.is_ok(), "{:?}", found.items);
        Config::read(&found)
    }

    /// Whether the one binding of the page runs, and which one of the user's is named.
    fn outcome(config: &Config, mine: &str) -> (bool, Option<String>) {
        let mut all = config.outcomes(&KeyNames::default(), &[keys(mine)]);
        match all.remove(0) {
            Outcome::Alone => (true, None),
            Outcome::TakesOver(theirs) => (true, Some(theirs.to_string())),
            Outcome::Beaten(theirs) => (false, Some(theirs.to_string())),
            Outcome::Behind(_) => panic!("there is no other"),
        }
    }

    fn named(name: &str) -> Option<String> {
        Some(name.to_owned())
    }

    const Q: &str = "Mod+Q (close-window)";

    #[test]
    fn the_same_spelling_takes_over_and_another_one_of_the_same_keys_does_not() {
        let theirs = "binds { Mod+Q { close-window; }; Super+T { spawn \"a b\" \"c\"; }; }\n";
        // Also while the line is missing.
        for line in [LINE, ""] {
            let config = config(&format!("{theirs}{line}"), "");
            for (mine, expected) in [
                ("Mod+Q", (true, named(Q))),
                ("mod+q", (true, named(Q))),
                ("Super+Q", (false, named(Q))),
                ("Mod+T", (false, named("Super+T (spawn \"a b\" c)"))),
                ("Win+t", (true, named("Super+T (spawn \"a b\" c)"))),
                ("Mod+Shift+Q", (true, None)),
                ("Alt+Q", (true, None)),
            ] {
                assert_eq!(outcome(&config, mine), expected, "{mine}");
            }
        }
    }

    #[test]
    fn what_comes_after_the_line_wins_only_in_the_same_spelling() {
        let config = config(
            &format!("{LINE}binds {{ Mod+Q {{ close-window; }}; }}\n"),
            "",
        );
        assert_eq!(outcome(&config, "Mod+Q"), (false, named(Q)));
        assert_eq!(outcome(&config, "Super+Q"), (true, named(Q)));
    }

    #[test]
    fn the_first_of_two_spellings_of_the_users_is_in_charge_once_the_other_is_replaced() {
        let theirs = "binds { Mod+Q { close-window; }; Super+Q { quit; }; }\n";
        let config = config(&format!("{theirs}{LINE}"), "");
        // niri takes the place of `Mod+Q` with one at the end, so `Super+Q` is now first.
        assert_eq!(outcome(&config, "Mod+Q"), (false, named("Super+Q (quit)")));
        // The first one stays.
        assert_eq!(outcome(&config, "Super+Q"), (false, named(Q)));
    }

    #[test]
    fn the_last_mod_key_says_what_mod_is() {
        let binds = "binds { Alt+Q { quit; }; Super+W { quit; }; }\n";
        for (input, more, modifier) in [
            ("", "", Modifier::Super),
            ("input { mod-key \"Alt\"; }\n", "", Modifier::Alt),
            ("input { mod-key \"win\"; }\n", "", Modifier::Super),
            (
                "input { mod-key \"Mod5\"; }\n",
                "",
                Modifier::IsoLevel3Shift,
            ),
            ("input { mod-key \"Mod\"; }\n", "", Modifier::Super),
            ("input { mod-key-nested \"Alt\"; }\n", "", Modifier::Super),
            (
                "input { mod-key \"Ctrl\"; }\ninclude \"more.kdl\"\n",
                "input { mod-key \"Alt\"; }\n",
                Modifier::Alt,
            ),
            (
                "input { mod-key \"Alt\"; }\ninclude \"more.kdl\"\n",
                "input { touchpad { tap; }; }\n",
                Modifier::Alt,
            ),
        ] {
            let config = config(&format!("{input}{binds}{LINE}"), more);
            assert_eq!(config.modifier(), modifier, "{input}{more}");
            let beaten = |mine| !outcome(&config, mine).0;
            assert_eq!(beaten("Mod+Q"), modifier == Modifier::Alt, "{input}{more}");
            assert_eq!(beaten("Mod+W"), modifier == Modifier::Super);
        }
    }

    #[test]
    fn a_binding_in_an_included_file_says_which_one() {
        let config = config(
            &format!("include \"more.kdl\"\n{LINE}"),
            "binds { Mod+Q { close-window; }; }\n",
        );
        let expected = named("Mod+Q (close-window (in more.kdl))");
        assert_eq!(outcome(&config, "Mod+Q"), (true, expected));
    }

    #[test]
    fn two_names_of_one_key_are_the_same_keys() {
        let judge = Judge::new(|names| {
            Ok(!(names.contains(&"Prior".to_owned()) && names.contains(&"Page_Up".to_owned())))
        });
        let mut names = KeyNames::default();
        let config = config(&format!("binds {{ Mod+Prior {{ quit; }}; }}\n{LINE}"), "");
        let mine = [keys("Mod+Page_Up"), keys("Super+Page_Up")];
        assert_eq!(config.outcomes(&names, &mine[..1]), [Outcome::Alone]);
        let all: Vec<_> = config.keys().chain(&mine).cloned().collect();
        names.learn(&all, &judge).unwrap();
        let [first] = &config.outcomes(&names, &mine[..1])[..] else {
            panic!();
        };
        assert!(matches!(first, Outcome::TakesOver(_)), "{first:?}");
        let [first] = &config.outcomes(&names, &mine[1..])[..] else {
            panic!();
        };
        assert!(matches!(first, Outcome::Beaten(_)), "{first:?}");
    }

    #[test]
    fn of_two_of_the_page_the_first_runs() {
        let mine = [keys("Mod+Q"), keys("Super+Q"), keys("Mod+W")];
        assert_eq!(
            Config::default().outcomes(&KeyNames::default(), &mine),
            [Outcome::Alone, Outcome::Behind(0), Outcome::Alone]
        );
    }

    #[test]
    fn without_the_page_the_first_of_the_users_runs() {
        let config = config(
            &format!("binds {{ Super+Q {{ quit; }}; Mod+Q {{ close-window; }}; }}\n{LINE}"),
            "",
        );
        let names = KeyNames::default();
        let without = |text: &str| Some(config.without(&names, &keys(text))?.to_string());
        assert_eq!(without("Mod+Q"), named("Super+Q (quit)"));
        assert_eq!(without("Mod+W"), None);
    }
}
