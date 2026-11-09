//! Private storage ACLs. Callers restrict only LAN state and managed profile files.
#[cfg(windows)]
use anyhow::anyhow;
use anyhow::{Context, Result, ensure};
use std::{fs, path::Path};

pub fn ensure_lan_dir(path: &Path) -> Result<()> {
    if path.try_exists()? {
        return verify_private(path, true);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(windows)]
    let created = fs::create_dir(path);
    match created {
        Ok(()) => restrict_private(path, true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            verify_private(path, true)
        }
        Err(error) => Err(error).context("create private LAN directory"),
    }
}

pub fn restrict_private(path: &Path, is_dir: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if is_dir { 0o700 } else { 0o600 }),
        )?;
    }
    #[cfg(windows)]
    return windows::acl(path, is_dir, true).map_err(|error| private_error(path, is_dir, error));
    #[cfg(unix)]
    verify_private(path, is_dir)
}

pub fn verify_private(path: &Path, is_dir: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::metadata(path)?;
        // SAFETY: geteuid has no arguments or memory effects.
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() }
                && metadata.mode() & 0o777 == if is_dir { 0o700 } else { 0o600 },
            "private storage must be owned by the current user with mode 0700/0600"
        );
    }
    #[cfg(windows)]
    windows::acl(path, is_dir, false).map_err(|error| private_error(path, is_dir, error))?;
    Ok(())
}

