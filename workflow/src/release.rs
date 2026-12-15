//! `workflow release`: a landed checks milestone pushes workflow main, pins
//! it in the dotfiles and tells Saiful.

use crate::{exit, warn};

/// `workflow release --milestone <slug> [--dry-run]`.
pub fn cmd_release(_slug: &str, _dry_run: bool) -> i32 {
    warn("release: not built yet");
    exit::FAILED
}
