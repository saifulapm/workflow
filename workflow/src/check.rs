//! `workflow check`: the standing milestone checks-next, which builds the
//! Checks workflow's lessons name.

use crate::{exit, warn};

/// `workflow check add <heading>`.
pub fn cmd_check_add(_heading: &str) -> i32 {
    warn("check add: not built yet");
    exit::FAILED
}
