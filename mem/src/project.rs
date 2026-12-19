//! Project identity: which project is this working directory, and
//! what happens when the answer is "none yet".
//!
//! The ladder is: git common dir → machine-local `paths.toml` → normalized
//! origin remote matched against the store → unknown. Read verbs stop at
//! "unknown" and serve global scope; only write verbs register.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::atomic::{read_mtime, write_atomic, write_atomic_cas};
use crate::exit;
use crate::git::Checkout;
use crate::ids::ShortIds;
use crate::paths::Dirs;
use crate::store::{Store, read_dir_sorted};

/// One `projects/<id>/project.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub created: Timestamp,
    /// The command that verifies this project, set by `mem project set verify`.
    /// It lives here rather than in the checkout so the project owns its checks
    /// without the repository carrying a file about them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<String>,
    /// The root project this one lives inside, by id. Present only on a child
    /// project (`mem project add`): a monorepo's root project carries neither
    /// this nor `subdir`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Where the child lives, relative to the checkout toplevel,
    /// `/`-separated. Synced inside project.toml so a fresh machine resolves
    /// the child through the parent's remote; paths.toml stays root-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
}

impl Project {
    pub fn matches_name(&self, name: &str) -> bool {
        self.name == name
    }

    pub fn matches_alias(&self, name: &str) -> bool {
        self.aliases.iter().any(|a| a == name)
    }
}

/// Every project the store knows about. The name→id map is a derived view:
/// items carry the project NAME, so this is reconstructible from items alone.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    pub projects: Vec<Project>,
}

impl Registry {
    pub fn load(store: &Store) -> Registry {
        let mut projects = Vec::new();
        for dir in read_dir_sorted(&store.projects_dir()) {
            let toml_path = dir.join("project.toml");
            let Ok(text) = std::fs::read_to_string(&toml_path) else {
                continue;
            };
            if let Ok(p) = toml::from_str::<Project>(&text) {
                projects.push(p);
            }
        }
        projects.sort_by(|a, b| a.name.cmp(&b.name));
        Registry { projects }
    }

