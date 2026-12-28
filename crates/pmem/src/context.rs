//! [`ProjectContext`]: the ticket every memory operation needs.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::PmemError;
use crate::id::{MemorySpaceUuid, ProjectUuid};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceState {
    Active,
    /// A known project turned up at a second path and the user has not said moved or copied.
    AwaitingUser,
}

/// One row of `pmem.registry`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceEntry {
    pub memory_space_uuid: MemorySpaceUuid,
    pub project_uuid: ProjectUuid,
    pub state: SpaceState,
}

/// A project checked against the registry. The only way to get one is [`ProjectContext::verify`],
/// and there is no default: an operation without a context does not exist.
///
/// This guards against programming errors, not against hostile code in the same process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectContext {
    project: ProjectUuid,
    space: MemorySpaceUuid,
}

impl ProjectContext {
    /// `project` comes from the open project file, `entry` is what the registry returned for it.
    pub fn verify(project: &ProjectUuid, entry: Option<&SpaceEntry>) -> Result<Self, PmemError> {
        let entry = entry.ok_or(PmemError::UnknownProject)?;
        if entry.project_uuid != *project {
            return Err(PmemError::ForeignSpace);
        }
        if entry.state != SpaceState::Active {
            return Err(PmemError::SpaceUnresolved);
        }
        Ok(Self { project: project.clone(), space: entry.memory_space_uuid.clone() })
    }

    pub fn project(&self) -> &ProjectUuid {
        &self.project
    }

    pub fn space(&self) -> &MemorySpaceUuid {
        &self.space
    }

    /// Refuses anything read from another space (every row is checked again after a query).
    pub fn check(&self, project: &ProjectUuid, space: &MemorySpaceUuid) -> Result<(), PmemError> {
        if *project == self.project && *space == self.space { Ok(()) } else { Err(PmemError::CrossSpace) }
    }

    /// `<data_home>/cfa4/project-memory/<memory_space_uuid>`. `data_home` (`$XDG_DATA_HOME`) must
    /// be absolute without `..`. Symlinks are the caller's to check: this function does no I/O.
    pub fn memory_dir(&self, data_home: &Path) -> Result<PathBuf, PmemError> {
        if !data_home.is_absolute() || data_home.components().any(|c| c == Component::ParentDir) {
            return Err(PmemError::Invalid("data directory"));
        }
        Ok(data_home.join("cfa4").join("project-memory").join(self.space.as_str()))
    }
}
