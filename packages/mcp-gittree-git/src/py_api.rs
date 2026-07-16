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
    use tempfile::tempdir;

    #[test]
    fn py_git_service_roundtrip() {
        let dir = tempdir().unwrap();
        Python::attach(|py| {
            let m = PyModule::new(py, "g").unwrap();
            _native(&m).unwrap();
            assert!(m.getattr("GitService").is_ok());

            let git = GitService::new();
            let bare = git
                .init_bare(dir.path().join("p.git").to_str().unwrap())
                .unwrap();
            let branch = git.ensure_head_branch(&bare).unwrap();
            assert_eq!(branch, "main");
            let wt = git
                .add_worktree(&bare, dir.path().join("wt").to_str().unwrap(), "main")
                .unwrap();
            let listed = git.list_worktrees(&bare).unwrap();
            assert!(listed.contains("wt"));
            assert!(!git
                .branch_checked_out_elsewhere(&bare, "main", Some(&wt))
                .unwrap());
            let _wt_path = wt;
        });
    }
}
