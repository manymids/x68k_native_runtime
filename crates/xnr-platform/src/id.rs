//! Validated opaque identifiers for the XNR HLE Service Platform.
//!
//! Identifiers never contain path separators (`/` or `\`) or drive colons (`:`),
//! matching `xnr-observe`'s rule that host paths must never leak into logs or
//! contracts.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    Empty,
    TooLong { max: usize },
    InvalidFormat(&'static str),
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "identifier must not be empty"),
            Self::TooLong { max } => write!(f, "identifier exceeds max length {max}"),
            Self::InvalidFormat(msg) => write!(f, "invalid identifier: {msg}"),
        }
    }
}

impl std::error::Error for IdError {}

fn is_opaque_token(s: &str, max: usize) -> Result<(), IdError> {
    if s.is_empty() {
        return Err(IdError::Empty);
    }
    if s.len() > max {
        return Err(IdError::TooLong { max });
    }
    let bytes = s.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() {
        return Err(IdError::InvalidFormat(
            "must start with an ASCII alphanumeric character",
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(IdError::InvalidFormat(
            "only ASCII alphanumeric, '.', '_', '-' are allowed",
        ));
    }
    Ok(())
}

macro_rules! validated_string_id {
    ($name:ident, $validator:expr) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
                let s = value.into();
                ($validator)(&s)?;
                Ok(Self(s))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let s = String::deserialize(deserializer)?;
                Self::new(s).map_err(serde::de::Error::custom)
            }
        }
    };
}

fn validate_vm_id(s: &str) -> Result<(), IdError> {
    if s.is_empty() {
        return Err(IdError::Empty);
    }
    if s.len() > 64 {
        return Err(IdError::TooLong { max: 64 });
    }
    let bytes = s.as_bytes();
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return Err(IdError::InvalidFormat(
            "vm_id must start with lowercase ASCII letter or digit",
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return Err(IdError::InvalidFormat(
            "vm_id allows only lowercase ASCII, digits, '_', '-'",
        ));
    }
    Ok(())
}

fn validate_service_id(s: &str) -> Result<(), IdError> {
    if s.is_empty() {
        return Err(IdError::Empty);
    }
    if s.len() > 128 {
        return Err(IdError::TooLong { max: 128 });
    }
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() < 2 {
        return Err(IdError::InvalidFormat(
            "service_id must have at least two dot-separated segments (e.g. vm.app.run)",
        ));
    }
    for part in parts {
        let bytes = part.as_bytes();
        if bytes.is_empty() || !bytes[0].is_ascii_lowercase() {
            return Err(IdError::InvalidFormat(
                "each service_id segment must start with a lowercase ASCII letter",
            ));
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
        {
            return Err(IdError::InvalidFormat(
                "service_id segments allow only lowercase ASCII, digits, '_'",
            ));
        }
    }
    Ok(())
}

fn validate_capability(s: &str) -> Result<(), IdError> {
    if s.is_empty() {
        return Err(IdError::Empty);
    }
    if s.len() > 128 {
        return Err(IdError::TooLong { max: 128 });
    }
    let parts: Vec<&str> = s.split('.').collect();
    if parts[0].is_empty() || !parts[0].as_bytes()[0].is_ascii_lowercase() {
        return Err(IdError::InvalidFormat(
            "capability must start with a lowercase ASCII letter",
        ));
    }
    for part in parts {
        if part.is_empty() {
            return Err(IdError::InvalidFormat("empty capability segment"));
        }
        if part == "*" {
            continue;
        }
        if !part
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(IdError::InvalidFormat(
                "capability segments allow only lowercase ASCII, digits, '_', or '*'",
            ));
        }
    }
    Ok(())
}

validated_string_id!(VmId, validate_vm_id);
validated_string_id!(ServiceId, validate_service_id);
validated_string_id!(JobId, |s: &str| is_opaque_token(s, 128));
validated_string_id!(CorrelationId, |s: &str| is_opaque_token(s, 128));
validated_string_id!(CallId, |s: &str| is_opaque_token(s, 128));
validated_string_id!(EnvId, |s: &str| is_opaque_token(s, 64));
validated_string_id!(Capability, validate_capability);

/// Strict `MAJOR.MINOR.PATCH` semantic version without leading zeros.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn parse(s: &str) -> Result<Self, IdError> {
        let mut parts = s.split('.');
        let parse_part = |part: Option<&str>| -> Result<u32, IdError> {
            let p = part.ok_or(IdError::InvalidFormat("expected MAJOR.MINOR.PATCH"))?;
            if p.is_empty() || (p.len() > 1 && p.starts_with('0')) {
                return Err(IdError::InvalidFormat(
                    "version component must not be empty or have leading zeros",
                ));
            }
            p.parse::<u32>()
                .map_err(|_| IdError::InvalidFormat("version component must be u32"))
        };
        let major = parse_part(parts.next())?;
        let minor = parse_part(parts.next())?;
        let patch = parse_part(parts.next())?;
        if parts.next().is_some() {
            return Err(IdError::InvalidFormat("expected exactly three components"));
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }

    /// Directory name used under `registry/<service_id>/`.
    pub fn registry_dir_name(self) -> String {
        format!("v{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Serialize for SemVer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for SemVer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}
