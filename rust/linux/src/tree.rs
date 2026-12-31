//! The files of a Linux PC under a root folder. Paths are written as Linux sees them: `/etc/...`, or `~/...` for the home.
use crate::{Msg, msg};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

pub struct Tree {
    root: PathBuf,
    /// As Linux sees it, like `/home/ana`. None: there is no user here.
    pub home: Option<String>,
    /// Stands for the kernel in the tests: answers the write of a live value, or leaves it to the file.
    #[cfg(test)]
    pub kernel: Option<Kernel>,
}
#[cfg(test)]
pub type Kernel = Box<dyn Fn(&Tree, &str, &str) -> Option<Result<(), Msg>>>;

fn io(path: &str, e: &std::io::Error) -> Msg {
    msg(format!("{path}: {e}"), format!("{path}: {e}"))
}

impl Tree {
    pub fn new(root: impl Into<PathBuf>, home: Option<String>) -> Self {
        Self {
            root: root.into(),
            home,
            #[cfg(test)]
            kernel: None,
        }
    }

    pub fn real(&self, path: &str) -> PathBuf {
        match path.strip_prefix("~/") {
            Some(p) => self.root.join(self.home.as_deref().unwrap_or("/nonexistent").trim_matches('/')).join(p),
            None => self.root.join(path.trim_start_matches('/')),
        }
    }

    /// `Ok(None)`: it does not exist.
    pub fn get(&self, path: &str) -> Result<Option<String>, Msg> {
        match std::fs::read(self.real(path)) {
            Ok(b) => String::from_utf8(b).map(Some).map_err(|_| msg(format!("{path}: não é texto"), format!("{path}: not text"))),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
            Err(e) => Err(io(path, &e)),
        }
    }

    /// For facts: one trimmed value. What cannot be read is not known.
    pub fn value(&self, path: &str) -> Option<String> {
        let b = std::fs::read(self.real(path)).ok()?;
        Some(String::from_utf8_lossy(&b).trim().to_string()).filter(|v| !v.is_empty())
    }

    /// Links count by themselves: many in `/etc` have an absolute target, that is outside of the root.
    pub fn exists(&self, path: &str) -> bool {
        std::fs::symlink_metadata(self.real(path)).is_ok()
    }

    pub fn is_link(&self, path: &str) -> bool {
        std::fs::symlink_metadata(self.real(path)).is_ok_and(|m| m.is_symlink())
    }

    /// Names in a folder, in order.
    pub fn list(&self, dir: &str) -> Vec<String> {
        let mut l: Vec<String> = std::fs::read_dir(self.real(dir)).map_or(vec![], |d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).collect());
        l.sort();
        l
    }

    /// Whole or not at all, also on a power cut; readable by everyone, whatever the umask.
    pub fn put(&self, path: &str, text: &str) -> Result<(), Msg> {
        let file = self.real(path);
        let dir = file.parent().unwrap_or(Path::new("/"));
        let tmp = file.with_extension(format!("{}.darkhub-tmp", std::process::id()));
        let write = || {
            std::fs::create_dir_all(dir)?;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            #[cfg(unix)]
            f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, &file)?;
            #[cfg(unix)]
            std::fs::File::open(dir)?.sync_all()?;
            Ok(())
        };
        write().map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            io(path, &e)
        })
    }

    pub fn remove(&self, path: &str) -> Result<(), Msg> {
        match std::fs::remove_file(self.real(path)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(io(path, &e)),
            _ => Ok(()),
        }
    }

    /// A value that the kernel holds. Never creates the file: when it is not there, this kernel does not have it.
    pub fn set_live(&self, path: &str, value: &str) -> Result<(), Msg> {
        #[cfg(test)]
        if let Some(r) = self.kernel.as_ref().and_then(|k| k(self, path, value)) {
            return r;
        }
        // one write call: the kernel takes each one as a whole value
        std::fs::OpenOptions::new().write(true).truncate(true).open(self.real(path)).and_then(|mut f| f.write_all(format!("{value}\n").as_bytes())).map_err(|e| io(path, &e))
    }

    /// The topmost folder that `put` would have to create for this file.
    pub fn missing_dir(&self, path: &str) -> Option<String> {
        let (mut p, mut missing) = (path, None);
        while let Some((up, _)) = p.rsplit_once('/').filter(|(up, _)| !up.is_empty() && *up != "~") {
            if self.exists(up) {
                break;
            }
            missing = Some(up.to_string());
            p = up;
        }
        missing
    }

    /// Removes the folders from the one of the file up to `top`, while nothing is left in them.
    pub fn drop_dirs(&self, path: &str, top: &str) {
        let mut p = path;
        while let Some((up, _)) = p.rsplit_once('/').filter(|(up, _)| under(up, top)) {
            if std::fs::remove_dir(self.real(up)).is_err() {
                break; // somebody else uses it now
            }
            p = up;
        }
    }
}

/// `path` is `top` or something inside it.
pub fn under(path: &str, top: &str) -> bool {
    path.strip_prefix(top).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}