    pub fn by_id(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    /// A child shares its parent's remote, so a remote lookup answers with the
    /// root: the caller picks a child from the working directory, not from
    /// here. Only when no parent-less project has the remote does a child
    /// match count at all.
    pub fn by_remote(&self, remote: &str) -> Option<&Project> {
        self.projects
            .iter()
            .find(|p| p.remote.as_deref() == Some(remote) && p.parent.is_none())
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|p| p.remote.as_deref() == Some(remote))
            })
    }

    /// Among the projects sharing `remote`'s owner/repo, the one a cloud run's
    /// `cloud/<project>-<milestone>` branch names, the longest name winning
    /// (`shopify_apps` over `shop`). The hub server picks the same way.
    pub fn by_cloud_branch(&self, remote: &str, branch: &str) -> Option<&Project> {
        let wanted = owner_repo(remote)?;
        self.projects
            .iter()
            .filter(|p| p.remote.as_deref().and_then(owner_repo).as_ref() == Some(&wanted))
            .filter(|p| branch.starts_with(&format!("cloud/{}-", p.name)))
            .max_by_key(|p| p.name.len())
    }

    /// The milestone a run's `cloud/<project>-<milestone>` branch names, when
    /// the branch is project `id`'s: `cloud/shop-eu-m1` is milestone `m1` of
    /// `shop-eu`, not `eu-m1` of the `shop` in the same repository.
    pub fn cloud_milestone(&self, id: &str, branch: &str) -> Option<String> {
        let project = self.by_id(id)?;
        let slug = branch.strip_prefix(&format!("cloud/{}-", project.name))?;
        let owner = project
            .remote
            .as_deref()
            .and_then(|remote| self.by_cloud_branch(remote, branch));
        (owner.is_none_or(|p| p.name.len() <= project.name.len())
            && crate::store::is_valid_slug(slug))
        .then(|| slug.to_string())
    }

    /// The one parent-less project with `remote`'s owner/repo. A cloud VM's
    /// origin is a proxy URL, so the exact match in `by_remote` misses it.
    pub fn by_owner_repo(&self, remote: &str) -> Option<&Project> {
        let wanted = owner_repo(remote)?;
        let mut hits = self.projects.iter().filter(|p| {
            p.parent.is_none() && p.remote.as_deref().and_then(owner_repo).as_ref() == Some(&wanted)
        });
        let first = hits.next()?;
        hits.next().is_none().then_some(first)
    }

    /// A name matches a project's name first; aliases only get a say when no
    /// project owns the name outright. An alias shared by two projects is
    /// ambiguous rather than a coin flip.
    pub fn by_name(&self, name: &str) -> Result<Option<&Project>> {
        if let Some(p) = self.projects.iter().find(|p| p.matches_name(name)) {
            return Ok(Some(p));
        }
        let aliased: Vec<&Project> = self
            .projects
            .iter()
            .filter(|p| p.matches_alias(name))
            .collect();
        match aliased.len() {
            0 => Ok(None),
            1 => Ok(Some(aliased[0])),
            _ => {
                let names: Vec<&str> = aliased.iter().map(|p| p.name.as_str()).collect();
                Err(exit::coded(
                    exit::AMBIGUOUS,
                    format!(
                        "'{name}' is an alias of several projects: {}",
                        names.join(", ")
                    ),
                ))
            }
        }
    }

    pub fn name_taken(&self, name: &str) -> bool {
        self.projects.iter().any(|p| p.matches_name(name))
    }

    /// The children of a root project, i.e. the subdir projects registered
    /// inside its checkout.
    pub fn children_of(&self, root_id: &str) -> Vec<&Project> {
        self.projects
            .iter()
            .filter(|p| p.parent.as_deref() == Some(root_id))
            .collect()
    }

    /// `workflow`, then `workflow-2`, `workflow-3`… A suffixed project keeps
    /// the name it wanted as an alias, which is what makes the collision
    /// visible to doctor instead of silent.
    pub fn free_name(&self, wanted: &str) -> String {
        if !self.name_taken(wanted) {
            return wanted.to_string();
        }
        for n in 2..1000 {
            let candidate = format!("{wanted}-{n}");
            if !self.name_taken(&candidate) {
                return candidate;
            }
        }
        format!("{wanted}-{}", ulid::Ulid::generate())
    }
}

/// Machine-local `paths.toml`: project id → the checkouts of it on this
/// machine. Never synced — a path has no meaning on another machine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PathMap {
    #[serde(default)]
    pub projects: BTreeMap<String, Vec<String>>,
    /// Project id → the linked worktree it works in here, by its toplevel
    /// (`mem project worktree`). Keyed by the child, not the root: two apps
    /// of one monorepo each have their own.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub worktrees: BTreeMap<String, String>,
}

impl PathMap {
    pub fn load(path: &Path) -> PathMap {
        // A corrupt path map is a cache miss, not an error: everything in it is
        // rediscoverable from the remote or by re-registering.
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn lookup(&self, common_dir: &Path) -> Option<&str> {
        let want = common_dir.to_string_lossy();
        self.projects
            .iter()
            .find(|(_, paths)| paths.iter().any(|p| *p == want))
            .map(|(id, _)| id.as_str())
    }

    /// The checkout roots recorded for a project on this machine, in
    /// paths.toml's own order: the parent of each common dir that still
    /// exists and is named `.git`. A common dir gone from disk (the checkout
    /// was removed) or not named `.git` (a submodule's
    /// `.git/modules/<name>`, a bare repo) is left out rather than reported
    /// as a root nothing is there to serve.
    pub fn roots(&self, id: &str) -> Vec<PathBuf> {
        self.projects
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|common| {
                let common = Path::new(common);
                std::fs::metadata(common).ok()?;
                match common.file_name() {
                    Some(n) if n == ".git" => common.parent().map(PathBuf::from),
                    _ => None,
                }
            })
            .collect()
    }

    /// The worktree recorded for a project, while it is still on disk.
    pub fn worktree(&self, id: &str) -> Option<PathBuf> {
        let path = PathBuf::from(self.worktrees.get(id)?);
        path.is_dir().then_some(path)
    }

