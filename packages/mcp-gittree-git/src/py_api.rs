use crate::adapter::gix_adapter::GixGitAdapter;
use crate::port::GitPort;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use serde_json;
use std::path::PathBuf;

/// Python-facing git service (port → gix adapter).
#[pyclass(name = "GitService")]
pub struct GitService {
    inner: GixGitAdapter,
}

#[pymethods]
impl GitService {
    #[new]
    fn new() -> Self {
        Self {
            inner: GixGitAdapter::new(),
        }
    }

    fn init_bare(&self, path: &str) -> PyResult<String> {
        let p = self
            .inner
            .init_bare(&PathBuf::from(path))
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(p.display().to_string())
    }

    fn clone_bare(&self, url: &str, bare_path: &str) -> PyResult<String> {
        let p = self
            .inner
            .clone_bare(url, &PathBuf::from(bare_path))
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(p.display().to_string())
    }

    fn ensure_origin(&self, bare: &str, url: &str) -> PyResult<()> {
        self.inner
            .ensure_origin(&PathBuf::from(bare), url)
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    fn ensure_fetch_refspec(&self, bare: &str) -> PyResult<()> {
        self.inner
            .ensure_fetch_refspec(&PathBuf::from(bare))
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    fn ensure_head_branch(&self, bare: &str) -> PyResult<String> {
        self.inner
            .ensure_head_branch(&PathBuf::from(bare))
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    fn fetch_origin(&self, bare: &str) -> PyResult<String> {
        let outcome = self
            .inner
            .fetch_origin(&PathBuf::from(bare))
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        serde_json::to_string(&outcome).map_err(|e| PyValueError::new_err(e.to_string()))
    }

    #[pyo3(signature = (bare, worktree_path, ref_name="HEAD"))]
    fn add_worktree(&self, bare: &str, worktree_path: &str, ref_name: &str) -> PyResult<String> {
        let p = self
            .inner
            .add_worktree(
                &PathBuf::from(bare),
                &PathBuf::from(worktree_path),
                ref_name,
            )
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(p.display().to_string())
    }

    fn create_branch(&self, bare: &str, new_branch: &str, from_ref: &str) -> PyResult<()> {
        self.inner
            .create_branch(&PathBuf::from(bare), new_branch, from_ref)
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    fn checkout_worktree_branch(&self, worktree_path: &str, branch: &str) -> PyResult<()> {
        self.inner
            .checkout_worktree_branch(&PathBuf::from(worktree_path), branch)
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    fn list_worktrees(&self, bare: &str) -> PyResult<String> {
        let items = self
            .inner
            .list_worktrees(&PathBuf::from(bare))
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        serde_json::to_string(&items).map_err(|e| PyValueError::new_err(e.to_string()))
    }

    fn prune_deleted_worktrees(&self, bare: &str) -> PyResult<Vec<String>> {
        self.inner
            .prune_deleted_worktrees(&PathBuf::from(bare))
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    #[pyo3(signature = (bare, branch, except_path=None))]
    fn branch_checked_out_elsewhere(
        &self,
        bare: &str,
        branch: &str,
        except_path: Option<&str>,
    ) -> PyResult<bool> {
        let except = except_path.map(PathBuf::from);
        self.inner
            .branch_checked_out_elsewhere(
                &PathBuf::from(bare),
                branch,
                except.as_deref(),
            )
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<GitService>()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::{PyAnyMethods, PyModule};
    use std::fs;
    use tempfile::tempdir;

    fn write_tree_commit_on_bare(bare: &std::path::Path, branch: &str, files: &[(&str, &[u8])]) {
        let repo = gix::open(bare).unwrap();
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
        let branch_ref = if branch.starts_with("refs/") {
            branch.to_string()
        } else {
            format!("refs/heads/{branch}")
        };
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
        .unwrap();
    }

    #[test]
    fn py_git_service_exercises_all_methods() {
        let dir = tempdir().unwrap();
        Python::attach(|_py| {
            let git = GitService::new();

            // init_bare (nested parent path exercises parent create_dir_all)
            let bare = git
                .init_bare(
                    dir.path()
                        .join("nested")
                        .join("parent")
                        .join("p.git")
                        .to_str()
                        .unwrap(),
                )
                .unwrap();
            assert!(std::path::Path::new(&bare).join("HEAD").is_file());

            // ensure_origin + ensure_fetch_refspec + ensure_head_branch
            git.ensure_origin(&bare, "https://example.com/old.git")
                .unwrap();
            git.ensure_fetch_refspec(&bare).unwrap();
            let branch = git.ensure_head_branch(&bare).unwrap();
            assert_eq!(branch, "main");

            // update existing origin url
            git.ensure_origin(&bare, "https://example.com/new.git")
                .unwrap();
            let config = fs::read_to_string(std::path::Path::new(&bare).join("config")).unwrap();
            assert!(config.contains("url = https://example.com/new.git"));

            // add_worktree + list_worktrees + branch_checked_out_elsewhere
            let wt = git
                .add_worktree(&bare, dir.path().join("wt").to_str().unwrap(), "main")
                .unwrap();
            let listed = git.list_worktrees(&bare).unwrap();
            assert!(listed.contains("\"name\":\"wt\""));
            assert!(git
                .branch_checked_out_elsewhere(&bare, "main", None)
                .unwrap());
            assert!(!git
                .branch_checked_out_elsewhere(&bare, "main", Some(&wt))
                .unwrap());

            // create_branch + checkout_worktree_branch
            write_tree_commit_on_bare(std::path::Path::new(&bare), "main", &[("a.txt", b"a")]);
            git.create_branch(&bare, "dev", "main").unwrap();
            write_tree_commit_on_bare(std::path::Path::new(&bare), "dev", &[("b.txt", b"b")]);
            git.checkout_worktree_branch(&wt, "dev").unwrap();

            // clone_bare from file://
            let src_bare = git
                .init_bare(dir.path().join("src.git").to_str().unwrap())
                .unwrap();
            write_tree_commit_on_bare(
                std::path::Path::new(&src_bare),
                "main",
                &[("cloned.txt", b"cloned")],
            );
            let cloned = git
                .clone_bare(
                    &format!("file://{}", src_bare),
                    dir.path().join("cloned.git").to_str().unwrap(),
                )
                .unwrap();
            let wt2 = git
                .add_worktree(&cloned, dir.path().join("wt2").to_str().unwrap(), "main")
                .unwrap();
            assert_eq!(
                fs::read_to_string(std::path::Path::new(&wt2).join("cloned.txt")).unwrap(),
                "cloned"
            );

            // fetch_origin
            let fetch_dest = git
                .init_bare(dir.path().join("fetch.git").to_str().unwrap())
                .unwrap();
            git.ensure_origin(
                &fetch_dest,
                &format!("file://{}", src_bare),
            )
            .unwrap();
            let outcome_json = git.fetch_origin(&fetch_dest).unwrap();
            assert!(outcome_json.contains("\"remote\":\"origin\""));
            assert!(outcome_json.contains("\"head_branch\":\"main\""));

            // prune_deleted_worktrees (main is free after checkout to dev)
            let wt3 = git
                .add_worktree(&bare, dir.path().join("gone").to_str().unwrap(), "main")
                .unwrap();
            fs::remove_dir_all(&wt3).unwrap();
            let pruned = git.prune_deleted_worktrees(&bare).unwrap();
            assert!(pruned.contains(&"gone".to_string()));
        });
    }

    #[test]
    fn py_native_module_registers_git_service() {
        Python::attach(|py| {
            let m = PyModule::new(py, "g").unwrap();
            _native(&m).unwrap();
            assert!(m.getattr("GitService").is_ok());
        });
    }

    #[test]
    fn py_git_service_error_paths() {
        let dir = tempdir().unwrap();
        Python::attach(|_py| {
            let git = GitService::new();

            // bad bare path
            assert!(git.init_bare("/nonexistent/root/x/y/z.git").is_err());
            assert!(git.ensure_head_branch("/no/such/bare.git").is_err());
            assert!(git.fetch_origin("/no/such/bare.git").is_err());
            assert!(git.create_branch("/no/such/bare.git", "x", "main").is_err());

            let bare = git
                .init_bare(dir.path().join("e.git").to_str().unwrap())
                .unwrap();

            // clone_bare dest exists
            assert!(git
                .clone_bare("file:///tmp/x", dir.path().join("e.git").to_str().unwrap())
                .is_err());

            // bad url
            assert!(git
                .clone_bare(
                    "not-a-valid-url",
                    dir.path().join("bad-clone.git").to_str().unwrap(),
                )
                .is_err());

            // fetch without origin
            assert!(git.fetch_origin(&bare).is_err());

            // create_branch duplicate
            assert!(git.create_branch(&bare, "main", "HEAD").is_err());

            // checkout missing worktree
            assert!(git
                .checkout_worktree_branch(
                    dir.path().join("missing-wt").to_str().unwrap(),
                    "main",
                )
                .is_err());

            // add_worktree on nonexistent bare
            assert!(git
                .add_worktree(
                    "/no/such/bare.git",
                    dir.path().join("wt").to_str().unwrap(),
                    "main",
                )
                .is_err());
        });
    }
}
