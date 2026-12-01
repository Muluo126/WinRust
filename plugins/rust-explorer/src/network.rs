//! SMB server roots are virtual lists of shares, not filesystem directories.
use std::{io, path::{Path, PathBuf}, ptr};
use windows_sys::Win32::{
    Foundation::ERROR_MORE_DATA,
    NetworkManagement::NetManagement::{NetApiBufferFree, MAX_PREFERRED_LENGTH},
    Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK},
};

pub fn normalize(text: &str) -> PathBuf {
    let text = text.trim().trim_matches('"');
    if text.starts_with("\\\\") || text.starts_with("//") {
        let path = text.replace('/', "\\");
        let rest = path.trim_start_matches('\\');
        if !rest.starts_with(['?', '.']) && !rest.is_empty() {
            return PathBuf::from(format!("\\\\{rest}"));
        }
    }
    PathBuf::from(text)
}

pub fn is_unc(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.starts_with("\\\\") && !text.starts_with("\\\\?\\") && !text.starts_with("\\\\.\\")
}

pub fn server_root(path: &Path) -> Option<String> {
    if !is_unc(path) { return None; }
    let text = path.to_string_lossy();
    let server = text.trim_start_matches('\\').trim_end_matches('\\');
    (!server.is_empty() && !server.contains('\\')).then(|| format!("\\\\{server}"))
}

/// The parent of a share root is its server; Path::parent cannot express that virtual level.
pub fn parent(path: &Path) -> Option<PathBuf> {
    if server_root(path).is_some() { return None; }
    if is_unc(path) {
        let text = path.to_string_lossy();
        if let Some((host, rest)) = text.trim_start_matches('\\').split_once('\\') {
            if !rest.trim_end_matches('\\').contains('\\') {
                return Some(PathBuf::from(format!("\\\\{host}")));
            }
        }
    }
    path.parent().map(Path::to_path_buf)
}

fn visible_share(name: &str, kind: u32) -> bool {
    kind & STYPE_MASK == STYPE_DISKTREE && !name.is_empty() && !name.ends_with('$')
}

/// Enumerates ordinary disk shares using the signed-in user's existing SMB credentials.
pub fn shares(path: &Path) -> io::Result<Vec<String>> {
    let server = server_root(path).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Expected \\\\server"))?;
    let wide: Vec<u16> = server.encode_utf16().chain([0]).collect();
    let (mut resume, mut result) = (0, Vec::new());
    loop {
        let (mut buffer, mut read, mut total) = (ptr::null_mut(), 0, 0);
        let previous = resume;
        let status = unsafe { NetShareEnum(wide.as_ptr(), 1, &mut buffer, MAX_PREFERRED_LENGTH, &mut read, &mut total, &mut resume) };
        if status == 0 || status == ERROR_MORE_DATA {
            if !buffer.is_null() {
                for item in unsafe { std::slice::from_raw_parts(buffer as *const SHARE_INFO_1, read as usize) } {
                    if item.shi1_netname.is_null() { continue; }
                    let name = super::wstr(item.shi1_netname);
                    if visible_share(&name, item.shi1_type) { result.push(name); }
                }
            }
        }
        if !buffer.is_null() { unsafe { NetApiBufferFree(buffer as _) }; }
        if status == 0 { break; }
        if status != ERROR_MORE_DATA { return Err(io::Error::from_raw_os_error(status as i32)); }
        if resume == previous { return Err(io::Error::other("Share enumeration made no progress")); }
    }
    result.sort_by_key(|name| name.to_lowercase());
    result.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_server_roots_without_confusing_shares_or_device_paths() {
        assert_eq!(server_root(&normalize(r"\\192.0.2.10")), Some(r"\\192.0.2.10".into()));
        assert_eq!(server_root(&normalize(r"\\\192.0.2.10\")), Some(r"\\192.0.2.10".into()));
        assert_eq!(server_root(&normalize("//nas/")), Some(r"\\nas".into()));
        for value in [r"C:\", r"\local", r"\\nas\public", r"\\?\C:\", r"\\.\pipe\x"] {
            assert!(server_root(&normalize(value)).is_none(), "{value}");
        }
    }

    #[test]
    fn share_roots_go_up_to_server_and_unicode_paths_are_preserved() {
        assert_eq!(parent(&normalize(r"\\nas\共享文件\")), Some(PathBuf::from(r"\\nas")));
        assert_eq!(parent(&normalize(r"\\nas\共享文件\照片")), Some(PathBuf::from(r"\\nas\共享文件")));
        assert_eq!(normalize(r"\\\nas\共享文件"), PathBuf::from(r"\\nas\共享文件"));
        assert_eq!(normalize(r"\\nas").join("共享文件"), PathBuf::from(r"\\nas\共享文件"));
        assert!(parent(&normalize(r"\\nas")).is_none());
        assert_eq!(parent(Path::new(r"C:\Users")), Some(PathBuf::from(r"C:\")));
    }

    #[test]
    fn lists_disk_shares_without_printers_ipc_or_hidden_admin_shares() {
        assert!(visible_share("共享文件", STYPE_DISKTREE));
        assert!(visible_share("Public", STYPE_DISKTREE | 0x40000000));
        for (name, kind) in [("IPC$", 3), ("C$", 0x80000000), ("Printer", 1), ("", 0)] {
            assert!(!visible_share(name, kind));
        }
    }

    #[test]
    #[ignore = "read-only integration test against WINRUST_TEST_SMB_SERVER"]
    fn live_server_lists_and_opens_a_share() {
        let server = normalize(&std::env::var("WINRUST_TEST_SMB_SERVER").expect("set test server"));
        let names = shares(&server).expect("enumerate SMB shares");
        assert!(!names.is_empty());
        let rows = super::super::rows_of(&server).expect("file-manager server listing");
        assert_eq!(rows.len(), names.len());
        assert!(rows.iter().all(|row| row.dir && !row.hdr));
        let readable = names.iter().find(|name| std::fs::read_dir(server.join(name)).is_ok());
        assert!(readable.is_some(), "at least one listed share is readable");
        println!("PASS: {} disk share(s), readable share {:?}", names.len(), readable);
    }
}
