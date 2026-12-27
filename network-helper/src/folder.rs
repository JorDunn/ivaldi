//! Midgard's files in the networkd folder. Nothing else in this program writes a file.
//!
//! The folder is opened once for each call, without following a link, and every step is
//! relative to that open folder. A file name is a [`FileName`], which can only be built from
//! a checked name.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{
    AtFlags, CWD, Gid, Mode, OFlags, RawDir, RenameFlags, ResolveFlags, fchmod, fchown, fsync,
    linkat, openat, openat2, renameat, renameat_with, unlinkat,
};
use rustix::io::Errno;
use rustix::rand::{GetRandomFlags, getrandom};
use zeroize::Zeroizing;

use crate::checks::{InterfaceName, VpnName};
use crate::text::{Mark, check_mark};

const MAX_FILE_SIZE: usize = 64 * 1024;

const WIRED: &str = "50-midgard-wired-";
const VPN: &str = "50-midgard-wg-";
const NETWORK: &str = ".network";
const NETDEV: &str = ".netdev";
const HOTSPOT: &str = "05-midgard-hotspot.network";
const TEMPORARY: &str = ".midgard-new-";
const TEMPORARY_DIGITS: usize = 16;

/// The name of one of Midgard's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileName(String);

impl FileName {
    pub fn wired(interface: &InterfaceName) -> Self {
        Self(format!("{WIRED}{}{NETWORK}", interface.as_str()))
    }

    pub fn vpn_netdev(vpn: &VpnName) -> Self {
        Self(format!("{VPN}{}{NETDEV}", vpn.as_str()))
    }

    pub fn vpn_network(vpn: &VpnName) -> Self {
        Self(format!("{VPN}{}{NETWORK}", vpn.as_str()))
    }

    pub fn hotspot() -> Self {
        Self(HOTSPOT.into())
    }

    /// A name for a `.network` file while it is written.
    fn temporary() -> io::Result<Self> {
        let mut random = [0; TEMPORARY_DIGITS / 2];
        // A request this small is never cut short.
        getrandom(&mut random, GetRandomFlags::empty())?;
        let digits: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(Self(format!("{TEMPORARY}{digits}")))
    }

