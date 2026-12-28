//! The identifiers. A name or a path never identifies a project.

use serde::{Deserialize, Serialize};

use crate::error::PmemError;

/// A canonical UUIDv7: 36 characters, lowercase, hyphenated. The bytes are safe as a path part.
fn is_uuid_v7(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'7',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident, $label:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn parse(s: &str) -> Result<Self, PmemError> {
                if is_uuid_v7(s) { Ok(Self(s.to_owned())) } else { Err(PmemError::BadId($label)) }
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = PmemError;

            fn try_from(s: String) -> Result<Self, PmemError> {
                Self::parse(&s)
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }
    };
}

uuid_id!(
    /// `project_uuid` of the `.fcproj` (ADR 0024).
    ProjectUuid,
    "project_uuid"
);
uuid_id!(
    /// The one memory space of a project, given out by `pmem.registry`.
    MemorySpaceUuid,
    "memory_space_uuid"
);
uuid_id!(
    /// One memory record.
    RecordId,
    "record_id"
);