#[cfg(windows)]
fn private_error(path: &Path, is_dir: bool, error: anyhow::Error) -> anyhow::Error {
    let path = path.display().to_string();
    let normal = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
    };
    // A path is data, including PowerShell's Unicode quote characters. Numeric
    // UTF-16 units keep every path character out of the printed script syntax.
    let encoded = normal
        .encode_utf16()
        .map(|unit| unit.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let (kind, inherit) = if is_dir {
        ("Directory", "'ContainerInherit,ObjectInherit', 'None', ")
    } else {
        ("File", "")
    };
    anyhow!(
        "unsafe ACL at {path}: {error}\nSecrets may have been exposed; rotate affected credentials, revoke old devices and re-pair. No permissions were repaired automatically.\nManual repair (PowerShell, normal non-elevated shell):\n\
& \"$env:SystemRoot\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoLogo -NoProfile -NonInteractive -Command {{\n\
  $ErrorActionPreference = 'Stop'\n\
  $p = -join [char[]]@({encoded})\n\
  $u = [System.Security.Principal.WindowsIdentity]::GetCurrent().User\n\
  $s = [System.Security.Principal.SecurityIdentifier]::new('S-1-5-18')\n\
  $a = [System.Security.AccessControl.{kind}Security]::new()\n\
  $a.SetAccessRuleProtection($true, $false)\n\
  $a.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($u, 'FullControl', {inherit}'Allow'))\n\
  $a.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($s, 'FullControl', {inherit}'Allow'))\n\
  [System.IO.{kind}]::SetAccessControl($p, $a)\n\
}}"
    )
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn reverify_printed_acl_repair_is_explicit_scoped_and_preserves_parent_and_owner() {
        let root = crate::net::devices::TestDir::new();
        let dir = root.0.join("repair's lan’; Write-Output N3_INJECTED; #");
        fs::create_dir(&dir).unwrap();
        let powershell = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let read_parent = || {
            let output = std::process::Command::new(&powershell)
                .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
                    "$ErrorActionPreference='Stop'; [System.IO.Directory]::GetAccessControl($env:ACL_PARENT).GetSecurityDescriptorSddlForm([System.Security.AccessControl.AccessControlSections]::All)"])
                .env("ACL_PARENT", root.0.to_string_lossy().trim_start_matches(r"\\?\"))
                .output().unwrap();
            assert!(output.status.success(), "cannot read test parent ACL");
            output.stdout
        };
        let parent_before = read_parent();
        let file = dir.join("profiles.toml");
        fs::write(&file, "profile fixture").unwrap();
        for (path, is_dir) in [(&dir, true), (&file, false)] {
            let error = verify_private(path, is_dir).unwrap_err().to_string();
            assert!(error.contains(&path.display().to_string()));
            assert!(
                error.contains("exposed") && error.contains("rotate") && error.contains("re-pair")
            );
            assert!(
                verify_private(path, is_dir).is_err(),
                "printing the command repaired an ACL automatically"
            );
            let command = error
                .split("Manual repair (PowerShell, normal non-elevated shell):\n")
                .nth(1)
                .unwrap();
            assert!(command.contains("$p = -join [char[]]@("));
            assert!(!command.contains("N3_INJECTED"));
            let output = std::process::Command::new(&powershell)
                .args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    command,
                ])
                .output()
                .unwrap();
            assert!(
                !String::from_utf8_lossy(&output.stdout).contains("N3_INJECTED"),
                "repair path executed as code"
            );
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            verify_private(path, is_dir).unwrap();
        }
        assert!(
            parent_before == read_parent(),
            "manual repair changed parent ACL/owner"
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "profile fixture");
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::{
        ffi::OsStrExt,
        io::{FromRawHandle, OwnedHandle},
    };
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{ERROR_SUCCESS, LocalFree},
        Security::{Authorization::*, *},
        Storage::FileSystem::FILE_ALL_ACCESS,
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    struct Local(*mut std::ffi::c_void);
    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: this owns one allocation returned by an API documented to use LocalFree.
            unsafe {
                LocalFree(self.0);
            }
        }
    }

    fn sid_text(sid: PSID) -> Result<String> {
        let mut text = null_mut();
        // SAFETY: SID comes from a Windows-validated token/security descriptor; output is writable.
        ensure!(
            unsafe { ConvertSidToStringSidW(sid, &mut text) } != 0,
            "cannot read private storage SID: {}",
            std::io::Error::last_os_error()
        );
        let _allocation = Local(text.cast());
        let mut len = 0;
        // SAFETY: ConvertSidToStringSidW returns a valid NUL-terminated UTF-16 allocation.
        unsafe {
            while *text.add(len) != 0 {
                len += 1;
            }
            Ok(String::from_utf16(std::slice::from_raw_parts(text, len))?)
        }
    }

    fn current_user() -> Result<String> {
        let mut token = null_mut();
        // SAFETY: process is the current pseudo-handle; output is a new owned TOKEN_QUERY handle.
        ensure!(
            unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } != 0,
            "cannot query current user: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: OpenProcessToken succeeded and transferred this non-null handle to us.
        let _token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut size = 0;
        // SAFETY: the zero-length query returns the required buffer size without writing a buffer.
        unsafe {
            GetTokenInformation(token, TokenUser, null_mut(), 0, &mut size);
        }
        ensure!(
            size as usize >= std::mem::size_of::<TOKEN_USER>(),
            "cannot size current-user token"
        );
        let mut storage = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        // SAFETY: storage is aligned for TOKEN_USER and has at least size writable bytes.
        ensure!(
            unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    storage.as_mut_ptr().cast(),
                    size,
                    &mut size,
                )
            } != 0,
            "cannot read current-user token: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: successful TokenUser query initialized TOKEN_USER and its SID within live storage.
        sid_text(unsafe { (*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid })
    }

    pub(super) fn acl(path: &Path, is_dir: bool, apply: bool) -> Result<()> {
        let user = current_user()?;
        let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        if apply {
            let inherit = if is_dir { "OICI" } else { "" };
            let sddl: Vec<u16> = format!("D:P(A;{inherit};FA;;;{user})(A;{inherit};FA;;;SY)")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut descriptor = null_mut();
            // SAFETY: SDDL is NUL-terminated; descriptor output is writable and owned on success.
            ensure!(
                unsafe {
                    ConvertStringSecurityDescriptorToSecurityDescriptorW(
                        sddl.as_ptr(),
                        1,
                        &mut descriptor,
                        null_mut(),
                    )
                } != 0,
                "cannot build owner-only ACL: {}",
                std::io::Error::last_os_error()
            );
            let _allocation = Local(descriptor);
            let mut present = 0;
            let mut defaulted = 0;
            let mut dacl = null_mut();
            // SAFETY: descriptor is a live valid Windows security descriptor and outputs are writable.
            ensure!(
                unsafe {
                    GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted)
                } != 0
                    && present != 0
                    && !dacl.is_null(),
                "cannot read owner-only ACL"
            );
            // SAFETY: name and dacl remain valid for the call. Only this object's DACL is changed.
            let result = unsafe {
                SetNamedSecurityInfoW(
                    name.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    dacl,
                    null(),
                )
            };
            ensure!(
                result == ERROR_SUCCESS,
                "cannot apply owner-only ACL: {}",
                std::io::Error::from_raw_os_error(result as i32)
            );
        }
        let mut owner = null_mut();
        let mut dacl = null_mut();
        let mut descriptor = null_mut();
        // SAFETY: name is NUL-terminated and each requested output has writable storage.
        let result = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            )
        };
        ensure!(
            result == ERROR_SUCCESS,
            "cannot verify private ACL: {}",
            std::io::Error::from_raw_os_error(result as i32)
        );
        let _allocation = Local(descriptor);
        ensure!(
            !owner.is_null() && sid_text(owner)? == user,
            "private storage owner is not the current user"
        );
        let mut control = 0;
        let mut revision = 0;
        // SAFETY: returned descriptor remains live and both scalar outputs are writable.
        ensure!(
            unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } != 0
                && control & SE_DACL_PROTECTED != 0
                && !dacl.is_null(),
            "unsafe private storage ACL: inheritance must be disabled; current user and SYSTEM only"
        );
        let mut user_access = false;
        let mut system_access = false;
        // SAFETY: dacl is non-null and points inside the live, OS-validated security descriptor.
        for index in 0..unsafe { (*dacl).AceCount } {
            let mut ace = null_mut();
            // SAFETY: index is within AceCount, and output points to writable pointer storage.
            ensure!(
                unsafe { GetAce(dacl, index as u32, &mut ace) } != 0 && !ace.is_null(),
                "cannot verify private ACL entry"
            );
            // SAFETY: every ACE starts with ACE_HEADER; only type 0 is read as ACCESS_ALLOWED_ACE.
            let header = unsafe { &*ace.cast::<ACE_HEADER>() };
            ensure!(
                header.AceType == 0 && header.AceFlags as u32 & INHERIT_ONLY_ACE == 0,
                "unsafe private storage ACL entry"
            );
            // SAFETY: OS-validated type 0 ACE has ACCESS_ALLOWED_ACE layout, with SID at SidStart.
            let allowed = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            let sid = sid_text(std::ptr::addr_of!(allowed.SidStart).cast_mut().cast())?;
            ensure!(
                sid == user || sid == "S-1-5-18",
                "unsafe private storage ACL: another principal has access; current user and SYSTEM only"
            );
            let full = allowed.Mask & FILE_ALL_ACCESS == FILE_ALL_ACCESS;
            if sid == user {
                user_access |= full;
            }
            if sid == "S-1-5-18" {
                system_access |= full;
            }
            if is_dir {
                ensure!(
                    header.AceFlags as u32 & (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE)
                        == OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                    "private LAN ACL must protect child files"
                );
            }
        }
        ensure!(
            user_access && system_access,
            "private storage ACL must grant current user and SYSTEM full access"
        );
        Ok(())
    }
}
