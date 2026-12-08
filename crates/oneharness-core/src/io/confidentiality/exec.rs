//! A person's command run inside a domain: a live area of its own, the sealed
//! environment, and the area removed when the command ends.
use super::{Domain, DomainError};
use crate::domain::harness::HarnessIdentity;
use crate::io::billing::{prepare, sealed_environment, SCRUBBED_ENV};
use std::process::Command;
use std::time::Duration;

/// How a command asked to run inside a domain ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExecOutcome {
    /// The command ran and exited with this status (128 plus the signal that
    /// ended it, where one did).
    Exited(i32),
    /// The harness variant's billing could not be verified, so the command was
    /// never started.
    Billing,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecError {
    /// `harness` names no variant this domain clears on its billing.
    #[error("the harness variant is not cleared for this confidentiality domain")]
    NotCleared,
    #[error("the command could not be started")]
    Spawn,
    #[error(transparent)]
    Domain(#[from] DomainError),
}

impl Domain {
    /// Run `command` inside a live area this call opens and closes, with the
    /// sealed environment. `harness` names a cleared `<id>:<variant>` whose
    /// billing is verified, and whose credential and fresh configuration
    /// directory join that environment, before the command starts.
    ///
    /// The command keeps this process's working directory and standard
    /// streams. A nested `oneharness run` inherits the area and leaves it.
    ///
    /// # Errors
    ///
    /// `command` is empty or cannot be started, `harness` is not a variant
    /// this domain clears, or the domain's own storage fails.
    pub fn exec(
        &self,
        harness: Option<&HarnessIdentity>,
        command: &[String],
    ) -> Result<ExecOutcome, ExecError> {
        let harness = harness.map(HarnessIdentity::as_str);
        let (program, arguments) = command.split_first().ok_or(ExecError::Spawn)?;
        if let Some(harness) = harness {
            let cleared = self.variant(harness).is_some_and(|variant| {
                variant
                    .cleared_domains
                    .iter()
                    .flatten()
                    .any(|name| name == self.name())
                    && self
                        .declaration()
                        .billing
                        .is_none_or(|billing| variant.billing == Some(billing))
            });
            if !cleared {
                return Err(ExecError::NotCleared);
            }
        }
        // The key is needed by everything a sealed command records; without
        // it nothing is opened.
        self.store()?;
        let live = self.open_live(&uuid::Uuid::now_v7().to_string())?;
        // `None` is a billing refusal; anything else is the area's own failure.
        let prepared = match harness {
            Some(harness) => prepare(self, harness, &live, true).map_err(|_| None),
            None => sealed_environment(&live).map_err(Some),
        };
        let environment = match prepared {
            Ok(environment) => environment,
            Err(failure) => {
                live.close()?;
                return match failure {
                    None => Ok(ExecOutcome::Billing),
                    // llmlint: ignore[changed_behavior_has_e2e] Reaching this arm needs a directory creation to fail inside a live area this call made an instant earlier (a full disk, or a same-user swap the documented threat model excludes), which no journey can arrange; the close above it is this same path's, driven by the billing refusals in `exec_with_a_harness_verifies_its_billing_before_the_command_starts`.
                    Some(error) => Err(error.into()),
                };
            }
        };
        let mut child = Command::new(program);
        child.args(arguments).envs(environment);
        for name in SCRUBBED_ENV {
            child.env_remove(name);
        }
        let status = child.spawn().and_then(|mut child| loop {
            if let Some(status) = child.try_wait()? {
                break Ok(status);
            }
            // A stop asked of this process is passed on, so the area is still
            // closed behind a command that would otherwise outlive it.
            if crate::io::cancel::signal_cancel_requested() {
                terminate(&mut child);
                break child.wait();
            }
            std::thread::sleep(Duration::from_millis(20));
        });
        let closed = live.close();
        let status = status.map_err(|_| ExecError::Spawn)?;
        closed?;
        Ok(ExecOutcome::Exited(exit_status(status)))
    }
}

#[cfg(unix)]
fn terminate(child: &mut std::process::Child) {
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // SAFETY: `pid` is this function's own unreaped child, so the id
        // cannot have been reused; `kill` touches no memory.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}
// llmlint: ignore[changed_behavior_has_e2e] Reaching this needs a console control event delivered to a child process tree on Windows, which no portable test harness in this repository can send; the Unix journey `exec_stopped_by_a_signal_ends_its_command_and_closes_the_live_area` drives the loop that calls it, and this body is the standard library's own `Child::kill`.
#[cfg(not(unix))]
fn terminate(child: &mut std::process::Child) {
    let _ = child.kill();
}

#[cfg(unix)]
fn exit_status(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .unwrap_or(1)
}
#[cfg(not(unix))]
fn exit_status(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}
