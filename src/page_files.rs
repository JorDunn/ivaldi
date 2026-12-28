//! Finds and reads the page files that apps install.
//!
//! `docs/PAGE-FORMAT.md`, "Where page files are found", has the rules. This reads files, so
//! call it off the UI thread.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::page::{self, MAX_SIZE, Page, Problem};

/// What the folders hold.
#[derive(Debug, Default)]
pub struct Found {
    /// The pages that load, by title.
    pub pages: Vec<Page>,
    /// The files that do not, by name, and the folders that cannot be read.
    pub broken: Vec<Broken>,
}

/// A page file that does not load, and why.
#[derive(Debug)]
pub struct Broken {
    pub path: PathBuf,
    /// At least one.
    pub problems: Vec<Problem>,
}

impl Broken {
    fn new(path: PathBuf, message: impl Into<String>) -> Self {
        let problem = Problem {
            line: None,
            message: message.into(),
        };
        Self {
            path,
            problems: vec![problem],
        }
    }
}

/// Reads the page files in `dirs`. Of two with one name, the file in the earlier folder is
/// used, also when it does not load. A folder that is not there is no problem.
pub fn find(dirs: &[PathBuf]) -> Found {
    let mut found = Found::default();
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for dir in dirs {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                use io::ErrorKind::{NotADirectory, NotFound};
                if !matches!(error.kind(), NotFound | NotADirectory) {
                    let message = format!("the folder cannot be read: {error}");
                    found.broken.push(Broken::new(dir.clone(), message));
                }
                continue;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            if let Ok(name) = entry.file_name().into_string()
                && is_page_name(&name)
            {
                files.entry(name).or_insert_with(|| entry.path());
            }
        }
    }
    for path in files.into_values() {
        match read(&path) {
            Ok(source) => match page::parse(&source) {
                Ok(page) => found.pages.push(page),
                Err(problems) => found.broken.push(Broken { path, problems }),
            },
            Err(error) => {
                let message = format!("the file cannot be read: {error}");
                found.broken.push(Broken::new(path, message));
            }
        }
    }
    // The sort is stable, so pages with one title are in the order of their file names.
    found
        .pages
        .sort_by_cached_key(|page| page.title.to_lowercase());
    found
}

