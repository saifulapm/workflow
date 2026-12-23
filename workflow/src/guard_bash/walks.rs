//! A walker's dev server in the trunk checkout reloaded the orchestrator's
//! review fixes mid-walk (lareys-trendsi m3-bf-bag, ebdfy m26), and a walk
//! that never said its sha left nobody sure what it saw. A walker's brief
//! says where it walks and at which commit, `WALKS: <worktree path or
//! address> at <sha>`, and that place is not the session's own checkout.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::cd::resolve;

const NO_LINE: &str = "workflow guard refused this on purpose: a walker's brief says where it walks and at which commit.\n\
Add the line WALKS: <worktree path or address> at <sha>, the address or a detached worktree at the sha it walks.";

const OWN_CHECKOUT: &str = "workflow guard refused this on purpose: the session's own checkout reloads the fixes landed there mid-walk.\n\
Name a place to walk in a detached worktree, git worktree add ~/.cache/<project>-<milestone>/walk <sha> --detach.";

/// The refusal for an Agent call's `tool_input` run from `cwd`, or None.
pub fn refusal(tool: &Value, cwd: &Path) -> Option<&'static str> {
    let prompt = tool["prompt"].as_str()?;
    if !is_walker(tool["subagent_type"].as_str(), prompt) {
        return None;
    }
    let Some(place) = walks(prompt) else {
        return Some(NO_LINE);
    };
    if place.starts_with("https://") || place.starts_with("http://") {
        return None;
    }
    let own = checkout(cwd)?;
    (checkout(&resolve(cwd, place)).as_deref() == Some(own.as_path())).then_some(OWN_CHECKOUT)
}

/// A dogfooder, or a general-purpose agent whose brief loads the dogfood
/// skill; another kind that only names the skill walks nothing.
pub(super) fn is_walker(kind: Option<&str>, prompt: &str) -> bool {
    match kind {
        Some("dogfooder") => true,
        None | Some("general-purpose") => prompt.to_lowercase().contains("dogfood skill"),
        _ => false,
    }
}

/// The place of the brief's `WALKS: <place> at <sha>` line.
fn walks(prompt: &str) -> Option<&str> {
    prompt.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("WALKS:")?;
        let (place, sha) = rest.trim().rsplit_once(" at ")?;
        (!place.trim().is_empty() && !sha.trim().is_empty()).then_some(place.trim())
    })
}

/// The checkout `path` lies in: the nearest folder at or above it that
/// holds a `.git`, a linked worktree's file or a checkout's folder.
fn checkout(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}
