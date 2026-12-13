//! Owner-only access to a domain's files on Windows: what Unix states as a
//! 0700 directory and a 0600 file.
//!
//! Every directory and file a domain creates carries, from the moment it
//! exists, a protected DACL (not inherited from its parent) whose owner is the
//! current user and which grants full control to that user and to `SYSTEM`
//! alone. `SYSTEM` is the operating system itself — the counterpart of the
//! root account a Unix 0600 mode never excludes — and it is kept because
//! Windows' own services (the filesystem's backup and restore, the volume
//! shadow copy, Defender's scans) act as it on a user's files; withholding it
//! protects nothing from a process that already holds it. No other account,
//! the `Administrators` group included, is granted anything.
//!
//! A domain key file is held to the same bar: one owned by another account,
//! whose DACL inherits its folder's entries, grants any other account, or is
//! absent (which grants everyone) is refused, naming why — what a Unix key's
//! own 0600 mode, readable only by its owner, states there.

use std::ffi::{c_void, OsStr};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_INSUFFICIENT_BUFFER, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetAce, GetSecurityDescriptorControl, GetTokenInformation, LookupAccountSidW,
    SetFileSecurityW, TokenUser, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, SE_DACL_PROTECTED, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The well-known `SYSTEM` (LocalSystem) account.
const SYSTEM_SID: &str = "S-1-5-18";

/// The ACE types that deny rather than grant (`ACCESS_DENIED_ACE_TYPE`, its
/// object and callback forms): every other type in a DACL grants something.
const DENYING_ACE_TYPES: [u8; 4] = [1, 6, 10, 12];
/// The grant ACE types whose SID follows the header and the access mask
/// (`ACCESS_ALLOWED_ACE_TYPE` and its callback form).
const PLAIN_ALLOWING_ACE_TYPES: [u8; 2] = [0, 9];

/// The owner-only security descriptors this process applies, built once from
/// its own user SID and never freed: they live as long as the process.
struct OwnerOnly {
    user: String,
    file: SECURITY_ATTRIBUTES,
    directory: SECURITY_ATTRIBUTES,
}

// SAFETY: the descriptors the two `SECURITY_ATTRIBUTES` point at are
// allocated once, never written after construction and never freed, so
// sharing read-only pointers to them across threads is sound.
unsafe impl Send for OwnerOnly {}
// SAFETY: as for `Send`: nothing behind the pointers is ever mutated.
unsafe impl Sync for OwnerOnly {}

/// `text` NUL-terminated for a Windows API, which would read a NUL inside it
/// as its end and act on the prefix: refused instead.
fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut units: Vec<u16> = text.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a path holds a NUL character",
        ));
    }
    units.push(0);
    Ok(units)
}

/// Frees a `LocalAlloc`ed block (an SDDL conversion's or a security query's
/// result) when dropped.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from an API documented to allocate it
            // with `LocalAlloc` and hand it to the caller to `LocalFree`, and
            // this guard is its only owner.
            unsafe { LocalFree(self.0 as HLOCAL) };
        }
    }
}

/// The text of a wide, NUL-terminated string an API allocated.
///
/// SAFETY: `text` must point at a NUL-terminated UTF-16 string.
unsafe fn wide_text(text: *const u16) -> String {
    let mut len = 0;
    // SAFETY: the caller guarantees a terminating NUL within the allocation.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: the `len` units before the NUL were just read as initialized.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) })
}

