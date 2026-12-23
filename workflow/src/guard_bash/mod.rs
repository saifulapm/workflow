//! `workflow guard bash`, a Claude Code PreToolUse hook for every session. It
//! refuses a Bash command that repeats a lesson's mistake, and says the safe
//! form in two lines at most. A Monitor call's command reaches the hook as a
//! Bash call too. Input it cannot read passes: a broken guard must not stop
//! the agent.

mod attach;
mod bare_commit;
mod brief;
pub(crate) mod by_path;
mod cd;
mod chain;
mod checks;
mod cited;
mod devserver;
mod env;
mod keys;
mod lint_pipe;
mod mem_text;
mod pkill;
mod playwright;
mod pnpm;
mod quota;
mod related;
mod rm;
mod sha;
mod snapshot;
mod subject;
mod suite;
mod tick;
mod tmp;
mod walks;
mod whole_suite;

use std::io::Read;
use std::path::Path;

use serde_json::Value;

use crate::exit;
use crate::guard::record;
use crate::shell::{self, Simple};

/// Claude Code blocks a tool call whose PreToolUse hook exits 2. With a deny
/// decision on stdout it shows the agent that decision's reason; one that
/// cannot read the decision shows stderr, so both carry the reason. Every
/// form of refusal reads "PreToolUse:Bash hook error: " in Claude Code
/// 2.1.318, but the decision drops the hook's own command from in front of
/// the reason. An exit 0 with a decision it rejected would run the call.
const BLOCK: i32 = 2;

/// A command line and the folder it runs in.
pub struct Call<'a> {
    pub commands: &'a [Simple],
    pub cwd: &'a Path,
    /// The subagent the call runs in, as the hook's `agent_type` names it;
    /// None in the session's own agent.
    pub agent: Option<&'a str>,
    /// The session's scratchpad, as the hook's `scratchpad_dir` names it.
    pub scratchpad: Option<&'a Path>,
}

/// Each rule's refusal for a call, or None. The first refusal is the one
/// the agent reads; those whose message counts or names something come
/// after, pnpm's, which names the command to run instead, last.
const RULES: &[fn(&Call) -> Option<&'static str>] = &[
    chain::refusal,
    pkill::refusal,
    env::refusal,
    keys::refusal,
    lint_pipe::refusal,
    attach::refusal,
    playwright::refusal,
    snapshot::refusal,
    cd::refusal,
    tmp::refusal,
    rm::refusal,
    cited::refusal,
    devserver::refusal,
    suite::refusal,
    bare_commit::refusal,
    tick::refusal,
    mem_text::refusal,
];

pub fn cmd_guard_bash() -> i32 {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return exit::OK;
    }
    let Ok(hook) = serde_json::from_str::<Value>(&input) else {
        return exit::OK;
    };
    if hook["tool_name"] != "Bash" {
        return exit::OK;
    }
    let Some(command) = hook["tool_input"]["command"].as_str() else {
        return exit::OK;
    };
    let Some(commands) = shell::commands(command) else {
        return exit::OK;
    };
    let call = Call {
        commands: &commands,
        cwd: Path::new(hook["cwd"].as_str().unwrap_or_default()),
        agent: hook["agent_type"].as_str(),
        scratchpad: hook["scratchpad_dir"].as_str().map(Path::new),
    };
    let refusal = RULES
        .iter()
        .find_map(|rule| rule(&call))
        .map(String::from)
        .or_else(|| subject::refusal(&call))
        .or_else(|| sha::refusal(&call))
        .or_else(|| related::refusal(&call))
        .or_else(|| whole_suite::refusal(&call))
        .or_else(|| pnpm::refusal(&call));
    match refusal {
        Some(reason) => {
            let code = deny(&reason);
            record("bash", command, call.cwd);
            code
        }
        None => {
            related::record(&call);
            if let Some(warning) = quota::warning(&call) {
                tell(&warning);
            }
            exit::OK
        }
    }
}

/// Put `text` in the agent's context beside the call's result. It carries no
/// decision, which would settle a permission the call still needs.
fn tell(text: &str) {
    let said = serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "additionalContext": text,
        }
    });
    println!("{said}");
}

/// `workflow guard edit`, the PreToolUse hook on Edit, Write and
/// NotebookEdit: a file changed in a checkout while its suite runs turns
/// the suite red on a change the tests never meant to see (m4 tripped a
/// stale-binary guard, m6 turned 15 shell tests red).
pub fn cmd_guard_edit() -> i32 {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return exit::OK;
    }
    let Ok(hook) = serde_json::from_str::<Value>(&input) else {
        return exit::OK;
    };
    let tool = &hook["tool_input"];
    let Some(path) = tool["file_path"]
        .as_str()
        .or(tool["notebook_path"].as_str())
    else {
        return exit::OK;
    };
    match suite::edit_refusal(Path::new(path)) {
        Some(reason) => {
            let code = deny(reason);
            let cwd = Path::new(hook["cwd"].as_str().unwrap_or_default());
            let shown = Path::new(path).strip_prefix(cwd).unwrap_or(Path::new(path));
            record("edit", &shown.to_string_lossy(), cwd);
            code
        }
        None => exit::OK,
    }
}

/// `workflow guard agent`, the PreToolUse hook on the Agent tool: a
/// walker's brief says where it walks and waits for a whole suite that
/// runs, and an implementer's brief must end
/// its VERIFY with a lint, and run no pnpm there, which its worktree's
/// linked node_modules refuses.
pub fn cmd_guard_agent() -> i32 {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return exit::OK;
    }
    let Ok(hook) = serde_json::from_str::<Value>(&input) else {
        return exit::OK;
    };
    let tool = &hook["tool_input"];
    let cwd = Path::new(hook["cwd"].as_str().unwrap_or_default());
    let refusal = walks::refusal(tool, cwd)
        .map(String::from)
        .or_else(|| whole_suite::walker_refusal(tool))
        .or_else(|| implementer_refusal(tool, cwd));
    if let Some(reason) = refusal {
        let code = deny(&reason);
        record(
            "agent",
            tool["description"].as_str().unwrap_or_default(),
            cwd,
        );
        code
    } else {
        exit::OK
    }
}

/// An implementer's brief runs no pnpm, ends its VERIFY with a lint, and
/// commits past a suite hook only the hygiene way.
fn implementer_refusal(tool: &Value, cwd: &Path) -> Option<String> {
    if tool["subagent_type"] != "implementer" {
        return None;
    }
    let prompt = tool["prompt"].as_str()?;
    brief::pnpm_refusal(prompt, cwd)
        .or_else(|| (!brief::verify_names_a_lint(prompt)).then(|| brief::no_lint_refusal(prompt)))
        .or_else(|| brief::suite_hook_refusal(prompt, cwd))
}

/// Refuse the call with `reason`, as a deny decision and on stderr.
fn deny(reason: &str) -> i32 {
    let decision = serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    });
    println!("{decision}");
    eprintln!("{reason}");
    BLOCK
}
