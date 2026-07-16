use serde::Serialize;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("{0}")]
    Message(String),
}

impl GitError {
    pub fn msg(s: impl Into<String>) -> Self {
        Self::Message(s.into())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeInfo {
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FetchOutcome {
    pub remote: String,
    pub head_branch: String,
}

/// Local git operations — no CLI, no commit, no push.
pub trait GitPort: Send + Sync {
    fn init_bare(&self, path: &Path) -> Result<PathBuf, GitError>;
    fn clone_bare(&self, url: &str, bare_path: &Path) -> Result<PathBuf, GitError>;
    fn ensure_origin(&self, bare: &Path, url: &str) -> Result<(), GitError>;
    fn ensure_fetch_refspec(&self, bare: &Path) -> Result<(), GitError>;
    fn ensure_head_branch(&self, bare: &Path) -> Result<String, GitError>;
    fn fetch_origin(&self, bare: &Path) -> Result<FetchOutcome, GitError>;
    fn add_worktree(
        &self,
        bare: &Path,
        worktree_path: &Path,
        ref_name: &str,
    ) -> Result<PathBuf, GitError>;
    fn create_branch(
        &self,
        bare: &Path,
        new_branch: &str,
        from_ref: &str,
    ) -> Result<(), GitError>;
    fn checkout_worktree_branch(
        &self,
        worktree_path: &Path,
        branch: &str,
    ) -> Result<(), GitError>;
    fn list_worktrees(&self, bare: &Path) -> Result<Vec<WorktreeInfo>, GitError>;
    fn prune_deleted_worktrees(&self, bare: &Path) -> Result<Vec<String>, GitError>;
    fn branch_checked_out_elsewhere(
        &self,
        bare: &Path,
        branch: &str,
        except_path: Option<&Path>,
    ) -> Result<bool, GitError>;
}
