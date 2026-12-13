//! Test-only crate; the journeys are `tests/cli.rs`.

/// Where a journey whose domain hosts a sealed Claude Code turn makes its
/// scratch directory (`ScratchDir::under(&short_temp_root(), tag)`): `/tmp`
/// on Unix. Claude Code's sandbox binds a unix socket under its live area's
/// `tmp`, so a domain root must stay within the socket budget (47 bytes on
/// Linux, 56 on macOS) — and macOS's own temp directory
/// (`/var/folders/<..>/T/`) is too deep to hold one. Elsewhere it is the host
/// temp directory, where no such socket is bound.
#[must_use]
pub fn short_temp_root() -> std::path::PathBuf {
    if cfg!(unix) {
        std::path::PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// The Claude Code release the mock harness reports (`MOCK_CLAUDE_VERSION`)
/// to a sealed run, which spawns only a release whose `--version` names one
/// at or past `sandbox::CLAUDE_MIN_VERSION`: the mock otherwise answers
/// `--version` with its turn's output, which names none.
pub const SEALED_CLAUDE_VERSION: &str = "2.1.337";

/// A POSIX shell to run a fixture's `sh` text with: `/bin/sh` on Unix, and on
/// Windows Git for Windows' `sh.exe` (`%ProgramFiles%\Git\bin`, present on
/// every GitHub-hosted Windows runner), named by its absolute path so a
/// journey depends on nothing it did not put on `PATH`.
#[must_use]
pub fn sh() -> std::path::PathBuf {
    if cfg!(windows) {
        let program_files =
            std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into());
        let sh = std::path::Path::new(&program_files).join("Git\\bin\\sh.exe");
        assert!(
            sh.is_file(),
            "{} is missing: the domain journeys run their fixtures with Git for Windows' sh",
            sh.display()
        );
        sh
    } else {
        std::path::PathBuf::from("/bin/sh")
    }
}

/// Write an executable fixture at `path` that runs `body` as POSIX `sh`, and
/// return the path to run it by.
///
/// On Unix that is `path` itself, a `#!/bin/sh` script. Windows runs no
/// shebang, so there the body is `<path>.sh` and the fixture is `<path>.cmd`,
/// an npm-shaped command shim around [`sh`] — the shape oneharness already
/// spawns directly when an argument is multi-line, which cmd.exe cannot carry.
/// The shim names a digest of the body, so a changed body is a changed
/// executable to anything keyed on the file it runs, as on Unix. The body runs
/// with `MSYS_NO_PATHCONV=1`, so a `/`-led argument it hands a Windows program
/// reaches it as written.
///
/// # Panics
///
/// When a file cannot be written, or `path` names no file.
#[must_use]
pub fn sh_fixture(path: &std::path::Path, body: &str) -> std::path::PathBuf {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    if cfg!(windows) {
        use std::hash::{Hash, Hasher};
        let script = path.with_file_name(format!("{name}.sh"));
        std::fs::write(&script, format!("export MSYS_NO_PATHCONV=1\n{body}\n")).unwrap();
        let mut digest = std::collections::hash_map::DefaultHasher::new();
        body.hash(&mut digest);
        let shim = path.with_file_name(format!("{name}.cmd"));
        std::fs::write(
            &shim,
            format!(
                "@ECHO off\r\nREM fixture {:016x}\r\nSETLOCAL\r\nSET dp0=%~dp0\r\n\
                 SET \"_prog={}\"\r\n\"%_prog%\" \"%dp0%\\{name}.sh\" %*\r\n",
                digest.finish(),
                sh().display(),
            ),
        )
        .unwrap();
        shim
    } else {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_path_buf()
    }
}

/// Make `path` unreadable to this process, failing the journey when it still
/// reads: mode `000` on Unix (which a superuser bypasses), and on Windows an
/// entry denying everyone `FILE_READ_DATA` — reading only, so the file is
/// still removed with its scratch directory.
///
/// # Panics
///
/// When the change cannot be made, or `path` still reads after it.
pub fn make_unreadable(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    #[cfg(windows)]
    {
        let denied = std::process::Command::new("icacls")
            .arg(path)
            .args(["/deny", "*S-1-1-0:(RD)"])
            .output()
            .unwrap();
        assert!(denied.status.success(), "{denied:?}");
    }
    assert!(
        std::fs::read(path).is_err(),
        "{} is still readable: this journey cannot run as a superuser",
        path.display()
    );
}

/// Link `link` to `target` as a symbolic link, `target` read relative to
/// `link`'s directory as the link itself reads it. On Windows a target that
/// is a directory gets a directory link and anything else (a missing target
/// included) a file link; Windows creates them only for an account holding
/// the privilege, as the GitHub-hosted runners' administrator does.
///
/// # Panics
///
/// When the link cannot be made.
pub fn symlink(target: impl AsRef<std::path::Path>, link: &std::path::Path) {
    let target = target.as_ref();
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let resolved = link
            .parent()
            .map_or_else(|| target.to_path_buf(), |parent| parent.join(target));
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(target, link).unwrap();
        } else {
            std::os::windows::fs::symlink_file(target, link).unwrap();
        }
    }
}

/// `path` spelled the way a domain spells its root and everything under it:
/// canonicalized (macOS's `/var` and `/tmp` resolved through their links) and,
/// on a Windows drive path, without the `\\?\` prefix `canonicalize` adds,
/// which a child's environment and a harness's rules never carry.
///
/// # Panics
///
/// When `path` does not exist.
#[must_use]
pub fn resolved(path: &std::path::Path) -> std::path::PathBuf {
    let canonical = path.canonicalize().unwrap();
    match canonical
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
    {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => std::path::PathBuf::from(rest),
        _ => canonical,
    }
}