/// Whether a file with this name is a page file: `<function>.toml`.
fn is_page_name(name: &str) -> bool {
    name.strip_suffix(".toml").is_some_and(|function| {
        !function.is_empty()
            && function
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// Reads `path`, but not much more than a page file may hold.
fn read(path: &Path) -> io::Result<Vec<u8>> {
    // Looked at first, because the open of a named pipe waits for a writer.
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("it is not a file"));
    }
    let mut source = Vec::new();
    // One byte more, by which the parser knows that the file is too large.
    let limit = MAX_SIZE as u64 + 1;
    File::open(path)?.take(limit).read_to_end(&mut source)?;
    Ok(source)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;

    fn page(title: &str) -> String {
        format!(
            "schema = 1\ntitle = \"{title}\"\ntable = \"t\"\n[[section]]\n[[section.control]]\n\
             type = \"text\"\nkey = \"k\"\nlabel = \"K\"\n"
        )
    }

    /// Folders named `0`, `1` and so on, with these files.
    fn folders(files: &[(&str, &str)]) -> (TempDir, Vec<PathBuf>) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = [0, 1, 2].map(|number| temp.path().join(number.to_string()));
        for (path, text) in files {
            let path = temp.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        (temp, dirs.into())
    }

    fn titles(found: &Found) -> Vec<&str> {
        found.pages.iter().map(|page| &*page.title).collect()
    }

    fn broken(found: &Found) -> Vec<(&str, &str)> {
        let entries = found.broken.iter();
        entries
            .map(|broken| {
                let name = broken.path.file_name().unwrap().to_str().unwrap();
                (name, &*broken.problems[0].message)
            })
            .collect()
    }

    #[test]
    fn of_two_files_with_one_name_the_first_folder_wins() {
        let (_temp, dirs) = folders(&[
            ("1/panel.toml", &page("Panel")),
            ("2/panel.toml", &page("Old panel")),
            ("0/files.toml", &page("My files")),
            ("2/files.toml", &page("Files")),
            ("2/lock.toml", &page("Lock screen")),
        ]);
        let found = find(&dirs);
        assert_eq!(titles(&found), ["Lock screen", "My files", "Panel"]);
        assert!(found.broken.is_empty());
        let reversed: Vec<_> = dirs.into_iter().rev().collect();
        assert_eq!(
            titles(&find(&reversed)),
            ["Files", "Lock screen", "Old panel"]
        );
    }

    #[test]
    fn a_first_file_that_does_not_load_is_reported_and_the_later_one_is_not_used() {
        let newer = page("Newer").replace("schema = 1", "schema = 3");
        let (_temp, dirs) = folders(&[
            ("0/broken.toml", "schema = [\n"),
            ("1/broken.toml", &page("Works")),
            ("0/newer.toml", &newer),
            ("1/newer.toml", &page("Older")),
            ("1/panel.toml", &page("Panel")),
        ]);
        let found = find(&dirs);
        assert_eq!(titles(&found), ["Panel"]);
        let [(first, toml), (second, schema)] = broken(&found)[..] else {
            panic!("{:?}", found.broken);
        };
        assert_eq!((first, second), ("broken.toml", "newer.toml"));
        assert!(toml.contains("not valid TOML"), "{toml}");
        assert!(
            schema.contains('3') && schema.contains("up to 2"),
            "{schema}"
        );
    }

    #[test]
    fn other_names_and_subfolders_are_ignored() {
        let page = page("Page");
        let (_temp, dirs) = folders(&[
            ("0/Panel.toml", &page),
            ("0/.toml", &page),
            ("0/my_panel.toml", &page),
            ("0/panel.toml~", &page),
            ("0/panel.json", &page),
            ("0/more/panel.toml", &page),
        ]);
        let found = find(&dirs);
        assert!(
            found.pages.is_empty() && found.broken.is_empty(),
            "{found:?}"
        );
    }

    #[test]
    fn what_is_no_ordinary_file_is_reported_and_holds_nothing_up() {
        let huge = format!("{}#{}\n", page("Huge"), "x".repeat(MAX_SIZE));
        let (temp, dirs) = folders(&[
            ("0/huge.toml", &huge),
            ("0/folder.toml/panel.toml", &page("Panel")),
            ("real", &page("Linked")),
        ]);
        let at = |name: &str| dirs[0].join(name);
        let made = Command::new("mkfifo").arg(at("pipe.toml")).status();
        assert!(made.unwrap().success());
        symlink("/dev/zero", at("endless.toml")).unwrap();
        symlink("loop.toml", at("loop.toml")).unwrap();
        symlink("nowhere", at("dangling.toml")).unwrap();
        symlink(temp.path().join("real"), at("linked.toml")).unwrap();

        let (done, wait) = mpsc::channel();
        thread::spawn(move || done.send(find(&dirs)));
        let limit = Duration::from_secs(20);
        let found = wait.recv_timeout(limit).expect("the search ends");
        assert_eq!(titles(&found), ["Linked"]);
        let broken = broken(&found);
        let names: Vec<_> = broken.iter().map(|(name, _)| *name).collect();
        let expected = ["dangling", "endless", "folder", "huge", "loop", "pipe"];
        assert_eq!(names, expected.map(|name| format!("{name}.toml")));
        assert!(broken[3].1.contains("larger than 128 KiB"), "{broken:?}");
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_reported_and_a_missing_one_is_not() {
        let (_temp, dirs) = folders(&[("0/a.toml", &page("A")), ("2/b.toml", &page("B"))]);
        let access = |mode| fs::set_permissions(&dirs[0], PermissionsExt::from_mode(mode));
        access(0o000).unwrap();
        let found = find(&dirs);
        access(0o700).unwrap();
        assert_eq!(titles(&found), ["B"]);
        assert_eq!(found.broken.len(), 1);
        assert_eq!(found.broken[0].path, dirs[0]);
    }
}
