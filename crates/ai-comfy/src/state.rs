//! State of the managed ComfyUI install.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    NotInstalled,
    Approved,
    Installing,
    Ready,
    Broken,
}

impl InstallState {
    /// Allowed moves. `Broken` and `Ready` go back through `Approved` (repair, reinstall).
    pub fn can_move_to(self, next: InstallState) -> bool {
        use InstallState::*;
        matches!(
            (self, next),
            (NotInstalled, Approved)
                | (Approved, Installing)
                | (Installing, Ready)
                | (Installing, Broken)
                | (Installing, Approved)
                | (Ready, Broken)
                | (Ready, Approved)
                | (Broken, Approved)
                | (Approved, NotInstalled)
        )
    }

    /// Only a ready install may be started.
    pub fn usable(self) -> bool {
        self == InstallState::Ready
    }
}