/// `sid` in its `S-1-…` string form.
///
/// SAFETY: `sid` must point at a valid SID.
unsafe fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` is valid per the caller; `text` is a valid out pointer.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _free = Local(text.cast());
    // SAFETY: on success `text` is a NUL-terminated string the API allocated.
    Ok(unsafe { wide_text(text) })
}

/// The current process's user SID, as a string.
fn current_user() -> io::Result<String> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle valid for the
    // process; `token` is a valid out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            // SAFETY: the handle was opened above and is closed once, here.
            unsafe { CloseHandle(self.0) };
        }
    }
    let token = Token(token);
    let mut needed = 0u32;
    // SAFETY: a null buffer of length zero asks only for the needed size.
    unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
        return Err(error);
    }
    // A u64 buffer keeps the TOKEN_USER (pointer-aligned) correctly aligned.
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: `buffer` holds at least `needed` writable, aligned bytes.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success the buffer starts with a TOKEN_USER whose SID points
    // into the same buffer, which outlives this read.
    unsafe { sid_string((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// A self-relative security descriptor built from `sddl`, leaked for the
/// process's lifetime.
fn descriptor(sddl: &str) -> io::Result<PSECURITY_DESCRIPTOR> {
    let text = wide(OsStr::new(sddl))?;
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `text` is NUL-terminated; `descriptor` is a valid out pointer;
    // the size out pointer may be null.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(descriptor)
}

fn attributes(descriptor: PSECURITY_DESCRIPTOR) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    }
}

/// What an owner-only descriptor is for: a directory's is inherited by what
/// is created inside it, a file's has nothing to pass on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectKind {
    File,
    Directory,
}

/// The SDDL of an owner-only object owned by `user`: a protected DACL (`P`)
/// granting full file access (`FA`) to `user` and `SYSTEM`. A directory's
/// entries are inherited by everything created inside it (`OICI`), so what a
/// harness writes in a live area is owner-only too.
fn sddl(user: &str, kind: ObjectKind) -> String {
    let inherit = match kind {
        ObjectKind::Directory => "OICI",
        ObjectKind::File => "",
    };
    format!("O:{user}D:P(A;{inherit};FA;;;{user})(A;{inherit};FA;;;SY)")
}

fn owner_only() -> io::Result<&'static OwnerOnly> {
    static OWNER_ONLY: OnceLock<Result<OwnerOnly, i32>> = OnceLock::new();
    let built = OWNER_ONLY.get_or_init(|| {
        let build = || -> io::Result<OwnerOnly> {
            let user = current_user()?;
            Ok(OwnerOnly {
                file: attributes(descriptor(&sddl(&user, ObjectKind::File))?),
                directory: attributes(descriptor(&sddl(&user, ObjectKind::Directory))?),
                user,
            })
        };
        build().map_err(|error| error.raw_os_error().unwrap_or(0))
    });
    built
        .as_ref()
        .map_err(|code| io::Error::from_raw_os_error(*code))
}

/// Create the empty file `path`, owner-only from the moment it exists; an
/// `AlreadyExists` error where something is already there.
pub(super) fn create_file(path: &Path) -> io::Result<()> {
    let attributes = &owner_only()?.file;
    let path = wide(path.as_os_str())?;
    // SAFETY: `path` is NUL-terminated and `attributes` points at a valid
    // SECURITY_ATTRIBUTES whose descriptor lives for the process; the access
    // asked for (attributes only) suffices to create the file.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened and is closed once, here.
    unsafe { CloseHandle(handle) };
    Ok(())
}

/// Create the directory `path`, owner-only from the moment it exists.
pub(super) fn create_dir(path: &Path) -> io::Result<()> {
    let attributes = &owner_only()?.directory;
    let path = wide(path.as_os_str())?;
    // SAFETY: `path` is NUL-terminated and `attributes` points at a valid
    // SECURITY_ATTRIBUTES whose descriptor lives for the process.
    if unsafe { CreateDirectoryW(path.as_ptr(), attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Make the existing file or directory `path` owner-only: its owner the
/// current user and its DACL, no longer inherited, granting only that user
/// and `SYSTEM`.
pub(super) fn restrict(path: &Path) -> io::Result<()> {
    let owner_only = owner_only()?;
    let attributes = if std::fs::symlink_metadata(path)?.is_dir() {
        &owner_only.directory
    } else {
        &owner_only.file
    };
    let path = wide(path.as_os_str())?;
    // SAFETY: `path` is NUL-terminated and the descriptor is a valid
    // self-relative descriptor that lives for the process.
    if unsafe {
        SetFileSecurityW(
            path.as_ptr(),
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            attributes.lpSecurityDescriptor,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `sid` as a person reads it: `DOMAIN\name (S-…)`, or the SID string alone
/// where the account cannot be looked up.
///
/// SAFETY: `sid` must point at a valid SID.
unsafe fn account(sid: PSID) -> io::Result<String> {
    // SAFETY: `sid` is valid per the caller.
    let text = unsafe { sid_string(sid) }?;
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
    let mut kind: SID_NAME_USE = 0;
    // SAFETY: both buffers are writable for the lengths passed, `sid` is
    // valid, and a null system name looks up on the local machine.
    let found = unsafe {
        LookupAccountSidW(
            std::ptr::null(),
            sid,
            name.as_mut_ptr(),
            &mut name_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            &mut kind,
        )
    } != 0;
    if !found {
        return Ok(text);
    }
    let name = String::from_utf16_lossy(&name[..name_len as usize]);
    let domain = String::from_utf16_lossy(&domain[..domain_len as usize]);
    Ok(if domain.is_empty() {
        format!("{name} ({text})")
    } else {
        format!("{domain}\\{name} ({text})")
    })
}

/// Why the key file `path` is not the current user's alone, as the refusal
/// names it: an owner other than that user (who can rewrite its DACL), the
/// first other account it grants ([`foreign_grantee`]), or a DACL that is not
/// protected (it takes whatever its folder grants). `None` for a key only the
/// current user and `SYSTEM` can reach.
pub(super) fn key_exposure(path: &Path) -> io::Result<Option<String>> {
    let owner_only = owner_only()?;
    let user = wide(OsStr::new(&owner_only.user))?;
    let mut user_sid: PSID = std::ptr::null_mut();
    // SAFETY: `user` is NUL-terminated; `user_sid` is a valid out pointer.
    if unsafe { ConvertStringSidToSidW(user.as_ptr(), &mut user_sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let user_sid = Local(user_sid);
    let wide_path = wide(path.as_os_str())?;
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the path is NUL-terminated; the owner and DACL are asked for,
    // and `owner` and `descriptor` are valid out pointers.
    let status = unsafe {
        GetNamedSecurityInfoW(
            wide_path.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _free = Local(descriptor);
    // SAFETY: both SIDs are valid: the owner points into `descriptor`, alive
    // until `_free`, and the user's was parsed above.
    if owner.is_null() || unsafe { EqualSid(owner, user_sid.0) } == 0 {
        let named = if owner.is_null() {
            "no account".to_string()
        } else {
            // SAFETY: a non-null owner is a valid SID inside `descriptor`.
            unsafe { account(owner) }?
        };
        return Ok(Some(format!("its owner {named}, who can rewrite its DACL")));
    }
    if let Some(granted) = foreign_grantee(path)? {
        return Ok(Some(granted));
    }
    let (mut control, mut revision) = (0u16, 0u32);
    // SAFETY: `descriptor` is the valid descriptor just returned; both out
    // pointers are valid.
    if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((control & SE_DACL_PROTECTED == 0)
        .then(|| "whatever its folder grants (its DACL is inherited, not protected)".into()))
}

/// The first account other than the current user and `SYSTEM` that `path`'s
/// DACL grants anything to, named as [`account`] names it; `Everyone` for a
/// file with no DACL, which grants everyone everything. `None` for an
/// owner-only file.
pub(super) fn foreign_grantee(path: &Path) -> io::Result<Option<String>> {
    let owner_only = owner_only()?;
    let mut allowed: Vec<Local> = Vec::new();
    for sid in [owner_only.user.as_str(), SYSTEM_SID] {
        let text = wide(OsStr::new(sid))?;
        let mut parsed: PSID = std::ptr::null_mut();
        // SAFETY: `text` is NUL-terminated; `parsed` is a valid out pointer.
        if unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut parsed) } == 0 {
            return Err(io::Error::last_os_error());
        }
        allowed.push(Local(parsed));
    }
    let wide_path = wide(path.as_os_str())?;
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the path is NUL-terminated; only the DACL is asked for, and
    // `dacl` and `descriptor` are valid out pointers.
    let status = unsafe {
        GetNamedSecurityInfoW(
            wide_path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _free = Local(descriptor);
    if dacl.is_null() {
        return Ok(Some("Everyone (no DACL)".into()));
    }
    // SAFETY: a non-null DACL points into `descriptor`, alive until `_free`.
    let count = unsafe { (*dacl).AceCount };
    for index in 0..u32::from(count) {
        let mut ace: *mut c_void = std::ptr::null_mut();
        // SAFETY: `index` is below the DACL's own ACE count.
        if unsafe { GetAce(dacl, index, &mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: every ACE begins with an ACE_HEADER.
        let kind = unsafe { (*ace.cast::<ACE_HEADER>()).AceType };
        if DENYING_ACE_TYPES.contains(&kind) {
            continue;
        }
        if !PLAIN_ALLOWING_ACE_TYPES.contains(&kind) {
            // An object or other grant ACE no file needs: refused as one
            // this reader cannot place.
            return Ok(Some(format!("an ACE of type {kind}")));
        }
        // SAFETY: a plain allowing ACE is a 4-byte header and a 4-byte mask
        // followed by its SID, inside the ACE `GetAce` returned.
        let sid: PSID = unsafe { ace.cast::<u8>().add(8) }.cast();
        // SAFETY: both SIDs are valid: one from the ACE, one parsed above.
        if allowed
            .iter()
            .any(|allowed| unsafe { EqualSid(allowed.0, sid) } != 0)
        {
            continue;
        }
        // SAFETY: `sid` is the ACE's valid SID.
        return unsafe { account(sid) }.map(Some);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_created_directory_and_file_grant_only_the_owner_and_system() {
        let scratch = crate::io::scratch::ScratchDir::new("owner-only").unwrap();
        let dir = scratch.join("private");
        create_dir(&dir).unwrap();
        assert_eq!(foreign_grantee(&dir).unwrap(), None);
        let file = dir.join("file");
        create_file(&file).unwrap();
        assert_eq!(
            create_file(&file).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(foreign_grantee(&file).unwrap(), None);
        // A file created inside inherits the directory's owner-only entries.
        let inherited = dir.join("inherited");
        std::fs::write(&inherited, "x").unwrap();
        assert_eq!(foreign_grantee(&inherited).unwrap(), None);
    }

    #[test]
    fn a_path_holding_a_nul_is_refused_and_its_prefix_left_uncreated() {
        let scratch = crate::io::scratch::ScratchDir::new("owner-only-nul").unwrap();
        let prefix = scratch.join("prefix");
        let held = std::path::PathBuf::from(format!("{}\0suffix", prefix.display()));
        assert_eq!(
            create_dir(&held).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            create_file(&held).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!prefix.exists());
    }

    #[test]
    fn a_file_granting_another_account_names_it_until_restricted() {
        let scratch = crate::io::scratch::ScratchDir::new("owner-only-grant").unwrap();
        let file = scratch.join("key");
        std::fs::write(&file, "x").unwrap();
        restrict(&file).unwrap();
        assert_eq!(foreign_grantee(&file).unwrap(), None);
        let granted = std::process::Command::new("icacls")
            .arg(&file)
            .args(["/grant", "*S-1-5-32-545:R"])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
        let named = foreign_grantee(&file).unwrap().expect("a foreign grantee");
        assert!(named.contains("S-1-5-32-545"), "{named}");
        restrict(&file).unwrap();
        assert_eq!(foreign_grantee(&file).unwrap(), None);
    }

    #[test]
    fn a_key_inheriting_its_folders_entries_or_owned_by_another_account_is_named() {
        let scratch = crate::io::scratch::ScratchDir::new("owner-only-key").unwrap();
        // In an owner-only folder, so what the key inherits grants no one else.
        let dir = scratch.join("private");
        create_dir(&dir).unwrap();
        let key = dir.join("key");
        std::fs::write(&key, "x").unwrap();
        restrict(&key).unwrap();
        assert_eq!(key_exposure(&key).unwrap(), None);
        let icacls = |args: &[&str]| {
            std::process::Command::new("icacls")
                .arg(&key)
                .args(args)
                .output()
                .unwrap()
        };
        // Inheritance back on: still no foreign entry of its own, but no
        // longer the file's alone to decide.
        let inherited = icacls(&["/inheritance:e"]);
        assert!(inherited.status.success(), "{inherited:?}");
        let named = key_exposure(&key).unwrap().expect("an inherited DACL");
        assert!(named.contains("inherited, not protected"), "{named}");
        restrict(&key).unwrap();
        assert_eq!(key_exposure(&key).unwrap(), None);
        // Handing the key to `Administrators` takes an elevated token, which
        // the hosted runner has; elsewhere that half cannot be set up.
        let handed = icacls(&["/setowner", "*S-1-5-32-544"]);
        if !handed.status.success() {
            assert!(
                std::env::var_os("GITHUB_ACTIONS").is_none(),
                "the hosted runner could not hand the key over: {handed:?}"
            );
            return;
        }
        let named = key_exposure(&key).unwrap().expect("a foreign owner");
        assert!(
            named.contains("its owner") && named.contains("S-1-5-32-544"),
            "{named}"
        );
        restrict(&key).unwrap();
        assert_eq!(key_exposure(&key).unwrap(), None);
    }

    #[test]
    fn the_owner_only_sddl_is_protected_and_names_only_the_user_and_system() {
        assert_eq!(
            sddl("S-1-5-21-1", ObjectKind::File),
            "O:S-1-5-21-1D:P(A;;FA;;;S-1-5-21-1)(A;;FA;;;SY)"
        );
        assert_eq!(
            sddl("S-1-5-21-1", ObjectKind::Directory),
            "O:S-1-5-21-1D:P(A;OICI;FA;;;S-1-5-21-1)(A;OICI;FA;;;SY)"
        );
    }
}
