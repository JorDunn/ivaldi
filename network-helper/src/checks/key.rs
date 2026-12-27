//! WireGuard keys.
//!
//! Secret keys clear their memory when they go away, and never show in `Debug` output.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer};
use zbus::zvariant::{Signature, Type};
use zeroize::Zeroizing;

use crate::error::Error;

const BYTES: usize = 32;
const TEXT_LENGTH: usize = 44;

/// Text from a caller that may be a key. It is cleared after use and never shown.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for SecretText {
    fn from(text: String) -> Self {
        Self(Zeroizing::new(text))
    }
}

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

impl<'de> Deserialize<'de> for SecretText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

impl Type for SecretText {
    const SIGNATURE: &'static Signature = String::SIGNATURE;
}

/// A private or preshared key.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretKey(Zeroizing<[u8; BYTES]>);

impl SecretKey {
    /// `argument` is the name that an error text gives.
    pub fn parse(text: &str, argument: &'static str) -> Result<Self, Error> {
        decode(text).map(Self).ok_or(Error::InvalidValue(argument))
    }

    /// The key as Base64 text, for the file.
    pub fn encode(&self) -> Zeroizing<String> {
        encode(&self.0)
    }
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

/// A peer's public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey([u8; BYTES]);

impl PublicKey {
    pub fn parse(text: &str) -> Result<Self, Error> {
        decode(text)
            .map(|bytes| Self(*bytes))
            .ok_or(Error::InvalidValue("public key"))
    }

    pub fn encode(&self) -> String {
        encode(&self.0).to_string()
    }
}

/// Decodes a key written in exactly the form that `encode` gives, and that is not all zero.
fn decode(text: &str) -> Option<Zeroizing<[u8; BYTES]>> {
    if text.len() != TEXT_LENGTH {
        return None;
    }
    // One byte more than a key: the decoder asks for room for what 44 characters can hold.
    let mut buffer = Zeroizing::new([0; BYTES + 1]);
    let length = STANDARD.decode_slice(text.as_bytes(), &mut *buffer).ok()?;
    if length != BYTES {
        return None;
    }
    let mut key = Zeroizing::new([0; BYTES]);
    key.copy_from_slice(&buffer[..BYTES]);
    (key.iter().any(|byte| *byte != 0) && *encode(&key) == text).then_some(key)
}

fn encode(key: &[u8; BYTES]) -> Zeroizing<String> {
    // Room for the whole text, so that no half-written copy is left behind by a move.
    let mut text = Zeroizing::new(String::with_capacity(TEXT_LENGTH));
    STANDARD.encode_string(key, &mut text);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

    #[test]
    fn a_key_is_the_same_text_after_parsing() {
        assert_eq!(*SecretKey::parse(KEY, "k").unwrap().encode(), KEY);
        assert_eq!(PublicKey::parse(KEY).unwrap().encode(), KEY);
    }

    #[test]
    fn other_text_is_not_a_key() {
        for bad in [
            "",
            "AQID",
            // All zero.
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            // The unused last bits are set, so it does not encode back to the same text.
            "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyB=",
            // 33 bytes and 31 bytes.
            "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyAh",
            "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHw==",
            // networkd reads a value that starts with `@` as a credential name.
            "@QIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=",
            "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eH\nA=",
            "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=\n",
            // The URL-safe alphabet.
            "_-IDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=",
        ] {
            assert_eq!(
                SecretKey::parse(bad, "private key"),
                Err(Error::InvalidValue("private key")),
                "{bad:?}"
            );
            assert!(PublicKey::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn secrets_do_not_show_in_debug_output() {
        assert_eq!(
            format!("{:?}", SecretText::from(KEY.to_owned())),
            "[hidden]"
        );
        assert_eq!(
            format!("{:?}", SecretKey::parse(KEY, "k").unwrap()),
            "[hidden]"
        );
    }
}
