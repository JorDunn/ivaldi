//! The text of Midgard's files: building it, reading it back, and the mark in its first line.
//!
//! A file is built as a [`Document`] and never by joining a caller's text. Before it is
//! written, a small strict parser reads the finished text back, and the result must be the
//! document again.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const MARK: &str = "# midgard-network 1 sha256=";
const DIGEST_LENGTH: usize = 64;

/// Sections in order, each with its `Key=value` lines. A value can be a key, so all are
/// cleared after use.
#[derive(Default, PartialEq, Eq)]
pub struct Document {
    sections: Vec<Section>,
}

#[derive(PartialEq, Eq)]
struct Section {
    name: &'static str,
    entries: Vec<(&'static str, Zeroizing<String>)>,
}

impl Document {
    pub fn section(&mut self, name: &'static str) {
        self.sections.push(Section {
            name,
            entries: Vec::new(),
        });
    }

    /// Adds a line to the last section.
    pub fn entry(&mut self, key: &'static str, value: impl Into<String>) {
        let section = self
            .sections
            .last_mut()
            .expect("a document starts with a section");
        section.entries.push((key, Zeroizing::new(value.into())));
    }

    /// The whole file, with its mark. `None` if the text does not read back as this
    /// document, which would mean that a value got past its check.
    pub fn render(&self) -> Option<Zeroizing<String>> {
        let body = self.body();
        if !self.reads_back_from(&body) {
            return None;
        }
        Some(with_mark(&body))
    }

    fn body(&self) -> Zeroizing<String> {
        let length = self
            .sections
            .iter()
            .map(|section| {
                let entries = section.entries.iter();
                section.name.len()
                    + "\n[]\n".len()
                    + entries
                        .map(|(key, value)| key.len() + value.len() + "=\n".len())
                        .sum::<usize>()
            })
            .sum();
        let mut body = Zeroizing::new(String::with_capacity(length));
        for section in &self.sections {
            for part in ["\n[", section.name, "]\n"] {
                body.push_str(part);
            }
            for (key, value) in &section.entries {
                for part in [key, "=", value.as_str(), "\n"] {
                    body.push_str(part);
                }
            }
        }
        body
    }

    fn reads_back_from(&self, body: &str) -> bool {
        let Some(sections) = parse(body) else {
            return false;
        };
        sections.len() == self.sections.len()
            && sections.iter().zip(&self.sections).all(|(read, meant)| {
                read.name == meant.name
                    && read.entries.len() == meant.entries.len()
                    && read
                        .entries
                        .iter()
                        .zip(&meant.entries)
                        .all(|(read, meant)| read.0 == meant.0 && read.1 == meant.1.as_str())
            })
    }
}

/// A section that was read. It points into the file's text, so it holds no copy of a key.
pub struct ReadSection<'a> {
    pub name: &'a str,
    pub entries: Vec<(&'a str, &'a str)>,
}

impl<'a> ReadSection<'a> {
    pub fn all(&self, key: &str) -> impl Iterator<Item = &'a str> {
        self.entries
            .iter()
            .filter(move |entry| entry.0 == key)
            .map(|entry| entry.1)
    }

    pub fn first(&self, key: &str) -> Option<&'a str> {
        self.all(key).next()
    }
}

/// Reads the form that [`Document`] writes, and nothing else: sections after one empty line
/// each, and `Key=value` lines with no space at either end.
pub fn parse(body: &str) -> Option<Vec<ReadSection<'_>>> {
    let mut sections: Vec<ReadSection<'_>> = Vec::new();
    let mut lines = body.strip_suffix('\n')?.split('\n');
    while let Some(line) = lines.next() {
        if line.is_empty() {
            let name = lines.next()?.strip_prefix('[')?.strip_suffix(']')?;
            if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                return None;
            }
            sections.push(ReadSection {
                name,
                entries: Vec::new(),
            });
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let plain_key = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_alphanumeric());
        // No value of ours holds a space, a control character or a backslash.
        let plain_value = !value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b'\\');
        if !plain_key || !plain_value {
            return None;
        }
        sections.last_mut()?.entries.push((key, value));
    }
    Some(sections)
}

