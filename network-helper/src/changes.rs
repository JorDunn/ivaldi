//! The steps of each change, and how a change that fails is undone.
//!
//! The caller of these methods makes sure that only one change runs at a time.

use std::path::PathBuf;
use std::time::Duration;

use tokio::time::{Instant, sleep_until, timeout_at};
use zeroize::Zeroizing;

use crate::checks::{InterfaceName, Mode, Subnet, Vpn, VpnName, Wired};
use crate::error::Error;
use crate::folder::{FileName, Folder, Found, WriteError};
use crate::netlink::DeleteLink;
use crate::networkd::{Link, Networkd, NetworkdError};
use crate::settings::{self, ShownPeer};
use crate::text::{self, Document};

/// How often to look whether networkd has carried out a change.
const POLL: Duration = Duration::from_millis(100);

/// Where the files are, and who owns them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub folder: PathBuf,
    /// The user that must own the folder and the files.
    pub owner: u32,
    /// The group that may read the files with keys. `None` if the system does not have it.
    pub key_group: Option<u32>,
    /// How long each step that waits for networkd may take. A change has several.
    pub patience: Duration,
}

/// What `List` says about a saved entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ok,
    Edited,
    /// Only one of a VPN's two files is there, after a crash.
    Incomplete,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Edited => "edited",
            Self::Incomplete => "incomplete",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WiredEntry {
    pub interface: InterfaceName,
    /// `None` if the file was edited by hand.
    pub settings: Option<Wired>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpnEntry {
    pub name: VpnName,
    pub state: State,
    /// Empty if the state is not `Ok`, as are the next two.
    pub addresses: Vec<Subnet>,
    pub dns: Vec<std::net::IpAddr>,
    pub peers: Vec<ShownPeer>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    pub wired: Vec<WiredEntry>,
    pub vpns: Vec<VpnEntry>,
    pub hotspot: Option<InterfaceName>,
}

pub struct Changes<N, D> {
    place: Place,
    networkd: N,
    kernel: D,
}

/// How far networkd is with a change.
enum Progress {
    Done,
    Waiting,
    /// Another file is used for the interface.
    Elsewhere,
}

impl<N: Networkd, D: DeleteLink> Changes<N, D> {
    pub fn new(place: Place, networkd: N, kernel: D) -> Self {
        Self {
            place,
            networkd,
            kernel,
        }
    }

    /// Removes what a crash left behind.
    pub fn clean_up(&self) {
        let cleaned = self.open_folder().map(|folder| folder.remove_leftovers());
        if let Ok(Err(error)) = cleaned {
            eprintln!("Cannot remove old temporary files: {error}");
        }
    }

    pub fn list(&self) -> Result<Saved, Error> {
        let folder = self.open_folder()?;
        let unreadable = |error| {
            eprintln!("Cannot read the folder: {error}");
            Error::UnsafeFolder
        };
        Ok(Saved {
            wired: folder
                .wired_interfaces()
                .map_err(unreadable)?
                .into_iter()
                .filter_map(|interface| list_wired(&folder, interface))
                .collect(),
            vpns: folder
                .vpns()
                .map_err(unreadable)?
                .into_iter()
                .filter_map(|name| list_vpn(&folder, name))
                .collect(),
            hotspot: match look(&folder, &FileName::hotspot()) {
                Found::Ours(body) => hotspot_interface(&body),
                _ => None,
            },
        })
    }

    pub async fn set_wired(&self, wired: &Wired) -> Result<(), Error> {
        let folder = self.open_folder()?;
        let link = self.link_to_configure(&wired.interface).await?;
        if link.link_type != "ether" || link.kind.is_some() {
            return Err(Error::WrongInterfaceType);
        }
        let name = FileName::wired(&wired.interface);
        let old = existing(&folder, &name)?;
        let free = link
            .network_file
            .as_ref()
            .is_none_or(|file| file.starts_with("/usr/") || self.is_file(file, &name));
        if !free {
            return Err(Error::ManagedElsewhere);
        }

        let new = render(&settings::wired_document(wired))?;
        let address_may_come_later = [&wired.ipv4, &wired.ipv6]
            .iter()
            .any(|settings| settings.mode == Mode::Auto);
        self.change_file(&folder, &name, old, Some(new), &wired.interface, |link| {
            let progress = self.progress_with_file(link, &name);
            let far_enough = link.is_some_and(|link| {
                link.is_configured()
                    || (link.is_configuring() && (address_may_come_later || !link.has_cable()))
            });
            match progress {
                Progress::Done if !far_enough => Progress::Waiting,
                other => other,
            }
        })
        .await
    }

    pub async fn remove_wired(&self, interface: &InterfaceName) -> Result<(), Error> {
        let folder = self.open_folder()?;
        self.check_networkd().await?;
        let name = FileName::wired(interface);
        let old = existing(&folder, &name)?;
        self.remove_file(&folder, &name, old, Some(interface)).await
    }

    pub async fn set_hotspot(&self, interface: &InterfaceName) -> Result<(), Error> {
        let folder = self.open_folder()?;
        let link = self.link_to_configure(interface).await?;
        if link.link_type != "wlan" {
            return Err(Error::WrongInterfaceType);
        }
        let name = FileName::hotspot();
        let old = existing(&folder, &name)?;
        let new = render(&settings::hotspot_document(interface))?;
        self.change_file(&folder, &name, old, Some(new), interface, |link| {
            match self.progress_with_file(link, &name) {
                // No file is used: the interface is not in access point mode, so the
                // hotspot's file does not match it.
                Progress::Waiting if link.is_some() => Progress::Elsewhere,
                other => other,
            }
        })
        .await
    }

    pub async fn remove_hotspot(&self) -> Result<(), Error> {
        let folder = self.open_folder()?;
        self.check_networkd().await?;
        let name = FileName::hotspot();
        let old = existing(&folder, &name)?;
        let interface = old.as_ref().and_then(|body| hotspot_interface(body));
        self.remove_file(&folder, &name, old, interface.as_ref())
            .await
    }

    pub async fn add_vpn(&self, vpn: &Vpn) -> Result<(), Error> {
        let folder = self.open_folder()?;
        self.check_networkd().await?;
        let netdev = FileName::vpn_netdev(&vpn.name);
        let network = FileName::vpn_network(&vpn.name);
        if existing(&folder, &netdev)?.is_some() {
            return Err(Error::AlreadyExists);
        }
        let interface = vpn.name.interface();
        if self.link(&interface).await?.is_some() {
            return Err(Error::AlreadyExists);
        }
        // What an earlier crash left. There is no interface, so nothing uses it.
        let leftover = existing(&folder, &network)?.is_some();
        if settings::takes_all_traffic(&vpn.peers) {
            self.check_no_other_takes_all_traffic(&folder)?;
        }
        let Some(group) = self.place.key_group else {
            eprintln!("The group for files with keys does not exist");
            return Err(Error::WriteFailed);
        };
        let netdev_text = render(&settings::vpn_netdev_document(vpn))?;
        let network_text = render(&settings::vpn_network_document(vpn))?;

        let undo_failed =
            || Error::UndoFailed(format!("{}, {}", netdev.as_str(), network.as_str()));
        // The file with the key comes last, because it is what makes the interface.
        let written = folder
            .write(&network, &network_text, leftover)
            .map_err(|error| (error, &network))
            .and_then(|()| {
                folder
                    .create_secret(&netdev, &netdev_text, group)
                    .map_err(|error| (error, &netdev))
            });
        if let Err((error, name)) = written {
            // A file that was not written has its name free, or in someone else's use.
            let mut in_place = Vec::new();
            if name == &netdev {
                in_place.push(&network);
            }
            if error == WriteError::NotSynced {
                in_place.push(name);
            }
            let undone = in_place.iter().all(|name| folder.remove(name).is_ok());
            return Err(if undone {
                Error::WriteFailed
            } else {
                undo_failed()
            });
        }

        let applied = self
            .apply(&interface, |link| {
                let made_by_us = link.is_some_and(|link| {
                    link.is_configured()
                        && link
                            .netdev_file
                            .as_ref()
                            .is_some_and(|file| self.is_file(file, &netdev))
                });
                match self.progress_with_file(link, &network) {
                    Progress::Done if !made_by_us => Progress::Waiting,
                    other => other,
                }
            })
            .await;
        let Err(error) = applied else {
            return Ok(());
        };
        match self.remove_vpn_from(&folder, &vpn.name).await {
            Ok(()) => Err(error),
            Err(_) => Err(undo_failed()),
        }
    }

    /// Never undone, because that would write the key to disk again.
    pub async fn remove_vpn(&self, name: &VpnName) -> Result<(), Error> {
        let folder = self.open_folder()?;
        self.check_networkd().await?;
        self.remove_vpn_from(&folder, name).await
    }

    /// The order of the steps matters: the `.network` file goes last, so that a removal that
    /// stopped half-way still shows in the list and can be finished.
    async fn remove_vpn_from(&self, folder: &Folder, name: &VpnName) -> Result<(), Error> {
        let netdev = FileName::vpn_netdev(name);
        let network = FileName::vpn_network(name);
        let has_netdev = existing(folder, &netdev)?.is_some();
        let has_network = existing(folder, &network)?.is_some();
        if !has_netdev && !has_network {
            return Err(Error::NotFound);
        }
        match folder.remove(&netdev) {
            Ok(()) => {}
            Err(WriteError::NotWritten) => return Err(Error::WriteFailed),
            Err(WriteError::NotSynced) => return Err(Error::NotFinished),
        }
        self.reload_in_time().await?;
        self.delete_vpn_link(name, &netdev).await?;
        folder.remove(&network).map_err(|_| Error::NotFinished)?;
        self.reload_in_time().await
    }

    /// Deletes a VPN's interface, unless it is not one that Midgard's file made.
    async fn delete_vpn_link(&self, name: &VpnName, netdev: &FileName) -> Result<(), Error> {
        let interface = name.interface();
        let not_finished = |_| Error::NotFinished;
        let link = self.link(&interface).await.map_err(not_finished)?;
        // An interface that only has this as an alternative name is someone else's.
        let Some(link) = link.filter(|link| link.name == interface) else {
            return Ok(());
        };
        let ours = link.kind.as_deref() == Some("wireguard")
            && link
                .netdev_file
                .as_ref()
                .is_none_or(|file| self.is_file(file, netdev));
        if !ours {
            eprintln!("{interface} is not Midgard's interface, so it stays");
            return Err(Error::NotFinished);
        }
        if let Err(error) = self.kernel.delete(link.index).await {
            eprintln!("Cannot delete {interface}: {error}");
            return Err(Error::NotFinished);
        }
        let gone = |link: Option<&Link>| match link {
            None => Progress::Done,
            Some(_) => Progress::Waiting,
        };
        self.wait_for(&interface, self.deadline(), gone)
            .await
            .map_err(not_finished)
    }

    async fn reload_in_time(&self) -> Result<(), Error> {
        self.reload(self.deadline())
            .await
            .map_err(|_| Error::NotFinished)
    }

    fn check_no_other_takes_all_traffic(&self, folder: &Folder) -> Result<(), Error> {
        let vpns = folder.vpns().map_err(|error| {
            eprintln!("Cannot read the folder: {error}");
            Error::WriteFailed
        })?;
        let taken = vpns
            .iter()
            .any(|name| match look(folder, &FileName::vpn_netdev(name)) {
                Found::Ours(body) | Found::Edited(body) => {
                    settings::netdev_takes_all_traffic(&body)
                }
                Found::Absent | Found::NotOurs => false,
            });
        if taken { Err(Error::Conflict) } else { Ok(()) }
    }

    async fn remove_file(
        &self,
        folder: &Folder,
        name: &FileName,
        old: Option<Zeroizing<String>>,
        interface: Option<&InterfaceName>,
    ) -> Result<(), Error> {
        let Some((old, interface)) = old.zip(interface) else {
            // networkd may still use a file that was deleted just before a crash.
            self.reload(self.deadline())
                .await
                .map_err(|_| Error::ApplyFailed)?;
            return Err(Error::NotFound);
        };
        self.change_file(folder, name, Some(old), None, interface, |link| match self
            .progress_with_file(link, name)
        {
            Progress::Done => Progress::Waiting,
            Progress::Waiting | Progress::Elsewhere => Progress::Done,
        })
        .await
    }

    /// Replaces, creates or removes one file and has networkd carry it out. If that fails,
    /// the old file comes back.
    ///
    /// `old` is the text after the mark, `new` a whole file.
    async fn change_file(
        &self,
        folder: &Folder,
        name: &FileName,
        old: Option<Zeroizing<String>>,
        new: Option<Zeroizing<String>>,
        interface: &InterfaceName,
        progress: impl Fn(Option<&Link>) -> Progress,
    ) -> Result<(), Error> {
        let old = old.map(|body| text::with_mark(&body));
        let written = put(folder, name, new.as_deref(), old.is_some());
        if written == Err(WriteError::NotWritten) {
            return Err(Error::WriteFailed);
        }
        let result = match written {
            Ok(()) => self.apply(interface.as_str(), progress).await,
            Err(_) => Err(Error::WriteFailed),
        };
        let Err(error) = result else {
            return Ok(());
        };

        // Someone may have changed the file in the meantime. Then it stays.
        let untouched = match existing(folder, name) {
            Ok(body) => body.map(|body| text::with_mark(&body)) == new,
            Err(_) => false,
        };
        let undone = untouched
            && put(folder, name, old.as_deref(), new.is_some()).is_ok()
            && self.reload(self.deadline()).await.is_ok();
        Err(if undone {
            error
        } else {
            Error::UndoFailed(name.as_str().into())
        })
    }

    /// Has networkd read the files, and waits until the interface got where it should be.
    async fn apply(
        &self,
        interface: &str,
        progress: impl Fn(Option<&Link>) -> Progress,
    ) -> Result<(), Error> {
        let deadline = self.deadline();
        self.reload(deadline)
            .await
            .map_err(|_| Error::ApplyFailed)?;
        // A good answer proves little: networkd gives it for a file it cannot read, too.
        self.wait_for(interface, deadline, progress).await
    }

    async fn wait_for(
        &self,
        interface: &str,
        deadline: Instant,
        progress: impl Fn(Option<&Link>) -> Progress,
    ) -> Result<(), Error> {
        let mut now = Progress::Waiting;
        loop {
            // Without an answer in time, the last one counts.
            if let Ok(Ok(link)) = timeout_at(deadline, self.networkd.link(interface)).await {
                now = progress(link.filter(|link| link.name == interface).as_ref());
            }
            if let Progress::Done = now {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(match now {
                    Progress::Elsewhere => Error::ManagedElsewhere,
                    _ => Error::ApplyFailed,
                });
            }
            sleep_until(deadline.min(Instant::now() + POLL)).await;
        }
    }

    /// Asks networkd to read the files. While it does so for someone else, it refuses, and
    /// the helper tries again.
    async fn reload(&self, deadline: Instant) -> Result<(), NetworkdError> {
        loop {
            match timeout_at(deadline, self.networkd.reload()).await {
                Ok(Err(NetworkdError::AlreadyReloading)) if Instant::now() < deadline => {
                    sleep_until(deadline.min(Instant::now() + POLL)).await;
                }
                Ok(result) => return result,
                Err(_) => {
                    eprintln!("systemd-networkd did not answer in time");
                    return Err(NetworkdError::Failed);
                }
            }
        }
    }

    fn deadline(&self) -> Instant {
        Instant::now() + self.place.patience
    }

    fn progress_with_file(&self, link: Option<&Link>, name: &FileName) -> Progress {
        match link.and_then(|link| link.network_file.as_ref()) {
            Some(file) if self.is_file(file, name) => Progress::Done,
            Some(_) => Progress::Elsewhere,
            None => Progress::Waiting,
        }
    }

    /// Whether a path from networkd is this file of Midgard's.
    fn is_file(&self, path: &str, name: &FileName) -> bool {
        self.place.folder.join(name.as_str()).as_os_str() == path
    }

    fn open_folder(&self) -> Result<Folder, Error> {
        Folder::open(&self.place.folder, self.place.owner).ok_or(Error::UnsafeFolder)
    }

    async fn check_networkd(&self) -> Result<(), Error> {
        if self.networkd.is_running().await {
            Ok(())
        } else {
            Err(Error::NetworkdUnavailable)
        }
    }

    async fn link(&self, name: &str) -> Result<Option<Link>, Error> {
        match timeout_at(self.deadline(), self.networkd.link(name)).await {
            Ok(Ok(link)) => Ok(link),
            _ => Err(Error::NetworkdUnavailable),
        }
    }

    /// The interface with this name of its own, not with an alternative name.
    async fn link_to_configure(&self, interface: &InterfaceName) -> Result<Link, Error> {
        self.check_networkd().await?;
        self.link(interface.as_str())
            .await?
            .filter(|link| link.name == interface.as_str())
            .ok_or(Error::NoSuchInterface)
    }
}

/// Writes or removes a file.
fn put(
    folder: &Folder,
    name: &FileName,
    text: Option<&String>,
    replace: bool,
) -> Result<(), WriteError> {
    match text {
        Some(text) => folder.write(name, text, replace),
        None => folder.remove(name),
    }
}

/// The text of a file that a change may replace or remove. `None` if there is no file.
fn existing(folder: &Folder, name: &FileName) -> Result<Option<Zeroizing<String>>, Error> {
    match look(folder, name) {
        Found::Absent => Ok(None),
        Found::Ours(body) => Ok(Some(body)),
        Found::Edited(_) => Err(Error::EditedByHand),
        Found::NotOurs => Err(Error::NotOurs),
    }
}

/// Reads a file. One that cannot be read counts as not Midgard's, so it stays as it is.
fn look(folder: &Folder, name: &FileName) -> Found {
    folder.read(name).unwrap_or_else(|error| {
        eprintln!("Cannot read {}: {error}", name.as_str());
        Found::NotOurs
    })
}

fn render(document: &Document) -> Result<Zeroizing<String>, Error> {
    document.render().ok_or_else(|| {
        eprintln!("The finished text did not read back as it was meant");
        Error::WriteFailed
    })
}

fn hotspot_interface(body: &str) -> Option<InterfaceName> {
    settings::read_hotspot(&text::parse(body)?)
}

fn list_wired(folder: &Folder, interface: InterfaceName) -> Option<WiredEntry> {
    let settings = match look(folder, &FileName::wired(&interface)) {
        Found::Ours(body) => text::parse(&body)
            .and_then(|sections| settings::read_wired(&sections))
            .filter(|wired| wired.interface == interface),
        Found::Edited(_) => None,
        Found::Absent | Found::NotOurs => return None,
    };
    Some(WiredEntry {
        interface,
        settings,
    })
}

fn list_vpn(folder: &Folder, name: VpnName) -> Option<VpnEntry> {
    let netdev = look(folder, &FileName::vpn_netdev(&name));
    let network = look(folder, &FileName::vpn_network(&name));
    let read = match (&netdev, &network) {
        (Found::Absent | Found::NotOurs, Found::Absent | Found::NotOurs) => return None,
        (Found::Ours(_), Found::Absent) | (Found::Absent, Found::Ours(_)) => Err(State::Incomplete),
        (Found::Ours(netdev), Found::Ours(network)) => {
            read_vpn(netdev, network).ok_or(State::Edited)
        }
        _ => Err(State::Edited),
    };
    let (state, (addresses, dns, peers)) = match read {
        Ok(settings) => (State::Ok, settings),
        Err(state) => (state, Default::default()),
    };
    Some(VpnEntry {
        name,
        state,
        addresses,
        dns,
        peers,
    })
}

type ShownVpn = (Vec<Subnet>, Vec<std::net::IpAddr>, Vec<ShownPeer>);

fn read_vpn(netdev: &str, network: &str) -> Option<ShownVpn> {
    let (addresses, dns) = settings::read_vpn_network(&text::parse(network)?)?;
    let peers = settings::read_vpn_peers(&text::parse(netdev)?)?;
    Some((addresses, dns, peers))
}

#[cfg(test)]
pub(crate) mod tests;
