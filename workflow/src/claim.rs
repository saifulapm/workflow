//! Who runs a milestone of a parallel project: the branch
//! `claim/<project>-<milestone>` on origin. It is one commit on an empty
//! tree, whose message names the machine and the run. Origin takes only one
//! of two pushes that each create it, which a record synced between machines
//! with a delay cannot promise.

use crate::gitcmd::Git;
use crate::land::push;

/// Where every claim of `project` is, on origin.
fn prefix(project: &str) -> String {
    format!("refs/heads/claim/{project}-")
}

/// A claim origin holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    pub milestone: String,
    /// The claim commit, which a takeover or a drop leases on.
    pub sha: String,
}

/// The run a claim names.
#[derive(Debug, PartialEq)]
pub struct Holder {
    pub machine: String,
    pub run: String,
}

/// Every claim of `project` on origin; `Err` with git's words when origin
/// cannot be asked. A project whose name starts with this one's is listed
/// too, under a milestone no roadmap of this project holds.
pub fn list(git: &Git, project: &str) -> Result<Vec<Claim>, String> {
    let prefix = prefix(project);
    let listed = git.capture(&["ls-remote", "origin", &format!("{prefix}*")]);
    if !listed.ok {
        return Err(reason(&listed.stderr));
    }
    Ok(listed
        .text()
        .lines()
        .filter_map(|line| {
            let (sha, name) = line.split_once('\t')?;
            Some(Claim {
                milestone: name.strip_prefix(&prefix)?.to_string(),
                sha: sha.to_string(),
            })
        })
        .collect())
}

/// Claim `slug` for `run` on `machine`: the claim's sha, or `None` when
/// another run was first. `over` is the claim of a dead run to take over,
/// while origin still holds that very one.
pub fn take(
    git: &Git,
    project: &str,
    slug: &str,
    machine: &str,
    run: &str,
    over: Option<&Claim>,
) -> Result<Option<String>, String> {
    let name = format!("{}{slug}", prefix(project));
    let sha = commit(
        git,
        &format!("claim {project} {slug}"),
        &[("machine", machine), ("run", run)],
    )?;
    // An empty lease holds only while origin has no such branch.
    let held = over.map_or("", |claim| claim.sha.as_str());
    let lease = format!("--force-with-lease={name}:{held}");
    let Err(why) = push_from(git, &format!("{sha}:{name}"), &lease) else {
        return Ok(Some(sha));
    };
    // A push is refused for a lost race and for an origin that went away;
    // only a claim that changed says which.
    let now = list(git, project)?
        .into_iter()
        .find(|c| c.milestone == slug);
    if now.as_ref() != over {
        return Ok(None);
    }
    Err(why)
}

/// Delete the claim on `slug`, while it is still the one at `sha`.
pub fn drop(git: &Git, project: &str, slug: &str, sha: &str) -> Result<(), String> {
    let name = format!("{}{slug}", prefix(project));
    push_from(
        git,
        &format!(":{name}"),
        &format!("--force-with-lease={name}:{sha}"),
    )
}

/// The run that made `claim`, read from its commit.
pub fn holder(git: &Git, project: &str, claim: &Claim) -> Option<Holder> {
    let name = format!("{}{}", prefix(project), claim.milestone);
    let message = message(git, &name, &claim.sha)?;
    Some(Holder {
        machine: field(&message, "machine")?,
        run: field(&message, "run")?,
    })
}

/// A commit on an empty tree that names a run: `title`, then one `key: value`
/// line for each field. Two made in one second by runs of one name would be
/// the same commit, and the second push of it would pass as already up to
/// date, so each message carries bytes of its own.
pub fn commit(git: &Git, title: &str, fields: &[(&str, &str)]) -> Result<String, String> {
    let tree = git
        .out(&["hash-object", "-w", "-t", "tree", "/dev/null"])
        .ok_or("git cannot write an empty tree")?;
    let nonce = std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map(|text| text.trim().to_string())
        .unwrap_or_else(|_| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            format!("{}-{}", std::process::id(), now.as_nanos())
        });
    let mut message = format!("{title}\n");
    for (key, value) in fields.iter().chain(&[("nonce", nonce.as_str())]) {
        message.push_str(&format!("\n{key}: {value}"));
    }
    let made = git.capture(&[
        "-c",
        "user.name=workflow",
        "-c",
        "user.email=workflow@localhost",
        "commit-tree",
        &tree,
        "-m",
        &message,
    ]);
    if made.ok {
        Ok(made.text())
    } else {
        Err(reason(&made.stderr))
    }
}

