use crate::port::{FetchOutcome, GitError, GitPort, WorktreeInfo};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const ORIGIN_REMOTE: &str = "origin";
const FETCH_REFSPEC: &str = "+refs/heads/*:refs/remotes/origin/*";

/// gix-backed adapter — never shells out to `git`.
pub struct GixGitAdapter;

impl GixGitAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for GixGitAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl GitPort for GixGitAdapter {
    fn init_bare(&self, path: &Path) -> Result<PathBuf, GitError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| GitError::msg(e.to_string()))?;
        }
        let repo = gix::init_bare(path).map_err(|e| GitError::msg(e.to_string()))?;
        seed_empty_main(&repo)?;
        Ok(repo.path().to_owned())
    }

    fn clone_bare(&self, url: &str, bare_path: &Path) -> Result<PathBuf, GitError> {
        if bare_path.exists() {
            return Err(GitError::msg(format!(
                "bare path already exists: {}",
                bare_path.display()
            )));
        }
        if let Some(parent) = bare_path.parent() {
            fs::create_dir_all(parent).map_err(|e| GitError::msg(e.to_string()))?;
        }
        let parsed = gix::Url::from_bytes(url.as_bytes().into())
            .map_err(|e| GitError::msg(format!("parse url: {e}")))?;
        let mut prepare = gix::prepare_clone_bare(parsed, bare_path)
            .map_err(|e| GitError::msg(format!("prepare_clone_bare: {e}")))?;
        let (repo, _outcome) = prepare
            .fetch_only(gix::progress::Discard, &gix::interrupt::IS_INTERRUPTED)
            .map_err(|e| GitError::msg(format!("clone fetch: {e}")))?;
        if !repo.is_bare() {
            return Err(GitError::msg(format!(
                "clone did not produce a bare repo at {}",
                bare_path.display()
            )));
        }
        self.ensure_head_branch(bare_path)?;
        self.ensure_origin(bare_path, url)?;
        self.ensure_fetch_refspec(bare_path)?;
        Ok(bare_path.to_path_buf())
    }

    fn ensure_origin(&self, bare: &Path, url: &str) -> Result<(), GitError> {
        let config_path = bare.join("config");
        let content = read_config_file(&config_path)?;
        let updated = upsert_remote_origin(&content, url)?;
        write_file(&config_path, updated)?;
        self.ensure_fetch_refspec(bare)
    }

    fn ensure_fetch_refspec(&self, bare: &Path) -> Result<(), GitError> {
        let config_path = bare.join("config");
        let content = read_config_file(&config_path)?;
        let updated = upsert_remote_fetch(&content, FETCH_REFSPEC)?;
        write_file(&config_path, updated)
    }

    fn ensure_head_branch(&self, bare: &Path) -> Result<String, GitError> {
        let repo = gix::open(bare).map_err(|e| GitError::msg(format!("open bare: {e}")))?;
        ensure_head_branch_repo(&repo)?;
        head_branch_short_name(&repo)
    }

    fn fetch_origin(&self, bare: &Path) -> Result<FetchOutcome, GitError> {
        let repo = gix::open(bare).map_err(|e| GitError::msg(format!("open bare: {e}")))?;
        let remote = repo
            .find_remote(ORIGIN_REMOTE)
            .map_err(|e| GitError::msg(format!("find remote origin: {e}")))?;

        let connection = remote
            .connect(gix::remote::Direction::Fetch)
            .map_err(|e| GitError::msg(format!("connect origin: {e}")))?;

        let prepare = connection
            .prepare_fetch(gix::progress::Discard, gix::remote::ref_map::Options::default())
            .map_err(|e| GitError::msg(format!("prepare fetch: {e}")))?;

        prepare
            .with_reflog_message(gix::remote::fetch::RefLogMessage::Prefixed {
                action: "fetch".into(),
            })
            .receive(gix::progress::Discard, &gix::interrupt::IS_INTERRUPTED)
            .map_err(|e| GitError::msg(format!("fetch: {e}")))?;

        let repo = gix::open(bare).map_err(|e| GitError::msg(format!("reopen bare: {e}")))?;
        sync_local_branches_from_remote(&repo, ORIGIN_REMOTE)?;

        let head_branch = self.ensure_head_branch(bare)?;
        Ok(FetchOutcome {
            remote: ORIGIN_REMOTE.to_string(),
            head_branch,
        })
    }

    fn add_worktree(
        &self,
        bare: &Path,
        worktree_path: &Path,
        ref_name: &str,
    ) -> Result<PathBuf, GitError> {
        let bare = bare.canonicalize().unwrap_or_else(|_| bare.to_path_buf());
        let repo = gix::open(&bare).map_err(|e| GitError::msg(format!("open bare: {e}")))?;

        if worktree_path.exists()
            && worktree_path
                .read_dir()
                .map(|mut d| d.next().is_some())
                .unwrap_or(false)
        {
            return Err(GitError::msg(format!(
                "worktree path not empty: {}",
                worktree_path.display()
            )));
        }

        let branch_ref = resolve_branch_ref(&repo, ref_name)?;
        let branch_short = short_branch_name(&branch_ref);
        if self.branch_checked_out_elsewhere(&bare, &branch_short, None)? {
            return Err(GitError::msg(format!(
                "branch {branch_short} is already checked out in another worktree"
            )));
        }

        fs::create_dir_all(worktree_path).map_err(|e| GitError::msg(e.to_string()))?;

        let name = worktree_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| GitError::msg("invalid worktree path"))?;

        let wt_git_dir = bare.join("worktrees").join(name);
        fs::create_dir_all(&wt_git_dir).map_err(|e| GitError::msg(e.to_string()))?;

        let mut head = repo
            .find_reference(&branch_ref)
            .or_else(|_| repo.find_reference("HEAD"))
            .map_err(|e| GitError::msg(format!("resolve ref {ref_name}: {e}")))?;
        let id = head
            .peel_to_id_in_place()
            .map_err(|e| GitError::msg(format!("peel: {e}")))?;
        let commit = repo
            .find_object(id)
            .map_err(|e| GitError::msg(format!("object: {e}")))?
            .peel_to_commit()
            .map_err(|e| GitError::msg(format!("commit: {e}")))?;
        let tree_id = commit.tree_id().map_err(|e| GitError::msg(e.to_string()))?;

        let abs_wt = worktree_path
            .canonicalize()
            .unwrap_or_else(|_| worktree_path.to_path_buf());
        write_file(
            &wt_git_dir.join("gitdir"),
            format!("{}\n", abs_wt.join(".git").display()),
        )?;
        write_file(&wt_git_dir.join("commondir"), "../..\n")?;
        write_file(&wt_git_dir.join("HEAD"), format!("ref: {branch_ref}\n"))?;

        write_file(
            &worktree_path.join(".git"),
            format!("gitdir: {}\n", wt_git_dir.display()),
        )?;

        checkout_tree_to(&repo, tree_id.detach(), worktree_path)?;

        Ok(abs_wt)
    }

    fn create_branch(
        &self,
        bare: &Path,
        new_branch: &str,
        from_ref: &str,
    ) -> Result<(), GitError> {
        let repo = gix::open(bare).map_err(|e| GitError::msg(format!("open bare: {e}")))?;
        let branch_ref = normalize_branch_ref(new_branch);
        if repo.find_reference(&branch_ref).is_ok() {
            return Err(GitError::msg(format!(
                "branch already exists: {}",
                short_branch_name(&branch_ref)
            )));
        }
        let from_ref_name = resolve_branch_ref(&repo, from_ref)?;
        let mut from = repo
            .find_reference(&from_ref_name)
            .map_err(|e| GitError::msg(format!("resolve from_ref {from_ref}: {e}")))?;
        let oid = from
            .peel_to_id_in_place()
            .map_err(|e| GitError::msg(format!("peel from_ref: {e}")))?
            .detach();
        repo.reference(
            branch_ref.as_str(),
            oid,
            gix::refs::transaction::PreviousValue::MustNotExist,
            format!("branch: created from {from_ref_name}"),
        )
        .map_err(|e| GitError::msg(format!("create branch: {e}")))?;
        Ok(())
    }

    fn checkout_worktree_branch(
        &self,
        worktree_path: &Path,
        branch: &str,
    ) -> Result<(), GitError> {
        let abs_wt = worktree_path
            .canonicalize()
            .map_err(|e| GitError::msg(format!("canonicalize worktree: {e}")))?;
        let wt_repo =
            gix::open(&abs_wt).map_err(|e| GitError::msg(format!("open worktree: {e}")))?;
        let wt_git_dir = wt_repo.path().to_path_buf();
        let bare = wt_git_dir
            .parent()
            .and_then(|p| p.parent())
            .ok_or_else(|| GitError::msg("invalid worktree gitdir layout"))?
            .to_path_buf();

        let branch_ref = normalize_branch_ref(branch);
        let branch_short = short_branch_name(&branch_ref);
        if self.branch_checked_out_elsewhere(&bare, &branch_short, Some(&abs_wt))? {
            return Err(GitError::msg(format!(
                "branch {branch_short} is checked out in another worktree"
            )));
        }

        let bare_repo =
            gix::open(&bare).map_err(|e| GitError::msg(format!("open bare: {e}")))?;
        let mut head = bare_repo
            .find_reference(&branch_ref)
            .map_err(|e| GitError::msg(format!("branch not found: {branch_short}: {e}")))?;
        let id = head
            .peel_to_id_in_place()
            .map_err(|e| GitError::msg(format!("peel branch: {e}")))?;
        let commit = bare_repo
            .find_object(id)
            .map_err(|e| GitError::msg(format!("object: {e}")))?
            .peel_to_commit()
            .map_err(|e| GitError::msg(format!("commit: {e}")))?;
        let tree_id = commit.tree_id().map_err(|e| GitError::msg(e.to_string()))?;

        write_file(&wt_git_dir.join("HEAD"), format!("ref: {branch_ref}\n"))?;
        checkout_tree_to(&bare_repo, tree_id.detach(), &abs_wt)
    }

    fn list_worktrees(&self, bare: &Path) -> Result<Vec<WorktreeInfo>, GitError> {
        let bare = bare.canonicalize().unwrap_or_else(|_| bare.to_path_buf());
        let worktrees_dir = bare.join("worktrees");
        if !worktrees_dir.is_dir() {
            return Ok(Vec::new());
        }

        let mut out = Vec::new();
        for entry in fs::read_dir(&worktrees_dir).map_err(|e| GitError::msg(e.to_string()))? {
            let entry = entry.map_err(|e| GitError::msg(e.to_string()))?;
            if !entry.file_type().map_err(|e| GitError::msg(e.to_string()))?.is_dir() {
                continue;
            }
            let name = entry
                .file_name()
                .to_str()
                .ok_or_else(|| GitError::msg("invalid worktree name"))?
                .to_string();
            let meta_dir = entry.path();
            let wt_path = read_worktree_path_from_gitdir(&meta_dir.join("gitdir"))?;
            let branch = read_head_branch(&meta_dir.join("HEAD"));
            let deleted = !wt_path.is_dir();
            out.push(WorktreeInfo {
                name,
                path: wt_path.display().to_string(),
                branch,
                deleted,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn prune_deleted_worktrees(&self, bare: &Path) -> Result<Vec<String>, GitError> {
        let worktrees = self.list_worktrees(bare)?;
        let bare = bare.canonicalize().unwrap_or_else(|_| bare.to_path_buf());
        let mut pruned = Vec::new();
        for wt in worktrees {
            if !wt.deleted {
                continue;
            }
            let meta_dir = bare.join("worktrees").join(&wt.name);
            if meta_dir.exists() {
                fs::remove_dir_all(&meta_dir).map_err(|e| GitError::msg(e.to_string()))?;
            }
            pruned.push(wt.name);
        }
        Ok(pruned)
    }

    fn branch_checked_out_elsewhere(
        &self,
        bare: &Path,
        branch: &str,
        except_path: Option<&Path>,
    ) -> Result<bool, GitError> {
        let target = short_branch_name(&normalize_branch_ref(branch));
        let except = except_path.map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        for wt in self.list_worktrees(bare)? {
            if wt.deleted {
                continue;
            }
            if wt.branch.as_deref() != Some(target.as_str()) {
                continue;
            }
            let wt_path = PathBuf::from(&wt.path);
            let canon = wt_path.canonicalize().unwrap_or(wt_path);
            if except.as_ref() == Some(&canon) {
                continue;
            }
            return Ok(true);
        }
        Ok(false)
    }
}

fn read_config_file(path: &Path) -> Result<String, GitError> {
    if path.exists() {
        fs::read_to_string(path).map_err(|e| GitError::msg(e.to_string()))
    } else {
        Ok(String::new())
    }
}

fn upsert_remote_origin(config: &str, url: &str) -> Result<String, GitError> {
    upsert_remote_section(config, Some(url), None)
}

fn upsert_remote_fetch(config: &str, fetch: &str) -> Result<String, GitError> {
    upsert_remote_section(config, None, Some(fetch))
}

fn upsert_remote_section(
    config: &str,
    url: Option<&str>,
    fetch: Option<&str>,
) -> Result<String, GitError> {
    const SECTION: &str = r#"[remote "origin"]"#;
    let lines: Vec<String> = config.lines().map(String::from).collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut found_section = false;
    let mut url_set = false;
    let mut fetch_set = false;

    while i < lines.len() {
        let line = &lines[i];
        if line.trim() == SECTION {
            found_section = true;
            out.push(line.clone());
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with('[') {
                let l = &lines[i];
                let trimmed = l.trim();
                if trimmed.starts_with("url") {
                    if let Some(u) = url {
                        out.push(format!("\turl = {u}"));
                        url_set = true;
                    } else {
                        out.push(l.clone());
                        url_set = true;
                    }
                } else if trimmed.starts_with("fetch") {
                    if let Some(f) = fetch {
                        out.push(format!("\tfetch = {f}"));
                        fetch_set = true;
                    } else {
                        out.push(l.clone());
                        fetch_set = true;
                    }
                } else {
                    out.push(l.clone());
                }
                i += 1;
            }
            if let Some(u) = url {
                if !url_set {
                    out.push(format!("\turl = {u}"));
                }
            }
            if let Some(f) = fetch {
                if !fetch_set {
                    out.push(format!("\tfetch = {f}"));
                }
            }
            continue;
        }
        out.push(line.clone());
        i += 1;
    }

    if !found_section {
        if !out.is_empty() && !out.last().map(|l| l.is_empty()).unwrap_or(true) {
            out.push(String::new());
        }
        out.push(SECTION.to_string());
        if let Some(u) = url {
            out.push(format!("\turl = {u}"));
        }
        if let Some(f) = fetch {
            out.push(format!("\tfetch = {f}"));
        } else if url.is_some() {
            out.push(format!("\tfetch = {FETCH_REFSPEC}"));
        }
    }

    let mut result = out.join("\n");
    if !result.is_empty() && !result.ends_with('\n') {
        result.push('\n');
    }
    Ok(result)
}

fn read_worktree_path_from_gitdir(gitdir_path: &Path) -> Result<PathBuf, GitError> {
    let content = fs::read_to_string(gitdir_path)
        .map_err(|e| GitError::msg(format!("read gitdir {}: {e}", gitdir_path.display())))?;
    let git_file = content.trim();
    let git_path = PathBuf::from(git_file);
    git_path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| GitError::msg(format!("invalid gitdir path: {git_file}")))
}

fn read_head_branch(head_path: &Path) -> Option<String> {
    let content = fs::read_to_string(head_path).ok()?;
    let trimmed = content.trim();
    if let Some(rest) = trimmed.strip_prefix("ref: ") {
        return Some(short_branch_name(rest.trim()));
    }
    None
}

fn head_branch_short_name(repo: &gix::Repository) -> Result<String, GitError> {
    if let Ok(head) = repo.head() {
        if let Some(name) = head.referent_name() {
            return Ok(short_branch_name(name.as_bstr().to_string().as_str()));
        }
    }
    if repo.find_reference("refs/heads/main").is_ok() {
        return Ok("main".to_string());
    }
    if repo.find_reference("refs/heads/master").is_ok() {
        return Ok("master".to_string());
    }
    Err(GitError::msg("no branch found for HEAD"))
}

fn short_branch_name(ref_name: &str) -> String {
    ref_name
        .strip_prefix("refs/heads/")
        .unwrap_or(ref_name)
        .to_string()
}

fn resolve_branch_ref(repo: &gix::Repository, ref_name: &str) -> Result<String, GitError> {
    if ref_name != "HEAD" && !ref_name.is_empty() {
        return Ok(normalize_branch_ref(ref_name));
    }
    if let Ok(head) = repo.head() {
        if let Some(name) = head.referent_name() {
            return Ok(name.as_bstr().to_string());
        }
    }
    if repo.find_reference("refs/heads/main").is_ok() {
        return Ok("refs/heads/main".to_string());
    }
    if repo.find_reference("refs/heads/master").is_ok() {
        return Ok("refs/heads/master".to_string());
    }
    Ok("refs/heads/main".to_string())
}

fn normalize_branch_ref(ref_name: &str) -> String {
    if ref_name == "HEAD" || ref_name.is_empty() {
        "refs/heads/main".to_string()
    } else if ref_name.starts_with("refs/") {
        ref_name.to_string()
    } else {
        format!("refs/heads/{ref_name}")
    }
}

fn sync_local_branches_from_remote(
    repo: &gix::Repository,
    remote: &str,
) -> Result<(), GitError> {
    let prefix = format!("refs/remotes/{remote}/");
    let platform = repo
        .references()
        .map_err(|e| GitError::msg(format!("references: {e}")))?;
    let iter = platform
        .prefixed(prefix.as_str())
        .map_err(|e| GitError::msg(format!("prefixed refs: {e}")))?
        .peeled()
        .map_err(|e| GitError::msg(format!("peel refs: {e}")))?;
    for reference in iter {
        let reference = reference.map_err(|e| GitError::msg(e.to_string()))?;
        let full_name = reference.name().as_bstr().to_string();
        let Some(branch) = full_name.strip_prefix(&prefix) else {
            continue;
        };
        if branch == "HEAD" || branch.contains('/') {
            continue;
        }
        let oid = reference.id().detach();
        let local_ref = format!("refs/heads/{branch}");
        let constraint = if repo.find_reference(&local_ref).is_ok() {
            gix::refs::transaction::PreviousValue::Any
        } else {
            gix::refs::transaction::PreviousValue::MustNotExist
        };
        repo.reference(
            local_ref.as_str(),
            oid,
            constraint,
            format!("fetch: synced from {full_name}"),
        )
        .map_err(|e| GitError::msg(format!("sync local branch {branch}: {e}")))?;
    }
    Ok(())
}

fn ensure_head_branch_repo(repo: &gix::Repository) -> Result<(), GitError> {
    if let Ok(head) = repo.head() {
        if head.referent_name().is_some() {
            return Ok(());
        }
    }
    if repo.find_reference("refs/heads/main").is_ok() {
        write_file(&repo.path().join("HEAD"), "ref: refs/heads/main\n")?;
        return Ok(());
    }
    if repo.find_reference("refs/heads/master").is_ok() {
        write_file(&repo.path().join("HEAD"), "ref: refs/heads/master\n")?;
        return Ok(());
    }
    if repo.head_id().is_ok() {
        return Ok(());
    }
    if repo.find_reference("refs/heads/main").is_ok() {
        write_file(&repo.path().join("HEAD"), "ref: refs/heads/main\n")?;
    }
    Ok(())
}

fn seed_empty_main(repo: &gix::Repository) -> Result<(), GitError> {
    let tree = gix::objs::Tree::empty();
    let tree_id = repo
        .write_object(&tree)
        .map_err(|e| GitError::msg(format!("write empty tree: {e}")))?
        .detach();

    let author = gix::actor::Signature {
        name: "mcp-gittree-git".into(),
        email: "mcp-gittree-git@localhost".into(),
        time: gix::date::Time::now_local_or_utc(),
    };
    let mut author_buf = gix_date::parse::TimeBuf::default();
    let mut committer_buf = gix_date::parse::TimeBuf::default();
    let author_ref = author.to_ref(&mut author_buf);
    let committer_ref = author.to_ref(&mut committer_buf);

    let parents: Vec<gix::ObjectId> = Vec::new();
    repo.commit_as(
        committer_ref,
        author_ref,
        "refs/heads/main",
        "initial empty commit",
        tree_id,
        parents.iter().copied(),
    )
    .map_err(|e| GitError::msg(format!("seed commit: {e}")))?;

    let head_path = repo.path().join("HEAD");
    if !head_path.exists() {
        write_file(&head_path, "ref: refs/heads/main\n")?;
    }
    Ok(())
}

fn write_file(path: &Path, content: impl AsRef<[u8]>) -> Result<(), GitError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| GitError::msg(e.to_string()))?;
    }
    let mut f = fs::File::create(path).map_err(|e| GitError::msg(e.to_string()))?;
    f.write_all(content.as_ref())
        .map_err(|e| GitError::msg(e.to_string()))?;
    Ok(())
}

