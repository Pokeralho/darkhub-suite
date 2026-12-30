//! Who may do what with a file, as text (SDDL): to give a file back the rights it had.
use std::fs::{File, OpenOptions};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, UNPROTECTED_DACL_SECURITY_INFORMATION};
use windows::core::{BOOL, HSTRING, PWSTR};

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it, and nobody else frees it
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

const READ_CONTROL: u32 = 0x0002_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;

fn handle(f: &File) -> HANDLE {
    HANDLE(f.as_raw_handle())
}

/// A file opened only to change its rights; without the right to change the owner, that one stays as it is.
pub fn open(file: &Path) -> std::io::Result<File> {
    let with = |a: u32| OpenOptions::new().access_mode(a).open(file);
    with(READ_CONTROL | WRITE_DAC | WRITE_OWNER).or_else(|_| with(READ_CONTROL | WRITE_DAC))
}

/// The owner and the rights of an open file.
pub fn read(file: &File) -> Result<String, String> {
    let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    // SAFETY: both answers are freed after the text was copied
    unsafe {
        let (mut sd, mut text) = (PSECURITY_DESCRIPTOR::default(), PWSTR::null());
        GetSecurityInfo(handle(file), SE_FILE_OBJECT, what, None, None, None, None, Some(&mut sd)).ok().map_err(|e| e.message())?;
        let _sd = Descriptor(sd);
        ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, what, &mut text, None).map_err(|e| e.message())?;
        let s = text.to_string().map_err(|e| e.to_string());
        LocalFree(Some(HLOCAL(text.0.cast())));
        s
    }
}

/// The rights that were given to this file itself: the inherited ones come from its folder, and None is a file with only those.
fn own(sddl: &str) -> Option<(bool, String)> {
    let dacl = &sddl[sddl.find("D:")? + 2..];
    let flags = &dacl[..dacl.find('(').unwrap_or(dacl.len())];
    let (mut depth, mut from, mut out) = (0, 0, String::new());
    for (i, c) in dacl.char_indices() {
        match c {
            '(' => {
                if depth == 0 {
                    from = i;
                }
                depth += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let one = &dacl[from..=i];
                    if !one.split(';').nth(1).is_some_and(|f| f.as_bytes().chunks(2).any(|c| c == b"ID")) {
                        out += one;
                    }
                }
            }
            _ => {}
        }
    }
    let locked = flags.starts_with('P');
    (locked || !out.is_empty()).then_some((locked, out))
}

/// Gives a file, from `open`, the owner and the rights that `read` told. What its folder hands down stays as its folder says.
pub fn write(file: &File, sddl: &str) -> Result<(), String> {
    let owner = sddl.find("D:").map_or(sddl, |i| &sddl[..i]);
    let (locked, list) = own(sddl).map_or((false, None), |(l, s)| (l, Some(s)));
    let text = format!("{owner}{}", list.as_ref().map_or(String::new(), |l| format!("D:{}{l}", if locked { "P" } else { "" })));
    // SAFETY: the pointers point into the descriptor, which lives until the end
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(text.as_str()), SDDL_REVISION_1, &mut sd, None).map_err(|e| e.message())?;
        let _sd = Descriptor(sd);
        if list.is_some() {
            let (mut there, mut given, mut dacl) = (BOOL(0), BOOL(0), std::ptr::null_mut::<ACL>());
            GetSecurityDescriptorDacl(sd, &mut there, &mut dacl, &mut given).map_err(|e| e.message())?;
            if !there.as_bool() || dacl.is_null() {
                return Err("no rights".into()); // a file without any list is open to everybody
            }
            let how = if locked { PROTECTED_DACL_SECURITY_INFORMATION } else { UNPROTECTED_DACL_SECURITY_INFORMATION };
            SetSecurityInfo(handle(file), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | how, None, None, Some(dacl), None).ok().map_err(|e| e.message())?;
        }
        let (mut who, mut given) = (PSID::default(), BOOL(0));
        if GetSecurityDescriptorOwner(sd, &mut who, &mut given).is_ok() && !who.is_invalid() {
            // an owner that this account may not name stays out: the rights are what counts
            let _ = SetSecurityInfo(handle(file), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(who), None, None, None);
        }
    }
    Ok(())
}

/// Where an open file really is, past links and folders that are links.
pub fn place(f: &File) -> Option<PathBuf> {
    use windows::Win32::Storage::FileSystem::{GETFINALPATHNAMEBYHANDLE_FLAGS, GetFinalPathNameByHandleW};
    let mut b = vec![0u16; 32_768];
    // SAFETY: the buffer is local, and its length goes with it
    let n = unsafe { GetFinalPathNameByHandleW(handle(f), &mut b, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) } as usize;
    let s = String::from_utf16(b.get(..n).filter(|s| !s.is_empty())?).ok()?;
    Some(PathBuf::from(s.strip_prefix(r"\\?\UNC\").map_or_else(|| s.trim_start_matches(r"\\?\").to_string(), |r| format!(r"\\{r}"))))
}

/// Deletes the open file itself, whatever has its name now. It has to be open for that (`DELETE`).
pub fn delete(f: &File) -> Result<(), String> {
    use windows::Win32::Storage::FileSystem::*;
    let h = handle(f);
    let new = FILE_DISPOSITION_INFO_EX { Flags: FILE_DISPOSITION_INFO_EX_FLAGS(FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0 | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0) };
    // SAFETY: each structure is local, and its size goes with it
    unsafe {
        if SetFileInformationByHandle(h, FileDispositionInfoEx, (&raw const new).cast(), size_of_val(&new) as u32).is_ok() {
            return Ok(());
        }
        // a USB drive (FAT, exFAT) only knows the old way
        let old = FILE_DISPOSITION_INFO { DeleteFile: true };
        SetFileInformationByHandle(h, FileDispositionInfo, (&raw const old).cast(), size_of_val(&old) as u32).map_err(|e| e.message())
    }
}

/// Read-only, hidden and the like, of an open file.
pub fn mark(f: &File, attributes: u32) {
    use windows::Win32::Storage::FileSystem::*;
    let b = FILE_BASIC_INFO { FileAttributes: attributes, ..Default::default() }; // a time of zero stays as it is
    // SAFETY: the structure is local, and its size goes with it
    let _ = unsafe { SetFileInformationByHandle(handle(f), FileBasicInfo, (&raw const b).cast(), size_of_val(&b) as u32) };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_rights_of_the_file_itself_are_carried() {
        assert_eq!(own("O:BAD:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)"), None);
        assert_eq!(own("O:BAD:AI(D;;FX;;;WD)(A;ID;FA;;;SY)(A;OICIID;FA;;;BA)"), Some((false, "(D;;FX;;;WD)".into())));
        assert_eq!(own("O:BAD:PAI(A;;FA;;;BA)"), Some((true, "(A;;FA;;;BA)".into())));
        assert_eq!(own("D:P"), Some((true, String::new())), "nobody has any right");
        // a condition has brackets of its own
        assert_eq!(own("D:(XA;;FX;;;WD;(a == 1))(A;ID;FA;;;SY)"), Some((false, "(XA;;FX;;;WD;(a == 1))".into())));
    }
}