    pub fn record(&mut self, id: &str, common_dir: &Path) -> bool {
        let want = common_dir.to_string_lossy().to_string();
        let entry = self.projects.entry(id.to_string()).or_default();
        if entry.contains(&want) {
            return false;
        }
        entry.push(want);
        entry.sort();
        true
    }
}

/// Applies an edit to `paths.toml` and writes it back atomically. If someone
/// else rewrote the file in between, re-read — which merges their entries in,
/// since the edit is applied to their version — and try once more. If that also
/// races, leave their file alone: the entry we wanted to add is rediscoverable
/// on the next invocation.
pub fn update_path_map(path: &Path, edit: impl Fn(&mut PathMap)) -> Result<bool> {
    for _ in 0..2 {
        let seen = read_mtime(path);
        let mut map = PathMap::load(path);
        edit(&mut map);
        let text = toml::to_string(&map).context("serializing paths.toml")?;
        if write_atomic_cas(path, text.as_bytes(), seen)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The answer to "which project is this?".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    /// A registered project.
    Known { id: String, name: String },
    /// A git checkout the store has never seen. Reads serve global scope and
    /// say so; only a write registers it.
    UnknownRepo { name_hint: String },
    /// Not a git checkout at all: global scope, and writes need `--project`.
    NonGit,
}

impl Identity {
    pub fn id(&self) -> Option<&str> {
        match self {
            Identity::Known { id, .. } => Some(id),
            _ => None,
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Identity::Known { name, .. } => Some(name),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Read,
    Write,
}

/// Resolves the project for `cwd`. In `Mode::Write` an unregistered git
/// checkout is registered; in `Mode::Read` nothing is ever created.
pub fn resolve(
    cwd: &Path,
    store: &Store,
    dirs: &Dirs,
    explicit: Option<&str>,
    mode: Mode,
) -> Result<Identity> {
    let registry = Registry::load(store);

    if let Some(name) = explicit {
        return match registry.by_name(name)? {
            Some(p) => Ok(Identity::Known {
                id: p.id.clone(),
                name: p.name.clone(),
            }),
            None => Err(exit::not_found(format!(
                "no project named '{name}' — `mem projects` lists them"
            ))),
        };
    }

    // A non-git directory is global scope in both modes; a write there needs
    // `--project`, which the caller enforces where it knows what it is writing.
    let Some(checkout) = Checkout::detect(cwd) else {
        return Ok(Identity::NonGit);
    };

    // A cloud VM has no paths.toml and several projects may share its repo, so
    // the run's branch decides before the path map and pins nothing. It names
    // its project outright: a root's run writing in a child's folder is still
    // the root's, since the child may have a run of its own.
    if let (Some(remote), Some(branch)) = (&checkout.remote, &checkout.branch)
        && let Some(p) = registry.by_cloud_branch(remote, branch)
    {
        return Ok(Identity::Known {
            id: p.id.clone(),
            name: p.name.clone(),
        });
    }

    let map_path = dirs.paths_toml();
    let map = PathMap::load(&map_path);
    if let Some(id) = map.lookup(&checkout.common_dir)
        && let Some(p) = registry.by_id(id)
    {
        // A checkout registered before it had a remote learns one late: back
        // it into the path-bound root, in both modes, as long as no other
        // project already owns it.
        if p.remote.is_none()
            && let Some(remote) = &checkout.remote
            && registry.by_remote(remote).is_none()
        {
            let _ = set_key(store, &p.id, "remote", remote);
        }
        let p = child_for(&registry, p, &checkout, cwd).unwrap_or(p);
        return Ok(Identity::Known {
            id: p.id.clone(),
            name: p.name.clone(),
        });
    }

    if let Some(remote) = &checkout.remote
        && let Some(root) = registry.by_remote(remote)
    {
        // paths.toml stays root-only: a child is picked per working
        // directory, never pinned to the checkout.
        let root_id = root.id.clone();
        let _ = update_path_map(&map_path, |m| {
            m.record(&root_id, &checkout.common_dir);
        });
        let p = child_for(&registry, root, &checkout, cwd).unwrap_or(root);
        return Ok(Identity::Known {
            id: p.id.clone(),
            name: p.name.clone(),
        });
    }

    if let Some(remote) = &checkout.remote
        && let Some(root) = registry.by_owner_repo(remote)
    {
        let p = child_for(&registry, root, &checkout, cwd).unwrap_or(root);
        return Ok(Identity::Known {
            id: p.id.clone(),
            name: p.name.clone(),
        });
    }

    match mode {
        Mode::Read => Ok(Identity::UnknownRepo {
            name_hint: checkout.default_name(),
        }),
        Mode::Write => {
            let project = register(store, dirs, &registry, &checkout)?;
            Ok(Identity::Known {
                id: project.id,
                name: project.name,
            })
        }
    }
}

/// The last two segments of a remote, lowercased, without `.git`: a proxy's
/// `127.0.0.1/git/o/r` and `github.com/o/r` are both `o/r`. The hub server
/// applies the same rule.
fn owner_repo(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let mut parts = url.rsplit(['/', ':']).filter(|p| !p.is_empty());
    let repo = parts.next()?;
    let owner = parts.next()?;
    Some(format!("{owner}/{repo}").to_ascii_lowercase())
}

/// The child of `root` that owns `cwd`, by the deepest `subdir` that is a
/// whole-component prefix of cwd relative to the toplevel. None means the
/// root keeps it. `apps/x` does not own `apps/xy`: components, not bytes.
fn child_for<'a>(
    registry: &'a Registry,
    root: &Project,
    checkout: &Checkout,
    cwd: &Path,
) -> Option<&'a Project> {
    let cwd = crate::git::canonical(cwd);
    let rel: Vec<&std::ffi::OsStr> = cwd.strip_prefix(&checkout.toplevel).ok()?.iter().collect();
    let mut best: Option<(usize, &Project)> = None;
    for child in registry.children_of(&root.id) {
        let Some(subdir) = child.subdir.as_deref() else {
            continue;
        };
        let comps: Vec<&str> = subdir.split('/').filter(|c| !c.is_empty()).collect();
        let owns = comps.len() <= rel.len()
            && comps
                .iter()
                .zip(&rel)
                .all(|(c, r)| std::ffi::OsStr::new(c) == *r);
        if owns && best.is_none_or(|(depth, _)| comps.len() > depth) {
            best = Some((comps.len(), child));
        }
    }
    best.map(|(_, p)| p)
}

/// Creates `projects/<id>/project.toml` and records the checkout locally.
pub fn register(
    store: &Store,
    dirs: &Dirs,
    registry: &Registry,
    checkout: &Checkout,
) -> Result<Project> {
    let wanted = checkout.default_name();
    let name = registry.free_name(&wanted);
    let id = ShortIds::scan(&store.root).mint().to_string();
    let project = Project {
        id: id.clone(),
        name: name.clone(),
        remote: checkout.remote.clone(),
        // The name it wanted, kept so a collision is visible rather than silent.
        aliases: if name == wanted {
            Vec::new()
        } else {
            vec![wanted]
        },
        created: Timestamp::now(),
        verify: None,
        parent: None,
        subdir: None,
    };
    write_project(store, &project)?;
    std::fs::create_dir_all(store.project_items(&id))
        .with_context(|| format!("creating items dir for {name}"))?;
    let _ = update_path_map(&dirs.paths_toml(), |m| {
        m.record(&id, &checkout.common_dir);
    });
    Ok(project)
}

/// `apps/x/`, `./apps/x` and `apps/x` are one subdir. Absolute paths and
/// `..` are refused outright, and so is the empty result: the root is not a
/// child of itself.
pub fn normalize_subdir(raw: &str) -> Result<String> {
    if Path::new(raw).is_absolute() {
        return Err(exit::usage(format!(
            "'{raw}' is absolute — name the directory relative to the checkout toplevel"
        )));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(exit::usage(format!(
                    "'{raw}' leaves the checkout — no '..' in a subdir"
                )));
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return Err(exit::usage(
            "the toplevel already is the root project — name a subdirectory".to_string(),
        ));
    }
    Ok(parts.join("/"))
}

/// Registers `subdir` of the checkout as a child of `root`: same remote,
/// parent set, no paths.toml entry — a child is found from the working
/// directory through its parent, never pinned to a path.
pub fn register_child(
    store: &Store,
    registry: &Registry,
    root: &Project,
    checkout: &Checkout,
    subdir: &str,
    wanted_name: Option<&str>,
) -> Result<Project> {
    let subdir = normalize_subdir(subdir)?;
    if !checkout.toplevel.join(&subdir).is_dir() {
        return Err(exit::not_found(format!(
            "no directory '{subdir}' under {}",
            checkout.toplevel.display()
        )));
    }
    if let Some(taken) = registry
        .children_of(&root.id)
        .into_iter()
        .find(|c| c.subdir.as_deref() == Some(subdir.as_str()))
    {
        return Err(exit::usage(format!(
            "'{subdir}' is already the project '{}'",
            taken.name
        )));
    }
    let wanted = wanted_name
        .map(str::to_string)
        .unwrap_or_else(|| subdir.rsplit('/').next().unwrap_or(&subdir).to_string());
    let name = registry.free_name(&wanted);
    let project = Project {
        id: ShortIds::scan(&store.root).mint().to_string(),
        name: name.clone(),
        remote: root.remote.clone(),
        aliases: if name == wanted {
            Vec::new()
        } else {
            vec![wanted]
        },
        created: Timestamp::now(),
        verify: None,
        parent: Some(root.id.clone()),
        subdir: Some(subdir),
    };
    write_project(store, &project)?;
    std::fs::create_dir_all(store.project_items(&project.id))
        .with_context(|| format!("creating items dir for {name}"))?;
    Ok(project)
}

pub fn write_project(store: &Store, project: &Project) -> Result<PathBuf> {
    let path = store.project_toml(&project.id);
    let text = toml::to_string(project).context("serializing project.toml")?;
    write_atomic(&path, text.as_bytes())?;
    Ok(path)
}

/// One `mem project set <key> "<value>"` — the verification command, the
/// hygiene exemptions, and whatever else the project comes to own.
///
/// The edit goes through the parsed document rather than through `Project`, so
/// a key a later version of mem writes and this one has never heard of survives
/// the write instead of being silently dropped.
pub fn set_key(store: &Store, project_id: &str, key: &str, value: &str) -> Result<PathBuf> {
    let path = store.project_toml(project_id);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading {}", path.display()))
        .map_err(|e| exit::store_error(format!("{e:#}")))?;
    let mut doc: toml::Table = toml::from_str(&text)
        .map_err(|e| exit::store_error(format!("{} is not valid toml: {e}", path.display())))?;
    doc.insert(key.to_string(), toml::Value::String(value.to_string()));
    let out = toml::to_string(&doc).context("serializing project.toml")?;
    write_atomic(&path, out.as_bytes())?;
    Ok(path)
}

/// Insert several keys in one write of project.toml, so a sync never carries
/// one without the others.
pub fn set_keys(store: &Store, project_id: &str, pairs: &[(&str, &str)]) -> Result<PathBuf> {
    let path = store.project_toml(project_id);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading {}", path.display()))
        .map_err(|e| exit::store_error(format!("{e:#}")))?;
    let mut doc: toml::Table = toml::from_str(&text)
        .map_err(|e| exit::store_error(format!("{} is not valid toml: {e}", path.display())))?;
    for (key, value) in pairs {
        doc.insert(key.to_string(), toml::Value::String(value.to_string()));
    }
    let out = toml::to_string(&doc).context("serializing project.toml")?;
    write_atomic(&path, out.as_bytes())?;
    Ok(path)
}

/// Name `project_id` `new`, its old names kept as aliases. Through the
/// parsed document, as `set_key` writes, so a key this mem does not know
/// survives.
pub fn rename(store: &Store, project_id: &str, new: &str) -> Result<PathBuf> {
    let path = store.project_toml(project_id);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading {}", path.display()))
        .map_err(|e| exit::store_error(format!("{e:#}")))?;
    let mut doc: toml::Table = toml::from_str(&text)
        .map_err(|e| exit::store_error(format!("{} is not valid toml: {e}", path.display())))?;
    let old = doc.get("name").and_then(|v| v.as_str()).map(str::to_string);
    let mut aliases: Vec<String> = doc
        .get("aliases")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if let Some(old) = old.filter(|old| !aliases.contains(old)) {
        aliases.push(old);
    }
    aliases.retain(|a| a != new);
    doc.insert("name".to_string(), toml::Value::String(new.to_string()));
    doc.insert(
        "aliases".to_string(),
        toml::Value::Array(aliases.into_iter().map(toml::Value::String).collect()),
    );
    let out = toml::to_string(&doc).context("serializing project.toml")?;
    write_atomic(&path, out.as_bytes())?;
    Ok(path)
}

/// Label every item of `project_id` that names it otherwise with `name`,
/// and answer how many were rewritten. Nothing else in an item changes, not
/// even `modified`: the item says what it said.
pub fn relabel_items(store: &Store, project_id: &str, name: &str) -> Result<usize> {
    let mut rewritten = 0;
    for path in crate::store::item_files_in(&store.project_items(project_id)) {
        let mut item = crate::store::read_item(&path)?;
        if item
            .meta
            .project
            .as_deref()
            .is_none_or(|label| label == name)
        {
            continue;
        }
        item.meta.project = Some(name.to_string());
        write_atomic(&path, &item.to_bytes()?)?;
        rewritten += 1;
    }
    Ok(rewritten)
}

/// Drop a key `set_key` wrote. Answers with the path and whether the key was
/// there to drop: clearing what was never set is not an error, and the caller
/// says which it was.
pub fn unset_key(store: &Store, project_id: &str, key: &str) -> Result<(PathBuf, bool)> {
    let path = store.project_toml(project_id);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading {}", path.display()))
        .map_err(|e| exit::store_error(format!("{e:#}")))?;
    let mut doc: toml::Table = toml::from_str(&text)
        .map_err(|e| exit::store_error(format!("{} is not valid toml: {e}", path.display())))?;
    let had = doc.remove(key).is_some();
    if had {
        let out = toml::to_string(&doc).context("serializing project.toml")?;
        write_atomic(&path, out.as_bytes())?;
    }
    Ok((path, had))
}

/// Whether the project runs several milestones at once, each with a
/// checklist, a handoff and a runner of its own.
pub fn is_parallel(store: &Store, project_id: &str) -> bool {
    declared(store, project_id, "parallel").as_deref() == Some("on")
}

/// One milestone's runner in a parallel project, a file of its own: two
/// machines starting two milestones in the same second would lose one of the
/// writes in project.toml, which is rewritten whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Runner {
    pub machine: String,
    pub id: String,
    pub since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

pub fn write_runner(store: &Store, id: &str, slug: &str, runner: &Runner) -> Result<PathBuf> {
    let path = store.run_runner(id, slug);
    let text = toml::to_string(runner).context("serializing the runner")?;
    write_atomic(&path, text.as_bytes())?;
    Ok(path)
}

/// Every milestone's runner, by milestone; none in a project that is not
/// parallel.
pub fn runners(store: &Store, project_id: &str) -> Vec<(String, Runner)> {
    if !is_parallel(store, project_id) {
        return Vec::new();
    }
    let mut out: Vec<(String, Runner)> = read_dir_sorted(&store.runs_dir(project_id))
        .iter()
        .filter_map(|path| {
            let slug = path.file_name()?.to_str()?.strip_suffix(".toml")?;
            let runner = toml::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
            crate::store::is_valid_slug(slug).then(|| (slug.to_string(), runner))
        })
        .collect();
    // By slug, not by file name: `m1-auth.toml` sorts before `m1.toml`.
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A choice this project declared with `mem project set <key>`, or a key an
/// older mem wrote.
///
/// Read straight out of the document, which is also how `set_key` writes it,
/// so there is nothing here for `Project` to model. Anything unreadable reads as no
/// choice, and the caller falls back to its default.
pub fn declared(store: &Store, project_id: &str, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(store.project_toml(project_id)).ok()?;
    let doc: toml::Table = toml::from_str(&text).ok()?;
    doc.get(key)?.as_str().map(str::to_string)
}