fn is_safe_tree_entry_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return false;
    }
    true
}

fn path_contained_in(root: &Path, path: &Path) -> bool {
    use std::path::Component;
    fn normalize(p: &Path) -> Option<Vec<Component<'_>>> {
        let mut out = Vec::new();
        for c in p.components() {
            match c {
                Component::Prefix(_) | Component::RootDir => out.push(c),
                Component::CurDir => {}
                Component::ParentDir => match out.last() {
                    Some(Component::Normal(_)) => {
                        out.pop();
                    }
                    Some(Component::RootDir) | Some(Component::Prefix(_)) => return None,
                    _ => out.push(c),
                },
                Component::Normal(_) => out.push(c),
            }
        }
        Some(out)
    }
    match (normalize(root), normalize(path)) {
        (Some(root_n), Some(path_n)) => path_n.starts_with(&root_n),
        _ => false,
    }
}

fn checkout_tree_to(
    repo: &gix::Repository,
    tree_id: gix::ObjectId,
    dest: &Path,
) -> Result<(), GitError> {
    fn walk(
        repo: &gix::Repository,
        tree_id: gix::ObjectId,
        base: &Path,
        root: &Path,
    ) -> Result<(), GitError> {
        let tree = repo
            .find_object(tree_id)
            .map_err(|e| GitError::msg(e.to_string()))?
            .peel_to_tree()
            .map_err(|e| GitError::msg(e.to_string()))?;
        for entry in tree.iter() {
            let entry = entry.map_err(|e| GitError::msg(e.to_string()))?;
            let name = entry.filename().to_string();
            if !is_safe_tree_entry_name(&name) {
                return Err(GitError::msg(format!(
                    "tree entry escapes worktree: {name:?}"
                )));
            }
            let path = base.join(&name);
            if !path_contained_in(root, &path) {
                return Err(GitError::msg(format!(
                    "checkout path escapes worktree: {}",
                    path.display()
                )));
            }
            let mode = entry.mode();
            let oid = entry.oid().to_owned();
            if mode.is_tree() {
                fs::create_dir_all(&path).map_err(|e| GitError::msg(e.to_string()))?;
                walk(repo, oid, &path, root)?;
            } else if mode.is_blob() || mode.is_executable() {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|e| GitError::msg(e.to_string()))?;
                }
                let obj = repo
                    .find_object(oid)
                    .map_err(|e| GitError::msg(e.to_string()))?;
                let blob = obj
                    .try_into_blob()
                    .map_err(|e| GitError::msg(e.to_string()))?;
                fs::write(&path, blob.data.as_slice()).map_err(|e| GitError::msg(e.to_string()))?;
                #[cfg(unix)]
                if mode.is_executable() {
                    use std::os::unix::fs::PermissionsExt;
                    let mut perms = fs::metadata(&path)
                        .map_err(|e| GitError::msg(e.to_string()))?
                        .permissions();
                    perms.set_mode(0o755);
                    fs::set_permissions(&path, perms).map_err(|e| GitError::msg(e.to_string()))?;
                }
            }
        }
        Ok(())
    }
    walk(repo, tree_id, dest, dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::GitPort;
    use std::fs;
    use tempfile::tempdir;

    fn write_tree_commit(repo: &gix::Repository, branch: &str, files: &[(&str, &[u8])]) -> gix::ObjectId {
        let mut root = gix::objs::Tree::empty();
        for (name, content) in files {
            let blob = repo.write_blob(content).unwrap().detach();
            root.entries.push(gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: (*name).into(),
                oid: blob,
            });
        }
        root.entries.sort_by(|a, b| a.filename.cmp(&b.filename));
        let tree_id = repo.write_object(&root).unwrap().detach();
        let author = gix::actor::Signature {
            name: "test".into(),
            email: "test@localhost".into(),
            time: gix::date::Time::now_local_or_utc(),
        };
        let mut ab = gix_date::parse::TimeBuf::default();
        let mut cb = gix_date::parse::TimeBuf::default();
        let branch_ref = normalize_branch_ref(branch);
        let parent = repo
            .find_reference(&branch_ref)
            .ok()
            .and_then(|mut r| r.peel_to_id_in_place().ok())
            .map(|id| id.detach());
        let parents: Vec<gix::ObjectId> = parent.into_iter().collect();
        repo.commit_as(
            author.to_ref(&mut cb),
            author.to_ref(&mut ab),
            branch_ref.as_str(),
            "test commit",
            tree_id,
            parents.iter().copied(),
        )
        .unwrap()
        .detach()
    }

    #[test]
    fn init_bare_add_worktree_roundtrip() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("demo.git")).unwrap();
        let wt = git
            .add_worktree(&bare, &dir.path().join("wt"), "main")
            .unwrap();
        assert!(wt.join(".git").is_file());
        let listed = git.list_worktrees(&bare).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "wt");
        assert_eq!(listed[0].branch.as_deref(), Some("main"));
        assert!(!listed[0].deleted);
    }

    #[test]
    fn create_branch_and_add_worktree_on_new_branch() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let repo = gix::open(&bare).unwrap();
        write_tree_commit(&repo, "main", &[("base.txt", b"base")]);
        git.create_branch(&bare, "feature", "main").unwrap();
        let wt = git
            .add_worktree(&bare, &dir.path().join("feature-wt"), "feature")
            .unwrap();
        assert!(wt.join("base.txt").is_file());
    }

    #[test]
    fn branch_lock_when_two_worktrees_same_branch() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        git.add_worktree(&bare, &dir.path().join("wt1"), "main")
            .unwrap();
        let err = git
            .add_worktree(&bare, &dir.path().join("wt2"), "main")
            .unwrap_err();
        assert!(err.to_string().contains("already checked out"));
    }

    #[test]
    fn list_deleted_and_prune() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let wt_path = dir.path().join("gone");
        git.add_worktree(&bare, &wt_path, "main").unwrap();
        fs::remove_dir_all(&wt_path).unwrap();
        let listed = git.list_worktrees(&bare).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].deleted);
        let pruned = git.prune_deleted_worktrees(&bare).unwrap();
        assert_eq!(pruned, vec!["gone".to_string()]);
        assert!(git.list_worktrees(&bare).unwrap().is_empty());
    }

    #[test]
    fn clone_bare_from_file_url() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let src_bare = git.init_bare(&dir.path().join("src.git")).unwrap();
        let repo = gix::open(&src_bare).unwrap();
        write_tree_commit(&repo, "main", &[("hello.txt", b"hi")]);
        let src_url = format!("file://{}", src_bare.display());
        let dest = dir.path().join("dest.git");
        git.clone_bare(&src_url, &dest).unwrap();
        let cloned = gix::open(&dest).unwrap();
        assert!(cloned.is_bare());
        let wt = git
            .add_worktree(&dest, &dir.path().join("wt"), "main")
            .unwrap();
        assert_eq!(fs::read_to_string(wt.join("hello.txt")).unwrap(), "hi");
    }

    #[test]
    fn ensure_origin_and_fetch_refspec_after_init() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        git.ensure_origin(&bare, "https://example.com/repo.git")
            .unwrap();
        let config = fs::read_to_string(bare.join("config")).unwrap();
        assert!(config.contains("[remote \"origin\"]"));
        assert!(config.contains("url = https://example.com/repo.git"));
        assert!(config.contains(FETCH_REFSPEC));
        git.ensure_fetch_refspec(&bare).unwrap();
        let config2 = fs::read_to_string(bare.join("config")).unwrap();
        assert!(config2.contains(FETCH_REFSPEC));
    }

    #[test]
    fn checkout_worktree_branch_switches_branch() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let repo = gix::open(&bare).unwrap();
        write_tree_commit(&repo, "main", &[("on-main.txt", b"main")]);
        git.create_branch(&bare, "dev", "main").unwrap();
        write_tree_commit(&repo, "dev", &[("on-dev.txt", b"dev")]);
        let wt = git
            .add_worktree(&bare, &dir.path().join("wt"), "main")
            .unwrap();
        assert!(wt.join("on-main.txt").is_file());
        git.checkout_worktree_branch(&wt, "dev").unwrap();
        assert!(wt.join("on-dev.txt").is_file());
        let listed = git.list_worktrees(&bare).unwrap();
        assert_eq!(listed[0].branch.as_deref(), Some("dev"));
    }

    #[test]
    fn fetch_origin_from_file_remote() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let src_bare = git.init_bare(&dir.path().join("src.git")).unwrap();
        let src_repo = gix::open(&src_bare).unwrap();
        write_tree_commit(&src_repo, "main", &[("remote.txt", b"remote")]);
        let dest = git.init_bare(&dir.path().join("dest.git")).unwrap();
        git.ensure_origin(&dest, &format!("file://{}", src_bare.display()))
            .unwrap();
        let outcome = git.fetch_origin(&dest).unwrap();
        assert_eq!(outcome.remote, "origin");
        assert_eq!(outcome.head_branch, "main");
        let wt = git
            .add_worktree(&dest, &dir.path().join("wt"), "main")
            .unwrap();
        assert_eq!(fs::read_to_string(wt.join("remote.txt")).unwrap(), "remote");
    }

    #[test]
    fn normalize_branch_ref_variants() {
        assert_eq!(normalize_branch_ref("HEAD"), "refs/heads/main");
        assert_eq!(normalize_branch_ref(""), "refs/heads/main");
        assert_eq!(normalize_branch_ref("refs/heads/dev"), "refs/heads/dev");
        assert_eq!(normalize_branch_ref("feature"), "refs/heads/feature");
    }

    #[test]
    fn reject_non_empty_worktree() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let wt = dir.path().join("wt");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join("x"), b"1").unwrap();
        assert!(git.add_worktree(&bare, &wt, "main").is_err());
    }

    #[test]
    fn checkout_rejects_parent_dir_tree_entry() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let repo = gix::open(&bare).unwrap();
        let blob = repo.write_blob(b"pwned").unwrap().detach();
        let mut tree = gix::objs::Tree::empty();
        tree.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Blob.into(),
            filename: "..".into(),
            oid: blob,
        });
        let tree_id = repo.write_object(&tree).unwrap().detach();
        let dest = dir.path().join("wt-safe");
        fs::create_dir_all(&dest).unwrap();
        let err = checkout_tree_to(&repo, tree_id, &dest);
        assert!(err.is_err());
    }

    #[test]
    fn default_adapter_is_usable() {
        let git = GixGitAdapter::default();
        let dir = tempdir().unwrap();
        assert!(git.init_bare(&dir.path().join("d.git")).is_ok());
    }

    #[test]
    fn clone_bare_rejects_existing_dest() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let dest = dir.path().join("exists.git");
        fs::create_dir_all(&dest).unwrap();
        let err = git
            .clone_bare("file:///tmp/nope", &dest)
            .unwrap_err();
        assert!(err.to_string().contains("already exists"));
    }

    #[test]
    fn clone_bare_rejects_bad_url() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let err = git
            .clone_bare("://bad", &dir.path().join("bad.git"))
            .unwrap_err();
        assert!(
            err.to_string().contains("parse url")
                || err.to_string().contains("prepare_clone_bare")
                || err.to_string().contains("clone fetch")
        );
    }

    #[test]
    fn create_branch_rejects_duplicate() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let err = git.create_branch(&bare, "main", "HEAD").unwrap_err();
        assert!(err.to_string().contains("already exists"));
    }

    #[test]
    fn create_branch_rejects_missing_from_ref() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let err = git
            .create_branch(&bare, "nope", "refs/heads/missing")
            .unwrap_err();
        assert!(err.to_string().contains("resolve from_ref"));
    }

    #[test]
    fn fetch_origin_without_remote_fails() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let err = git.fetch_origin(&bare).unwrap_err();
        assert!(err.to_string().contains("find remote origin"));
    }

    #[test]
    fn checkout_worktree_branch_locked_elsewhere() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let repo = gix::open(&bare).unwrap();
        write_tree_commit(&repo, "main", &[("a.txt", b"a")]);
        git.create_branch(&bare, "dev", "main").unwrap();
        write_tree_commit(&repo, "dev", &[("b.txt", b"b")]);
        let wt1 = git.add_worktree(&bare, &dir.path().join("wt1"), "dev").unwrap();
        let wt2 = git.add_worktree(&bare, &dir.path().join("wt2"), "main").unwrap();
        let err = git.checkout_worktree_branch(&wt2, "dev").unwrap_err();
        assert!(err.to_string().contains("checked out"));
        let _ = wt1;
    }

    #[test]
    fn ensure_origin_updates_existing_url() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        git.ensure_origin(&bare, "https://old.example/repo.git")
            .unwrap();
        git.ensure_origin(&bare, "https://new.example/repo.git")
            .unwrap();
        let config = fs::read_to_string(bare.join("config")).unwrap();
        assert!(config.contains("url = https://new.example/repo.git"));
        assert!(!config.contains("old.example"));
    }

    #[test]
    fn ensure_fetch_refspec_on_bare_without_origin_section() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        write_file(&bare.join("config"), "[core]\n\tbare = true\n").unwrap();
        git.ensure_fetch_refspec(&bare).unwrap();
        let config = fs::read_to_string(bare.join("config")).unwrap();
        assert!(config.contains(FETCH_REFSPEC));
    }

    #[test]
    fn list_worktrees_empty_when_no_worktrees_dir() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        assert!(git.list_worktrees(&bare).unwrap().is_empty());
    }

    #[test]
    fn prune_returns_empty_when_nothing_deleted() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        git.add_worktree(&bare, &dir.path().join("wt"), "main").unwrap();
        assert!(git.prune_deleted_worktrees(&bare).unwrap().is_empty());
    }

    #[test]
    fn branch_checked_out_elsewhere_with_except_path() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let wt = git.add_worktree(&bare, &dir.path().join("wt"), "main").unwrap();
        assert!(git
            .branch_checked_out_elsewhere(&bare, "main", None)
            .unwrap());
        assert!(!git
            .branch_checked_out_elsewhere(&bare, "main", Some(&wt))
            .unwrap());
        assert!(!git
            .branch_checked_out_elsewhere(&bare, "dev", None)
            .unwrap());
    }

    #[test]
    fn open_bare_failure_propagates() {
        let git = GixGitAdapter::new();
        assert!(git
            .ensure_head_branch(&PathBuf::from("/no/such/bare.git"))
            .is_err());
        assert!(git.fetch_origin(&PathBuf::from("/no/such/bare.git")).is_err());
        assert!(git
            .create_branch(&PathBuf::from("/no/such/bare.git"), "x", "main")
            .is_err());
    }

    #[test]
    fn resolve_branch_ref_follows_head() {
        let dir = tempdir().unwrap();
        let bare = gix::init_bare(dir.path().join("b.git")).unwrap();
        seed_empty_main(&bare).unwrap();
        let resolved = resolve_branch_ref(&bare, "HEAD").unwrap();
        assert_eq!(resolved, "refs/heads/main");
        let resolved_empty = resolve_branch_ref(&bare, "").unwrap();
        assert_eq!(resolved_empty, "refs/heads/main");
    }

    #[test]
    fn head_branch_short_name_prefers_master() {
        let dir = tempdir().unwrap();
        let repo = gix::init_bare(dir.path().join("m.git")).unwrap();
        write_file(&repo.path().join("HEAD"), "ref: refs/heads/master\n").unwrap();
        let tree = gix::objs::Tree::empty();
        let tree_id = repo.write_object(&tree).unwrap().detach();
        let author = gix::actor::Signature {
            name: "t".into(),
            email: "t@t".into(),
            time: gix::date::Time::now_local_or_utc(),
        };
        let mut ab = gix_date::parse::TimeBuf::default();
        let mut cb = gix_date::parse::TimeBuf::default();
        repo.commit_as(
            author.to_ref(&mut cb),
            author.to_ref(&mut ab),
            "refs/heads/master",
            "init",
            tree_id,
            std::iter::empty::<gix::ObjectId>(),
        )
        .unwrap();
        ensure_head_branch_repo(&repo).unwrap();
        assert_eq!(head_branch_short_name(&repo).unwrap(), "master");
    }

    #[test]
    fn ensure_head_branch_repo_sets_master_when_no_symbolic_head() {
        let dir = tempdir().unwrap();
        let repo = gix::init_bare(dir.path().join("m2.git")).unwrap();
        let tree = gix::objs::Tree::empty();
        let tree_id = repo.write_object(&tree).unwrap().detach();
        let author = gix::actor::Signature {
            name: "t".into(),
            email: "t@t".into(),
            time: gix::date::Time::now_local_or_utc(),
        };
        let mut ab = gix_date::parse::TimeBuf::default();
        let mut cb = gix_date::parse::TimeBuf::default();
        repo.commit_as(
            author.to_ref(&mut cb),
            author.to_ref(&mut ab),
            "refs/heads/master",
            "init",
            tree_id,
            std::iter::empty::<gix::ObjectId>(),
        )
        .unwrap();
        write_file(&repo.path().join("HEAD"), tree_id.to_string()).unwrap();
        ensure_head_branch_repo(&repo).unwrap();
        let head = fs::read_to_string(repo.path().join("HEAD")).unwrap();
        assert!(head.contains("refs/heads/master"));
    }

    #[test]
    fn read_head_branch_returns_none_for_detached() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("HEAD");
        write_file(&path, "abc123deadbeef\n").unwrap();
        assert!(read_head_branch(&path).is_none());
    }

    #[test]
    fn read_worktree_path_from_gitdir_invalid() {
        let dir = tempdir().unwrap();
        write_file(&dir.path().join("gitdir"), "\n").unwrap();
        assert!(read_worktree_path_from_gitdir(&dir.path().join("gitdir")).is_err());
    }

    #[test]
    fn invalid_worktree_path_rejected() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let err = git
            .add_worktree(&bare, Path::new(""), "main")
            .unwrap_err();
        assert!(err.to_string().contains("invalid worktree path"));
    }

    #[test]
    fn checkout_nested_tree_and_executable() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let repo = gix::open(&bare).unwrap();
        let blob = repo.write_blob(b"#!/bin/sh\n").unwrap().detach();
        let sub_blob = repo.write_blob(b"nested\n").unwrap().detach();
        let mut sub = gix::objs::Tree::empty();
        sub.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Blob.into(),
            filename: "inner.txt".into(),
            oid: sub_blob,
        });
        let sub_id = repo.write_object(&sub).unwrap().detach();
        let mut root = gix::objs::Tree::empty();
        root.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Tree.into(),
            filename: "sub".into(),
            oid: sub_id,
        });
        root.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::BlobExecutable.into(),
            filename: "run.sh".into(),
            oid: blob,
        });
        root.entries.sort_by(|a, b| a.filename.cmp(&b.filename));
        let tree_id = repo.write_object(&root).unwrap().detach();
        let dest = dir.path().join("wt");
        fs::create_dir_all(&dest).unwrap();
        checkout_tree_to(&repo, tree_id, &dest).unwrap();
        assert!(dest.join("sub/inner.txt").is_file());
        assert!(dest.join("run.sh").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dest.join("run.sh")).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }
    }

    #[test]
    fn checkout_rejects_path_escape_via_parent_components() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let repo = gix::open(&bare).unwrap();
        let blob = repo.write_blob(b"escape").unwrap().detach();
        let mut sub = gix::objs::Tree::empty();
        sub.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Blob.into(),
            filename: "ok.txt".into(),
            oid: blob,
        });
        let sub_id = repo.write_object(&sub).unwrap().detach();
        let mut root = gix::objs::Tree::empty();
        root.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Tree.into(),
            filename: "..".into(),
            oid: sub_id,
        });
        let tree_id = repo.write_object(&root).unwrap().detach();
        let dest = dir.path().join("wt-escape");
        fs::create_dir_all(&dest).unwrap();
        let err = checkout_tree_to(&repo, tree_id, &dest);
        assert!(err.is_err());
    }

    #[test]
    fn path_contained_in_rejects_escape() {
        let root = Path::new("/tmp/wt");
        assert!(!path_contained_in(root, Path::new("/tmp/wt/../escape.txt")));
        assert!(!is_safe_tree_entry_name("a/b"));
        assert!(!is_safe_tree_entry_name("."));
    }

    #[test]
    fn sync_local_branches_skips_head_and_nested() {
        let dir = tempdir().unwrap();
        let git = GixGitAdapter::new();
        let bare = git.init_bare(&dir.path().join("b.git")).unwrap();
        let repo = gix::open(&bare).unwrap();
        write_tree_commit(&repo, "main", &[("x.txt", b"x")]);
        let oid = repo.head_id().unwrap().detach();
        write_file(
            &bare.join("refs/remotes/origin/HEAD"),
            format!("ref: refs/remotes/origin/main\n"),
        )
        .unwrap();
        write_file(
            &bare.join("refs/remotes/origin/main"),
            format!("{oid}\n"),
        )
        .unwrap();
        fs::create_dir_all(bare.join("refs/remotes/origin/nested")).unwrap();
        write_file(
            &bare.join("refs/remotes/origin/nested/leaf"),
            format!("{oid}\n"),
        )
        .unwrap();
        sync_local_branches_from_remote(&repo, "origin").unwrap();
        assert!(repo.find_reference("refs/heads/main").is_ok());
        assert!(repo.find_reference("refs/heads/nested").is_err());
    }

    #[test]
    fn upsert_remote_section_appends_when_missing() {
        let updated = upsert_remote_origin("", "https://x.git").unwrap();
        assert!(updated.contains("[remote \"origin\"]"));
        assert!(updated.contains("url = https://x.git"));
        assert!(updated.contains(FETCH_REFSPEC));
    }

    #[test]
    fn upsert_remote_fetch_updates_existing_section() {
        let base = "[remote \"origin\"]\n\turl = https://old.git\n\tfetch = +refs/heads/*:refs/remotes/upstream/*\n";
        let updated = upsert_remote_fetch(base, FETCH_REFSPEC).unwrap();
        assert!(updated.contains(FETCH_REFSPEC));
        assert!(!updated.contains("upstream"));
    }

    #[test]
    fn read_config_file_missing_returns_empty() {
        let dir = tempdir().unwrap();
        assert_eq!(
            read_config_file(&dir.path().join("missing")).unwrap(),
            ""
        );
    }
}
