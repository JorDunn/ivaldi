//! A simple stand-in for systemd-networkd, for tests and for the `dev-helper` example. It
//! reads the files in a folder of its own and touches no real interface.
//!
//! As the real one, it answers `Reload` with success for a file that it cannot use, takes the
//! first matching file in name order, and keeps an interface whose `.netdev` file went away.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct Device {
    pub index: i32,
    pub alternative_name: Option<String>,
    pub link_type: String,
    pub kind: Option<String>,
    pub access_point: bool,
    pub state: String,
    pub carrier: String,
    pub network_file: Option<String>,
    pub netdev_file: Option<String>,
}

pub struct Simulation {
    folder: PathBuf,
    pub devices: BTreeMap<String, Device>,
    /// The state of an interface after networkd took up a file.
    pub state_after_reload: String,
    /// The file for interfaces that no file in the folder matches.
    pub default_file: Option<String>,
    next_index: i32,
}

impl Simulation {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            devices: BTreeMap::new(),
            state_after_reload: "configured".into(),
            default_file: None,
            next_index: 2,
        }
    }

    pub fn add(&mut self, name: &str, link_type: &str, kind: Option<&str>) -> &mut Device {
        let index = self.next_index;
        self.next_index += 1;
        self.devices.entry(name.into()).or_insert(Device {
            index,
            link_type: link_type.into(),
            kind: kind.map(Into::into),
            state: "unmanaged".into(),
            carrier: "carrier".into(),
            ..Device::default()
        })
    }

    pub fn reload(&mut self) {
        let mut names: Vec<String> = fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        let files: Vec<(String, String)> = names
            .into_iter()
            .filter_map(|name| {
                Some((
                    name.clone(),
                    fs::read_to_string(self.folder.join(name)).ok()?,
                ))
            })
            .collect();

        let mut netdevs = BTreeMap::new();
        for (file, text) in files.iter().filter(|file| file.0.ends_with(".netdev")) {
            if let Some(name) = value(text, "Name") {
                netdevs.entry(name.to_owned()).or_insert(self.path(file));
            }
        }
        for name in netdevs.keys() {
            if !self.devices.contains_key(name) {
                self.add(name, "wireguard", Some("wireguard"));
            }
        }

        let paths: Vec<_> = files
            .iter()
            .filter(|file| file.0.ends_with(".network"))
            .map(|(file, text)| (self.path(file), text))
            .collect();
        for (name, device) in &mut self.devices {
            device.netdev_file = netdevs.get(name).cloned();
            let matching = paths.iter().find(|(_, text)| {
                value(text, "Name").is_some_and(|pattern| {
                    pattern == name
                        || pattern
                            .strip_suffix('*')
                            .is_some_and(|start| name.starts_with(start))
                }) && (value(text, "WLANInterfaceType") != Some("ap") || device.access_point)
            });
            device.network_file = matching
                .map(|file| file.0.clone())
                .or_else(|| self.default_file.clone());
            device.state = match device.network_file {
                Some(_) => self.state_after_reload.clone(),
                None => "unmanaged".into(),
            };
        }
    }

    pub fn index_of(&self, name: &str) -> Option<i32> {
        self.devices
            .iter()
            .find(|(own, device)| *own == name || device.alternative_name.as_deref() == Some(name))
            .map(|(_, device)| device.index)
    }

    pub fn describe(&self, index: i32) -> Option<String> {
        let (name, device) = self.devices.iter().find(|entry| entry.1.index == index)?;
        let mut fields = vec![
            format!(r#""Index":{index}"#),
            format!(r#""Name":"{name}""#),
            format!(r#""Type":"{}""#, device.link_type),
            format!(r#""AdministrativeState":"{}""#, device.state),
            format!(r#""CarrierState":"{}""#, device.carrier),
        ];
        for (key, text) in [
            ("Kind", &device.kind),
            ("NetworkFile", &device.network_file),
            ("NetDevFile", &device.netdev_file),
        ] {
            if let Some(text) = text {
                fields.push(format!(r#""{key}":"{text}""#));
            }
        }
        Some(format!("{{{}}}", fields.join(",")))
    }

    /// What the kernel does when an interface is deleted.
    pub fn delete(&mut self, index: i32) {
        self.devices.retain(|_, device| device.index != index);
    }

    fn path(&self, file: &str) -> String {
        self.folder.join(file).to_str().unwrap().to_owned()
    }
}

fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
}
