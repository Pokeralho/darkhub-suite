//! A folder for files that run right after being checked. As administrator, only Administrators and SYSTEM can write
//! to it, so nothing can swap a file between the check and its use.
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::core::{HSTRING, w};

pub struct Dir(PathBuf);

impl Dir {
    pub fn new() -> Result<Self, String> {
        let name = format!("DarkHub-{}", crate::random_hex::<12>().map_err(|e| e.to_string())?);
        if !dh_core::sys::elevated() {
            let d = std::env::temp_dir().join(name);
            std::fs::create_dir(&d).map_err(|e| e.to_string())?;
            return Ok(Self(d));
        }
        let d = PathBuf::from(std::env::var_os("ProgramData").ok_or("ProgramData")?).join(name);
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            // owner Administrators, nothing inherited, full control for Administrators and SYSTEM: set as the folder is born
            ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("O:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)"), SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
            let a = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
            let r = CreateDirectoryW(&HSTRING::from(d.as_path()), Some(&a));
            LocalFree(Some(HLOCAL(sd.0)));
            r.map_err(|e| e.to_string())?;
        }
        Ok(Self(d))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn removed_after_use() {
        let d = super::Dir::new().unwrap();
        let p = d.path().to_path_buf();
        std::fs::write(p.join("a"), "b").unwrap();
        drop(d);
        assert!(!p.exists());
    }
}