/// The commit at `name` on origin and its message; `None` when origin has no
/// such branch, and `Err` with git's words when it cannot be asked.
pub fn read(git: &Git, name: &str) -> Result<Option<(String, String)>, String> {
    // A branch that moves between the listing and the fetch is read again.
    for _ in 0..3 {
        let listed = git.capture(&["ls-remote", "origin", name]);
        if !listed.ok {
            return Err(reason(&listed.stderr));
        }
        let text = listed.text();
        let Some(sha) = text.split_whitespace().next() else {
            return Ok(None);
        };
        if let Some(message) = message(git, name, sha) {
            return Ok(Some((sha.to_string(), message)));
        }
    }
    Err(format!("origin's {name} could not be fetched"))
}

/// The message of the commit `sha` at `name` on origin.
fn message(git: &Git, name: &str, sha: &str) -> Option<String> {
    // Two runs may fetch in one checkout, so neither writes FETCH_HEAD.
    git.quiet(&["fetch", "-q", "--no-write-fetch-head", "origin", name]);
    git.out(&["log", "-1", "--format=%B", sha])
}

/// A field [`commit`] wrote.
pub fn field(message: &str, key: &str) -> Option<String> {
    message
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .map(|value| value.trim().to_string())
}

pub fn push_from(git: &Git, refspec: &str, lease: &str) -> Result<(), String> {
    let dir = git.toplevel().ok_or("not a git checkout")?;
    push(&dir, refspec, Some(lease))
}

fn reason(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    /// A clone with an empty bare origin.
    fn clone(work: &Scratch) -> Git {
        let at = Git::at(work.path());
        assert!(at.quiet(&["init", "-q", "--bare", "origin.git"]));
        assert!(at.quiet(&["clone", "-q", "origin.git", "clone"]));
        Git::at(work.at("clone"))
    }

    #[test]
    fn the_second_of_two_claims_in_one_second_is_refused() {
        let work = Scratch::new("claim-twice");
        let git = clone(&work);
        // Ten pairs: most of them land within one second, where two commits
        // of the same words would be one commit.
        for n in 0..10 {
            let slug = format!("m{n}-a");
            let first = take(&git, "gamma", &slug, "nuc", "gamma-m", None).unwrap();
            assert!(first.is_some(), "{slug}");
            let second = take(&git, "gamma", &slug, "nuc", "gamma-m", None).unwrap();
            assert_eq!(second, None, "{slug}");
        }
    }

    #[test]
    fn a_dead_claim_is_taken_over_by_one_of_two() {
        let work = Scratch::new("claim-over");
        let git = clone(&work);
        take(&git, "gamma", "m1-a", "nuc", "dead", None).unwrap();
        let dead = list(&git, "gamma").unwrap().remove(0);

        let first = take(&git, "gamma", "m1-a", "nuc", "first", Some(&dead)).unwrap();
        let second = take(&git, "gamma", "m1-a", "nuc", "second", Some(&dead)).unwrap();

        assert!(first.is_some());
        assert_eq!(second, None);
        let now = list(&git, "gamma").unwrap().remove(0);
        assert_eq!(holder(&git, "gamma", &now).unwrap().run, "first");
    }

    #[test]
    fn a_claim_names_its_run_until_it_is_dropped() {
        let work = Scratch::new("claim-holder");
        let git = clone(&work);
        let sha = take(&git, "gamma", "m1-a", "nuc", "gamma-m1-a", None)
            .unwrap()
            .unwrap();
        let claims = list(&git, "gamma").unwrap();
        assert_eq!(
            claims,
            [Claim {
                milestone: "m1-a".to_string(),
                sha: sha.clone()
            }]
        );
        assert_eq!(
            holder(&git, "gamma", &claims[0]),
            Some(Holder {
                machine: "nuc".to_string(),
                run: "gamma-m1-a".to_string()
            })
        );

        // Only the claim that was read may be dropped.
        let other = "1".repeat(40);
        assert!(super::drop(&git, "gamma", "m1-a", &other).is_err());
        assert_eq!(list(&git, "gamma").unwrap().len(), 1);
        super::drop(&git, "gamma", "m1-a", &sha).unwrap();
        assert!(list(&git, "gamma").unwrap().is_empty());
    }
}