/// Puts the mark before a file's text.
pub fn with_mark(body: &str) -> Zeroizing<String> {
    // Room for everything, so that no copy is left behind by a move.
    let length = MARK.len() + DIGEST_LENGTH + 1 + body.len();
    let mut text = Zeroizing::new(String::with_capacity(length));
    text.push_str(MARK);
    text.push_str(&digest(body));
    text.push('\n');
    text.push_str(body);
    text
}

/// What the first line of a file says.
#[derive(Debug, PartialEq, Eq)]
pub enum Mark {
    /// No mark of Midgard's.
    Missing,
    /// Changed after the helper wrote it.
    Edited,
    /// As the helper wrote it. The body starts at this byte.
    Intact { body: usize },
}

pub fn check_mark(file: &[u8]) -> Mark {
    let body = MARK.len() + DIGEST_LENGTH + 1;
    let marked = file.starts_with(MARK.as_bytes())
        && file.get(body - 1) == Some(&b'\n')
        && file[MARK.len()..body - 1]
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if !marked {
        return Mark::Missing;
    }
    let intact = std::str::from_utf8(&file[body..])
        .is_ok_and(|text| digest(text).as_bytes() == &file[MARK.len()..body - 1]);
    if intact {
        Mark::Intact { body }
    } else {
        Mark::Edited
    }
}

fn digest(body: &str) -> String {
    Sha256::digest(body.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(value: &str) -> Document {
        let mut document = Document::default();
        document.section("Match");
        document.entry("Name", "eth0");
        document.section("Network");
        document.entry("Address", value);
        document
    }

    #[test]
    fn a_document_is_a_mark_and_plain_sections() {
        let text = document("192.0.2.5/24").render().unwrap();
        let (mark, body) = text.split_once('\n').unwrap();
        assert_eq!(
            body,
            "\n[Match]\nName=eth0\n\n[Network]\nAddress=192.0.2.5/24\n"
        );
        assert_eq!(mark, format!("{MARK}{}", digest(body)));
        assert_eq!(
            check_mark(text.as_bytes()),
            Mark::Intact {
                body: mark.len() + 1
            }
        );
    }

    #[test]
    fn a_value_that_would_add_something_is_not_rendered() {
        for hostile in [
            "x\nGateway=192.0.2.1",
            "x\n",
            "x\n\n[Route]",
            "x\r",
            "x\\",
            "x y",
            "",
            "x\u{2028}y",
            "x\0",
        ] {
            assert!(document(hostile).render().is_none(), "{hostile:?}");
        }
    }

    #[test]
    fn room_is_made_once() {
        // A text that grows leaves its old copy, with a key in it, in memory.
        let text = document("192.0.2.5/24").render().unwrap();
        assert_eq!(text.capacity(), text.len());
        let body = document("192.0.2.5/24").body();
        assert_eq!(body.capacity(), body.len());
    }

    #[test]
    fn the_parser_is_strict() {
        assert_eq!(parse("\n[A]\nB=c\nB=d\n").unwrap()[0].all("B").count(), 2);
        for bad in [
            "",
            "\n[A]\nB=c",
            "[A]\nB=c\n",
            "\nB=c\n",
            "\n[A]\n\nB=c\n",
            "\n[A]\nB = c\n",
            "\n[A]\nB\n",
            "\n[A]\n=c\n",
            "\n[A]\nB=\n",
            "\n[A]\n#B=c\n",
            "\n[A] \nB=c\n",
            "\n[]\nB=c\n",
            "\n[A]\nB=c\\\n",
        ] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_mark_tells_own_edited_and_other_files_apart() {
        let text = document("192.0.2.5/24").render().unwrap();
        for edited in [
            text.replace("192.0.2.5", "192.0.2.6"),
            format!("{}#\n", *text),
            text.trim_end().to_owned(),
        ] {
            assert_eq!(check_mark(edited.as_bytes()), Mark::Edited, "{edited}");
        }
        assert_eq!(
            check_mark(&[text.as_bytes(), b"\xff"].concat()),
            Mark::Edited
        );
        for other in [
            "",
            "[Match]\nName=eth0\n",
            MARK,
            &format!("{MARK}{}", "0".repeat(64)),
            &format!("{MARK}{}\n", "Z".repeat(64)),
            &format!("\n{}", *text),
            &text.replace("network 1", "network 2"),
        ] {
            assert_eq!(check_mark(other.as_bytes()), Mark::Missing, "{other:?}");
        }
    }
}
