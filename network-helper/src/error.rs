//! The errors a caller can get, and their D-Bus names.
//!
//! An error text names the argument or the file that is wrong. It never repeats a value,
//! which could be a key.

use zbus::DBusError;
use zbus::message::{Header, Message};
use zbus::names::ErrorName;

/// Why a call was refused or failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// polkit refused, or the user closed the prompt.
    AccessDenied,
    /// A password is needed, and the call did not allow a prompt.
    InteractiveAuthorizationRequired,
    /// The argument with this name breaks a rule.
    InvalidValue(&'static str),
    NoSuchInterface,
    WrongInterfaceType,
    ManagedElsewhere,
    UnsafeFolder,
    NotOurs,
    EditedByHand,
    AlreadyExists,
    NotFound,
    Conflict,
    Busy,
    NetworkdUnavailable,
    WriteFailed,
    ApplyFailed,
    /// The undo failed too. Holds the names of the files to look at.
    UndoFailed(String),
    NotFinished,
}

impl Error {
    fn dbus_name(&self) -> &'static str {
        match self {
            Self::AccessDenied => "org.freedesktop.DBus.Error.AccessDenied",
            Self::InteractiveAuthorizationRequired => {
                "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
            }
            Self::InvalidValue(_) => "io.nodetwo.Midgard.Network1.Error.InvalidValue",
            Self::NoSuchInterface => "io.nodetwo.Midgard.Network1.Error.NoSuchInterface",
            Self::WrongInterfaceType => "io.nodetwo.Midgard.Network1.Error.WrongInterfaceType",
            Self::ManagedElsewhere => "io.nodetwo.Midgard.Network1.Error.ManagedElsewhere",
            Self::UnsafeFolder => "io.nodetwo.Midgard.Network1.Error.UnsafeFolder",
            Self::NotOurs => "io.nodetwo.Midgard.Network1.Error.NotOurs",
            Self::EditedByHand => "io.nodetwo.Midgard.Network1.Error.EditedByHand",
            Self::AlreadyExists => "io.nodetwo.Midgard.Network1.Error.AlreadyExists",
            Self::NotFound => "io.nodetwo.Midgard.Network1.Error.NotFound",
            Self::Conflict => "io.nodetwo.Midgard.Network1.Error.Conflict",
            Self::Busy => "io.nodetwo.Midgard.Network1.Error.Busy",
            Self::NetworkdUnavailable => "io.nodetwo.Midgard.Network1.Error.NetworkdUnavailable",
            Self::WriteFailed => "io.nodetwo.Midgard.Network1.Error.WriteFailed",
            Self::ApplyFailed => "io.nodetwo.Midgard.Network1.Error.ApplyFailed",
            Self::UndoFailed(_) => "io.nodetwo.Midgard.Network1.Error.UndoFailed",
            Self::NotFinished => "io.nodetwo.Midgard.Network1.Error.NotFinished",
        }
    }

    fn text(&self) -> String {
        match self {
            Self::AccessDenied => "Not authorized".into(),
            Self::InteractiveAuthorizationRequired => {
                "A password is needed, and the call does not allow a prompt".into()
            }
            Self::InvalidValue(argument) => format!("Not a valid value: {argument}"),
            Self::NoSuchInterface => "There is no such network interface".into(),
            Self::WrongInterfaceType => "The interface is of another type".into(),
            Self::ManagedElsewhere => "Another file configures this interface".into(),
            Self::UnsafeFolder => {
                "The systemd-networkd folder is missing, is a link, or others than root can \
                 write to it"
                    .into()
            }
            Self::NotOurs => "The file does not belong to Midgard".into(),
            Self::EditedByHand => "The file was changed by hand".into(),
            Self::AlreadyExists => "The VPN or its interface exists already".into(),
            Self::NotFound => "There is nothing to remove".into(),
            Self::Conflict => "Another VPN already takes all traffic".into(),
            Self::Busy => "Too many calls are waiting".into(),
            Self::NetworkdUnavailable => "systemd-networkd is not running".into(),
            Self::WriteFailed => "The file could not be written; nothing changed".into(),
            Self::ApplyFailed => "systemd-networkd did not take the change; it was undone".into(),
            Self::UndoFailed(files) => format!(
                "systemd-networkd did not take the change, and it could not be undone. Look at: \
                 {files}"
            ),
            Self::NotFinished => "The VPN is only partly removed; try again".into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

impl std::error::Error for Error {}

impl DBusError for Error {
    fn create_reply(&self, call: &Header<'_>) -> zbus::Result<Message> {
        Message::error(call, self.name())?.build(&(self.text(),))
    }

    fn name(&self) -> ErrorName<'_> {
        ErrorName::from_static_str_unchecked(self.dbus_name())
    }

    fn description(&self) -> Option<&str> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_a_valid_dbus_error_name() {
        for error in [
            Error::AccessDenied,
            Error::InteractiveAuthorizationRequired,
            Error::InvalidValue("x"),
            Error::NoSuchInterface,
            Error::WrongInterfaceType,
            Error::ManagedElsewhere,
            Error::UnsafeFolder,
            Error::NotOurs,
            Error::EditedByHand,
            Error::AlreadyExists,
            Error::NotFound,
            Error::Conflict,
            Error::Busy,
            Error::NetworkdUnavailable,
            Error::WriteFailed,
            Error::ApplyFailed,
            Error::UndoFailed("x".into()),
            Error::NotFinished,
        ] {
            assert!(ErrorName::try_from(error.dbus_name()).is_ok(), "{error:?}");
        }
    }
}