    fn is_temporary(name: &str) -> bool {
        name.strip_prefix(TEMPORARY).is_some_and(|digits| {
            digits.len() == TEMPORARY_DIGITS
                && digits
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a write failed.
#[derive(Debug, PartialEq, Eq)]
pub enum WriteError {
    /// Nothing changed.
    NotWritten,
    /// The change is in place, but could not be made safe against a power cut.
    NotSynced,
}

/// What is at a name.
pub enum Found {
    Absent,
    /// Midgard's file, as the helper wrote it. Holds the text after the mark.
    Ours(Zeroizing<String>),
    /// Midgard's file, changed by hand since. Holds the text after the mark, as far as it is
    /// text.
    Edited(Zeroizing<String>),
    /// Something else, which must stay as it is.
    NotOurs,
}

/// The open networkd folder.
pub struct Folder {
    folder: OwnedFd,
    owner: u32,
}

impl Folder {
    /// Opens the folder, or gives `None` when it is not safe to work in: it is missing, there
    /// is a link anywhere in its path, or others than `owner` can write to it.
    pub fn open(path: &Path, owner: u32) -> Option<Self> {
        let folder = openat2(
            CWD,
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .ok()?;
        let status = rustix::fs::fstat(&folder).ok()?;
        let others_write = status.st_mode & 0o022 != 0;
        (status.st_uid == owner && !others_write).then_some(Self { folder, owner })
    }

    /// Looks at a name without following a link or waiting for a pipe.
    pub fn read(&self, name: &FileName) -> io::Result<Found> {
        let Some(file) = self.open_plain(name.as_str())? else {
            return Ok(Found::NotOurs);
        };
        let Some(file) = file else {
            return Ok(Found::Absent);
        };
        // Room for one byte more than allowed, so that the text never moves in memory and a
        // file that is too long shows.
        let mut text = Zeroizing::new(Vec::with_capacity(MAX_FILE_SIZE + 1));
        file.take(MAX_FILE_SIZE as u64 + 1).read_to_end(&mut text)?;
        if text.len() > MAX_FILE_SIZE {
            return Ok(Found::NotOurs);
        }
        let copy = |bytes: &[u8]| {
            Zeroizing::new(std::str::from_utf8(bytes).unwrap_or_default().to_owned())
        };
        Ok(match check_mark(&text) {
            Mark::Missing => Found::NotOurs,
            Mark::Edited => Found::Edited(copy(&text)),
            Mark::Intact { body } => Found::Ours(copy(&text[body..])),
        })
    }

    /// Opens a plain file with the right owner and one name. The outer `None` stands for
    /// anything else, the inner one for no file.
    #[allow(clippy::option_option, reason = "both answers are needed, only here")]
    fn open_plain(&self, name: &str) -> io::Result<Option<Option<File>>> {
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let file = match openat(&self.folder, name, flags, Mode::empty()) {
            Ok(file) => File::from(file),
            Err(Errno::NOENT) => return Ok(Some(None)),
            // A symbolic link, and a socket.
            Err(Errno::LOOP | Errno::NXIO) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let status = file.metadata()?;
        let plain = status.is_file() && status.uid() == self.owner && status.nlink() == 1;
        Ok(plain.then_some(Some(file)))
    }

    /// Writes a file that holds no secret, in one step: other programs see the old file or
    /// the new one. If `replace` is false, the name must be free.
    pub fn write(&self, name: &FileName, text: &str, replace: bool) -> Result<(), WriteError> {
        let temporary = FileName::temporary().map_err(|error| not_written(name, &error))?;
        let written = self.write_temporary(&temporary, text).and_then(|()| {
            let (from, to) = (temporary.as_str(), name.as_str());
            if replace {
                renameat(&self.folder, from, &self.folder, to)?;
            } else {
                renameat_with(&self.folder, from, &self.folder, to, RenameFlags::NOREPLACE)?;
            }
            Ok(())
        });
        if let Err(error) = written {
            // If this fails too, the next start of the helper cleans up.
            let _ = unlinkat(&self.folder, temporary.as_str(), AtFlags::empty());
            return Err(not_written(name, &error));
        }
        self.sync(name)
    }

    fn write_temporary(&self, name: &FileName, text: &str) -> io::Result<()> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        let mut file = File::from(openat(&self.folder, name.as_str(), flags, mode)?);
        file.write_all(text.as_bytes())?;
        fchmod(&file, Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::ROTH)?;
        file.sync_all()
    }

    /// Creates a file that holds a key, for its owner and `group`. It has no name until it is
    /// whole, so a crash leaves nothing. The name must be free.
    pub fn create_secret(&self, name: &FileName, text: &str, group: u32) -> Result<(), WriteError> {
        self.link_secret(name, text, group)
            .map_err(|error| not_written(name, &error))?;
        self.sync(name)
    }

    fn link_secret(&self, name: &FileName, text: &str, group: u32) -> io::Result<()> {
        let flags = OFlags::WRONLY | OFlags::TMPFILE | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        let mut file = File::from(openat(&self.folder, ".", flags, mode)?);
        fchown(&file, None, Some(Gid::from_raw(group)))?;
        fchmod(&file, Mode::RUSR | Mode::WUSR | Mode::RGRP)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        // The way `open(2)` gives for a name without extra rights. It follows the link in
        // `/proc` to our own open file, and nothing at the target.
        linkat(
            CWD,
            format!("/proc/self/fd/{}", file.as_raw_fd()),
            &self.folder,
            name.as_str(),
            AtFlags::SYMLINK_FOLLOW,
        )?;
        Ok(())
    }

    /// Removes a name. It is fine if there is nothing.
    pub fn remove(&self, name: &FileName) -> Result<(), WriteError> {
        match unlinkat(&self.folder, name.as_str(), AtFlags::empty()) {
            Ok(()) => self.sync(name),
            Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(not_written(name, &error.into())),
        }
    }

    fn sync(&self, name: &FileName) -> Result<(), WriteError> {
        fsync(&self.folder).map_err(|error| {
            eprintln!("Cannot sync the folder after changing {}: {error}", name.0);
            WriteError::NotSynced
        })
    }

    /// The interfaces with a file named like one of Midgard's wired files, in name order.
    pub fn wired_interfaces(&self) -> io::Result<Vec<InterfaceName>> {
        let mut interfaces: Vec<_> = self
            .names()?
            .iter()
            .filter_map(|name| name.strip_prefix(WIRED)?.strip_suffix(NETWORK))
            .filter_map(|interface| InterfaceName::parse(interface).ok())
            .collect();
        interfaces.sort();
        Ok(interfaces)
    }

    /// The VPNs with at least one file named like Midgard's, in name order.
    pub fn vpns(&self) -> io::Result<Vec<VpnName>> {
        let mut vpns: Vec<_> = self
            .names()?
            .iter()
            .filter_map(|name| {
                let rest = name.strip_prefix(VPN)?;
                rest.strip_suffix(NETDEV)
                    .or_else(|| rest.strip_suffix(NETWORK))
            })
            .filter_map(|vpn| VpnName::parse(vpn).ok())
            .collect();
        vpns.sort();
        vpns.dedup();
        Ok(vpns)
    }

    /// Removes the temporary files that a crash of the helper left behind.
    pub fn remove_leftovers(&self) -> io::Result<()> {
        for name in self.names()? {
            if FileName::is_temporary(&name) && matches!(self.open_plain(&name)?, Some(Some(_))) {
                unlinkat(&self.folder, name.as_str(), AtFlags::empty())?;
            }
        }
        Ok(())
    }

    /// All names in the folder that are text.
    fn names(&self) -> io::Result<Vec<String>> {
        // A second open folder, because reading a folder moves its position.
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let folder = openat(&self.folder, ".", flags, Mode::empty())?;
        let mut buffer = Vec::with_capacity(8 * 1024);
        let mut entries = RawDir::new(folder, buffer.spare_capacity_mut());
        let mut names = Vec::new();
        while let Some(entry) = entries.next() {
            if let Ok(name) = entry?.file_name().to_str() {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }
}

/// The caller gets only the kind of error; the journal gets the file's name and the reason.
fn not_written(name: &FileName, error: &io::Error) -> WriteError {
    eprintln!("Cannot change {}: {error}", name.0);
    WriteError::NotWritten
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::PathBuf;

    use super::*;
    use crate::text::Document;

    struct Scratch {
        _temp: tempfile::TempDir,
        path: PathBuf,
    }

    fn scratch() -> Scratch {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap().join("network");
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        Scratch { _temp: temp, path }
    }

    fn me() -> u32 {
        rustix::process::geteuid().as_raw()
    }

    impl Scratch {
        fn open(&self) -> Folder {
            Folder::open(&self.path, me()).unwrap()
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(&self.path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    fn eth0() -> FileName {
        FileName::wired(&InterfaceName::parse("eth0").unwrap())
    }

    fn text(value: &str) -> Zeroizing<String> {
        let mut document = Document::default();
        document.section("Match");
        document.entry("Name", value);
        document.render().unwrap()
    }

    #[test]
    fn names_are_built_from_checked_names() {
        let vpn = VpnName::parse("home").unwrap();
        assert_eq!(eth0().as_str(), "50-midgard-wired-eth0.network");
        assert_eq!(
            FileName::vpn_netdev(&vpn).as_str(),
            "50-midgard-wg-home.netdev"
        );
        assert_eq!(
            FileName::vpn_network(&vpn).as_str(),
            "50-midgard-wg-home.network"
        );
        assert_eq!(FileName::hotspot().as_str(), "05-midgard-hotspot.network");
    }

    #[test]
    fn an_unsafe_folder_is_refused() {
        let scratch = scratch();
        assert!(Folder::open(&scratch.path, me()).is_some());
        assert!(Folder::open(&scratch.path.join("missing"), me()).is_none());
        // Another owner.
        assert!(Folder::open(&scratch.path, me() + 1).is_none());

        let file = scratch.path.join("file");
        fs::write(&file, "").unwrap();
        assert!(Folder::open(&file, me()).is_none());

        for mode in [0o775, 0o757, 0o777] {
            fs::set_permissions(&scratch.path, fs::Permissions::from_mode(mode)).unwrap();
            assert!(Folder::open(&scratch.path, me()).is_none(), "{mode:o}");
        }
    }

    #[test]
    fn a_folder_behind_a_link_is_refused() {
        let scratch = scratch();
        let parent = scratch.path.parent().unwrap();
        symlink(&scratch.path, parent.join("link")).unwrap();
        assert!(Folder::open(&parent.join("link"), me()).is_none());

        symlink(parent, scratch.path.join("up")).unwrap();
        assert!(Folder::open(&scratch.path.join("up/network"), me()).is_none());
    }

    #[test]
    fn a_file_is_written_read_replaced_and_removed() {
        let scratch = scratch();
        let folder = scratch.open();
        assert!(matches!(folder.read(&eth0()).unwrap(), Found::Absent));

        folder.write(&eth0(), &text("a"), false).unwrap();
        let path = scratch.path.join(eth0().as_str());
        assert_eq!(fs::read_to_string(&path).unwrap(), *text("a"));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o644);
        let Found::Ours(body) = folder.read(&eth0()).unwrap() else {
            panic!("not ours");
        };
        assert_eq!(*body, "\n[Match]\nName=a\n");

        folder.write(&eth0(), &text("b"), true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), *text("b"));
        assert_eq!(scratch.names(), [eth0().as_str()]);

        folder.remove(&eth0()).unwrap();
        assert!(scratch.names().is_empty());
    }

    #[test]
    fn a_new_file_never_replaces_another() {
        let scratch = scratch();
        let folder = scratch.open();
        let path = scratch.path.join(eth0().as_str());
        fs::write(&path, "mine").unwrap();
        assert_eq!(
            folder.write(&eth0(), &text("a"), false),
            Err(WriteError::NotWritten)
        );
        assert_eq!(
            folder.create_secret(&eth0(), &text("a"), rustix::process::getegid().as_raw()),
            Err(WriteError::NotWritten)
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(scratch.names(), [eth0().as_str()]);
    }

    #[test]
    fn a_key_file_is_for_its_group_and_leaves_no_temporary_file() {
        let scratch = scratch();
        let group = rustix::process::getgroups()
            .unwrap()
            .first()
            .map_or(rustix::process::getegid(), |group| *group)
            .as_raw();
        let name = FileName::vpn_netdev(&VpnName::parse("home").unwrap());
        scratch
            .open()
            .create_secret(&name, &text("a"), group)
            .unwrap();
        let path = scratch.path.join(name.as_str());
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(metadata.mode() & 0o7777, 0o640);
        assert_eq!((metadata.uid(), metadata.gid()), (me(), group));
        assert_eq!(fs::read_to_string(&path).unwrap(), *text("a"));
        assert_eq!(scratch.names(), [name.as_str()]);
    }

    #[test]
    fn a_link_or_a_special_file_is_not_ours() {
        let scratch = scratch();
        let folder = scratch.open();
        let path = scratch.path.join(eth0().as_str());
        let outside = scratch.path.parent().unwrap().join("outside");
        fs::write(&outside, &*text("a")).unwrap();
        let not_ours = || matches!(folder.read(&eth0()).unwrap(), Found::NotOurs);

        // A symbolic link, also one that leads nowhere.
        symlink(&outside, &path).unwrap();
        assert!(not_ours());
        fs::remove_file(&path).unwrap();
        symlink("nowhere", &path).unwrap();
        assert!(not_ours());
        fs::remove_file(&path).unwrap();
        // A second hard link.
        fs::hard_link(&outside, &path).unwrap();
        assert!(not_ours());
        fs::remove_file(&path).unwrap();
        // A folder.
        fs::create_dir(&path).unwrap();
        assert!(not_ours());
        fs::remove_dir(&path).unwrap();
        // A pipe with no writer, which a plain open would wait for.
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &path,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR,
            0,
        )
        .unwrap();
        assert!(not_ours());
        fs::remove_file(&path).unwrap();
        // A socket.
        let _socket = std::os::unix::net::UnixListener::bind(&path).unwrap();
        assert!(not_ours());
    }

    #[test]
    fn a_step_on_a_link_never_touches_its_target() {
        let scratch = scratch();
        let folder = scratch.open();
        let path = scratch.path.join(eth0().as_str());
        let outside = scratch.path.parent().unwrap().join("outside");
        fs::write(&outside, "outside").unwrap();

        // Even if a link appears after the check, a replace or a removal takes the link.
        symlink(&outside, &path).unwrap();
        assert!(folder.write(&eth0(), &text("a"), false).is_err());
        folder.write(&eth0(), &text("a"), true).unwrap();
        assert!(fs::symlink_metadata(&path).unwrap().is_file());
        fs::remove_file(&path).unwrap();
        symlink(&outside, &path).unwrap();
        folder.remove(&eth0()).unwrap();
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    }

    #[test]
    fn other_edited_and_large_files_are_told_apart() {
        let scratch = scratch();
        let folder = scratch.open();
        let path = scratch.path.join(eth0().as_str());

        fs::write(&path, "[Match]\nName=eth0\n").unwrap();
        assert!(matches!(folder.read(&eth0()).unwrap(), Found::NotOurs));

        fs::write(&path, text("a").replace("Name=a", "Name=b")).unwrap();
        assert!(matches!(folder.read(&eth0()).unwrap(), Found::Edited(_)));

        let marked = text(&"a".repeat(64 * 1024));
        fs::write(&path, &*marked).unwrap();
        assert!(matches!(folder.read(&eth0()).unwrap(), Found::NotOurs));
        let largest = text(&"a".repeat(64 * 1024 - (marked.len() - 64 * 1024)));
        assert_eq!(largest.len(), 64 * 1024);
        fs::write(&path, &*largest).unwrap();
        assert!(matches!(folder.read(&eth0()).unwrap(), Found::Ours(_)));
    }

    #[test]
    fn a_file_of_another_owner_is_not_ours() {
        // The folder's owner is the expected owner, so take a folder that expects another.
        let scratch = scratch();
        let mut folder = scratch.open();
        folder.write(&eth0(), &text("a"), false).unwrap();
        folder.owner += 1;
        assert!(matches!(folder.read(&eth0()).unwrap(), Found::NotOurs));
    }

    #[test]
    fn only_names_that_midgard_can_give_are_listed() {
        let scratch = scratch();
        for name in [
            "50-midgard-wired-eth0.network",
            "50-midgard-wired-a b.network",
            "50-midgard-wired-.network",
            "50-midgard-wired-eth1.network.bak",
            "50-midgard-wired-eth2.link",
            "50-midgard-wg-home.netdev",
            "50-midgard-wg-home.network",
            "50-midgard-wg-half.network",
            "50-midgard-wg-HOME.netdev",
            "05-midgard-hotspot.network",
            "10-mine.network",
        ] {
            fs::write(scratch.path.join(name), "").unwrap();
        }
        let folder = scratch.open();
        let wired: Vec<_> = folder.wired_interfaces().unwrap();
        assert_eq!(wired, [InterfaceName::parse("eth0").unwrap()]);
        let vpns: Vec<_> = folder.vpns().unwrap();
        assert_eq!(
            vpns,
            [
                VpnName::parse("half").unwrap(),
                VpnName::parse("home").unwrap()
            ]
        );
    }

    #[test]
    fn only_own_temporary_files_are_cleaned_up() {
        let scratch = scratch();
        fs::write(scratch.path.join(".midgard-new-0123456789abcdef"), "").unwrap();
        let keep = [
            ".midgard-new-0123456789abcde",
            ".midgard-new-0123456789ABCDEF",
            ".midgard-new-0123456789abcdef0",
            ".midgard-new-fedcba9876543210",
            "0123456789abcdef",
            "50-midgard-wired-eth0.network",
        ];
        for name in keep {
            fs::write(scratch.path.join(name), "").unwrap();
        }
        // The right name, but a link.
        let link = scratch.path.join(".midgard-new-fedcba9876543210");
        fs::remove_file(&link).unwrap();
        symlink("50-midgard-wired-eth0.network", &link).unwrap();

        scratch.open().remove_leftovers().unwrap();
        let mut expected = keep.map(str::to_owned);
        expected.sort();
        assert_eq!(scratch.names(), expected);
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let scratch = scratch();
        let folder = scratch.open();
        // A folder at the target makes the last step fail.
        fs::create_dir(scratch.path.join(eth0().as_str())).unwrap();
        assert_eq!(
            folder.write(&eth0(), &text("a"), true),
            Err(WriteError::NotWritten)
        );
        assert_eq!(scratch.names(), [eth0().as_str()]);
    }
}
