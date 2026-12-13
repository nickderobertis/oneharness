//! A person's command run inside a domain: a live area of its own, the sealed
//! environment, and the area removed when the command ends.
use super::{CloseOutcome, Domain, DomainError, LiveArea, LiveOwnership};
use crate::domain::harness::HarnessIdentity;
use crate::io::billing::{prepare, sealed_environment, SCRUBBED_ENV, UNSET_HOME_ENV};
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
    /// A `--harness` session's working directory is outside the live area,
    /// its sandbox's one writable directory, so nothing was started.
    #[error("a harness session runs only from inside the domain's live area")]
    OutsideLive,
    /// Claude Code's sandbox could not bind its bridge socket under the live
    /// area's `tmp`: the message names the socket path, its length and the
    /// platform's limit.
    #[error("{0}")]
    SandboxSocket(String),
    /// The run-level allowlist the harness session would apply cannot be
    /// resolved (a `$NAME` it names is unset, for one).
    #[error("the harness session's allowlist cannot be resolved")]
    Allowlist,
    /// The harness session would carry a run-level allowlist that `run`
    /// withholds for the same sealed harness on this platform (every harness
    /// but sealed Codex on Windows, and a harness with no proven per-run mechanism
    /// everywhere),
    /// so nothing was started: the message names the harness, the withheld
    /// rules and the reason.
    #[error("{0}")]
    AllowlistWithheld(String),
    /// A sealed session of the harness is refused here, as a sealed `run`
    /// of it is, before anything is started: it has no sandbox on this
    /// platform (Claude Code on native Windows), or its variant carries an
    /// argument that escapes its sandbox. The message names the harness and
    /// the reason, as `run`'s refusal does.
    #[error("{0}")]
    Refused(String),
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
        self.exec_reporting(harness, command)
            .map(|(outcome, _)| outcome)
    }

    /// [`Domain::exec`], with what closing its live area did to the domain's
    /// shared files (`None` when the command ran in an area it inherited,
    /// which its opener closes).
    ///
    /// Inside a live area of this domain (`domain exec` nested in another)
    /// the command runs in that area and leaves it. A `harness` session runs
    /// under its harness's sandbox, writable only in the area, so it starts
    /// only from a working directory inside an area it inherits.
    ///
    /// # Errors
    ///
    /// As [`Domain::exec`], and [`ExecError::OutsideLive`] for a `harness`
    /// session started outside the area.
    pub fn exec_reporting(
        &self,
        harness: Option<&HarnessIdentity>,
        command: &[String],
    ) -> Result<(ExecOutcome, Option<CloseOutcome>), ExecError> {
        let (program, arguments) = command.split_first().ok_or(ExecError::Spawn)?;
        if let Some(harness) = harness {
            let cleared = self.variant(harness.as_str()).is_some_and(|variant| {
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
            // Refused where `run` refuses the same variant sealed: a harness
            // with no sandbox here, or a variant argument escaping it.
            if let Some(why) = crate::domain::sandbox::sealed_refusal(
                harness,
                self.environment().args_for(harness.as_str()),
                crate::domain::sandbox::SealedPlatform::current(),
            ) {
                return Err(ExecError::Refused(why));
            }
            crate::io::billing::sealed_platform_preflight(
                harness,
                self.environment().args_for(harness.as_str()),
            )
            .map_err(ExecError::Refused)?;
        }
        // The key is needed by everything a sealed command records; without
        // it nothing is opened.
        self.store()?;
        let inherited = self.inherited_live()?;
        if harness.is_some() {
            let cwd = std::env::current_dir().map_err(|_| ExecError::OutsideLive)?;
            let inside = inherited
                .as_ref()
                .is_some_and(|live| super::resolving_path(&cwd).starts_with(live.path()));
            if !inside {
                return Err(ExecError::OutsideLive);
            }
            if crate::io::billing::first_unreadable_skill(self).is_some() {
                return Err(DomainError::Invalid.into());
            }
        }
        if harness.is_some_and(|harness| harness.base() == "claude-code") {
            if let Some(why) = inherited.as_ref().and_then(LiveArea::claude_socket_refusal) {
                return Err(ExecError::SandboxSocket(why));
            }
        }
        let rules = match harness {
            Some(harness) => self.resolved_rules(harness)?,
            None => Vec::new(),
        };
        let (live, ownership) = match inherited {
            Some(live) => (live, LiveOwnership::Inherited),
            None => (
                self.open_live(crate::io::confidentiality::fresh_live_id()?.as_str())?,
                LiveOwnership::Owned,
            ),
        };
        let release = |live: LiveArea| -> Result<Option<CloseOutcome>, DomainError> {
            match ownership {
                LiveOwnership::Owned => live.close().map(Some),
                LiveOwnership::Inherited => Ok(None),
            }
        };
        // `None` is a billing refusal; anything else is the area's own failure.
        let prepared = match harness {
            Some(harness) => prepare(self, harness.as_str(), &live, true)
                .map_err(|_| None)
                .and_then(|environment| {
                    self.seal_session(harness, &environment, &live, &rules)
                        .map_err(Some)?;
                    Ok(environment)
                }),
            None => sealed_environment(&live).map_err(Some),
        };
        let environment = match prepared {
            Ok(environment) => environment,
            Err(failure) => {
                let closed = release(live)?;
                return match failure {
                    None => Ok((ExecOutcome::Billing, closed)),
                    // llmlint: ignore[changed_behavior_has_e2e] Reaching this arm needs a directory creation to fail inside a live area this call made an instant earlier (a full disk, or a same-user swap the documented threat model excludes), which no journey can arrange; the close above it is this same path's, driven by the billing refusals in `exec_with_a_harness_verifies_its_billing_before_the_command_starts`.
                    Some(error) => Err(error.into()),
                };
            }
        };
        let mut child = Command::new(program);
        let unset_identity = crate::io::billing::unset_git_identity(&environment);
        child.args(arguments).envs(environment);
        for name in SCRUBBED_ENV.iter().chain(&UNSET_HOME_ENV) {
            child.env_remove(name);
        }
        for name in unset_identity {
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
        let closed = release(live);
        let status = status.map_err(|_| ExecError::Spawn)?;
        let closed = closed?;
        Ok((ExecOutcome::Exited(exit_status(status)), closed))
    }

    /// The run-level `allowed_tools` a session of `harness` applies, each
    /// `$NAME` command resolved against the environment its variant sets
    /// over this process's.
    fn resolved_rules(
        &self,
        harness: &HarnessIdentity,
    ) -> Result<Vec<crate::domain::grant::ResolvedRule>, ExecError> {
        let base = harness.base();
        let spec = harness.spec();
        let harness = harness.as_str();
        let rules = self.environment().allowed_tools_for(harness);
        if rules.is_empty() {
            return Ok(Vec::new());
        }
        let project = std::env::current_dir().map_err(|_| ExecError::Allowlist)?;
        let env = crate::io::identity::variant_environment(self.environment(), harness, &project)
            .map_err(|_| ExecError::Allowlist)?;
        let unset = self
            .variant(harness)
            .map(|variant| variant.unset_env.clone())
            .unwrap_or_default();
        let lookup = |name: &str| {
            if unset.iter().any(|removed| removed == name) {
                return None;
            }
            env.iter()
                .rev()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
                .or_else(|| std::env::var(name).ok())
        };
        let resolved = crate::domain::grant::resolve(
            rules,
            crate::domain::mode::PermissionMode::Default,
            &lookup,
        )
        .map_err(|_| ExecError::Allowlist)?;
        // The session applies the allowlist exactly where `run` would for
        // the same harness, and, being sealed, refuses where `run` refuses.
        let platform = crate::domain::grant::platform_withheld_reason_for(
            spec,
            crate::domain::grant::GrantPolicy::Sealed,
        );
        if let crate::domain::grant::GrantPlan::Withheld(diagnostic) =
            crate::domain::grant::plan(base, &resolved, platform.as_deref())
        {
            return Err(ExecError::AllowlistWithheld(format!(
                "`{harness}` withholds the run-level allowlist: {}",
                diagnostic.message
            )));
        }
        // A rule Codex's Windows hook shell cannot carry is refused here, as
        // `run` refuses it, before any live area opens.
        if base == "codex" {
            super::sealed_codex_guard(&[], resolved.rules())
                .map_err(|unquotable| ExecError::Refused(unquotable.to_string()))?;
        }
        Ok(resolved.rules().to_vec())
    }

    /// Put a harness session's sandbox and allowlist into the fresh
    /// configuration directory `environment` names: Claude Code's user
    /// settings, or the sealed Codex home's sandbox and guard hook.
    fn seal_session(
        &self,
        harness: &HarnessIdentity,
        environment: &[(String, String)],
        live: &LiveArea,
        rules: &[crate::domain::grant::ResolvedRule],
    ) -> Result<(), DomainError> {
        let named = |name: &str| {
            environment
                .iter()
                .rev()
                .find(|(key, _)| key == name)
                .map(|(_, value)| std::path::PathBuf::from(value))
        };
        if harness.base() == "claude-code" {
            let config = named("CLAUDE_CONFIG_DIR").ok_or(DomainError::Invalid)?;
            crate::io::billing::seal_claude_config(&config, live.path(), rules)
                .map_err(|_| DomainError::Io)?;
        } else if harness.base() == "codex" {
            let home = named("CODEX_HOME").ok_or(DomainError::Invalid)?;
            // The session starts here: this directory and its git worktree
            // root are the projects `codex` would trust itself.
            let mut untrusted = Vec::new();
            if let Ok(cwd) = std::env::current_dir() {
                let root = std::process::Command::new("git")
                    .args(["rev-parse", "--show-toplevel"])
                    .current_dir(&cwd)
                    .stderr(std::process::Stdio::null())
                    .output()
                    .ok()
                    .filter(|output| output.status.success())
                    .and_then(|output| String::from_utf8(output.stdout).ok())
                    .map(|root| std::path::PathBuf::from(root.trim_end()));
                untrusted.push(super::resolving_path(&cwd));
                untrusted.extend(root);
            }
            crate::io::billing::seal_codex_home(
                &home,
                live.path(),
                &super::sealed_codex_guard(&[], rules).map_err(|_| DomainError::Invalid)?,
                &untrusted,
                crate::domain::sandbox::codex_windows_sandbox(
                    self.environment().args_for(harness.as_str()),
                ),
            )
            .map_err(|_| DomainError::Io)?;
        }
        Ok(())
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
