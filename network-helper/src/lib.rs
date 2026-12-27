//! The system service that saves network settings for `ivaldi`.
//!
//! It runs as root and offers six narrow methods on D-Bus. The design and the threat model
//! are in `docs/NETWORK-HELPER.md`.

#![forbid(unsafe_code)]

pub mod activity;
pub mod changes;
pub mod checks;
pub mod error;
pub mod folder;
pub mod interface;
pub mod limits;
pub mod netlink;
pub mod networkd;
pub mod polkit;
pub mod service;
pub mod settings;
pub mod text;
