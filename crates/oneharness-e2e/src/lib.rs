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
