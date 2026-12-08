//! `oneharness interrupt --session <NAME>`: abort a running turn from outside.
//!
//! A separate process from the `run --control` it addresses — the reason turn
//! control is a socket at all. It resolves the same `<session-dir>/control/
//! <NAME>.sock` the run opened, sends one request frame, and prints the run's
//! answer verbatim so a supervisor reads exactly what the run decided.
//!
//! Two refusals are answered here rather than over the wire, because they are
//! knowable without a live run: a harness with no control mechanism
//! (`unsupported`, read from the session store's harness binding) and a socket
//! nobody is listening on (`not_running`).

use oneharness_core::domain::control::{
    sealed_socket_path, socket_path, ControlReason, ControlRequest, ControlResponse, RedirectInput,
};
use oneharness_core::domain::harness;
use oneharness_core::errors::OneharnessError;
use oneharness_core::io::control;
use oneharness_core::io::session as session_io;

use crate::cli::InterruptArgs;
use crate::commands::{print_report, printable};

type SealedContext = (
    oneharness_core::io::confidentiality::Domain,
    oneharness_core::io::confidentiality::LiveArea,
);

pub fn run(args: &InterruptArgs) -> Result<i32, OneharnessError> {
    let cwd = args
        .cwd
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let sealed = sealed_context(&cwd)?;
    let is_sealed = sealed.is_some();
    run_inner(args, sealed).map_err(|error| {
        if is_sealed {
            crate::commands::domain::error()
        } else {
            error
        }
    })
}

fn run_inner(args: &InterruptArgs, sealed: Option<SealedContext>) -> Result<i32, OneharnessError> {
    // Validated before anything is resolved: a redirection that cannot be
    // carried is the supervisor's mistake, and it should hear about it while the
    // turn it meant to redirect is still running. The format pair likewise —
    // an interrupt refused for its flags must not have been delivered.
    let request = match args.input.as_deref() {
        Some(input) => ControlRequest::redirect(
            RedirectInput::new(input)
                .map_err(|reason| OneharnessError::ControlInputInvalid { reason })?,
        ),
        None => ControlRequest::interrupt(),
    };
    let cwd = args
        .cwd
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    // A `--session-dir` that cannot be spelled as UTF-8 is refused rather than
    // dropped: silently falling back to the default store would report
    // `not_running` for a run that is very much running.
    let configured = match args.session_dir.as_deref() {
        Some(path) => Some(
            path.to_str()
                .ok_or_else(|| OneharnessError::SessionDirInvalid {
                    path: path.display().to_string(),
                })?,
        ),
        None => None,
    };
    let dir = match &sealed {
        Some((_, live)) => live.path().join("session"),
        None => session_io::resolve_dir(configured).ok_or(OneharnessError::ControlNoSessionDir)?,
    };

    // The same address the run built, from the same `(dir, name)`. An address
    // this platform cannot bind is a usage error here too: no run could be
    // listening on it, and reporting `not_running` would blame the run for the
    // store's depth.
    // A sealed run's socket is inside its domain, bound whatever the root's
    // depth, so it is dialled the same way rather than refused for its length.
    let path = if sealed.is_some() {
        sealed_socket_path(&dir, &args.session)
    } else {
        socket_path(&dir, &args.session)
            .map_err(|source| OneharnessError::ControlSocketAddress { source })?
    };
    let mut raw_response = String::new();
    let mut response = refuse_unsupported(&dir, &cwd, &args.session).unwrap_or_else(|| {
        let observe = |frame: &str| raw_response = frame.to_string();
        if sealed.is_some() {
            control::send_sealed_observed(&path, &request, observe)
        } else {
            control::send_observed(&path, &request, observe)
        }
    });
    if let Some((domain, live)) = sealed {
        // The run serving THIS session recorded its history id in the area;
        // an area shared by several sessions holds one record each. A session
        // no run began here has no record to hold the evidence, and is refused.
        let id = live
            .session_history(&oneharness_core::domain::control::SealedSessionKey::of(
                &args.session,
            ))
            .map_err(|_| crate::commands::domain::error())?
            .ok_or_else(crate::commands::domain::error)?;
        let mut evidence = serde_json::to_vec(
            &serde_json::json!({"type":"interrupt","request":request,"response":response,"raw_response":raw_response}),
        )
        .map_err(|_| crate::commands::domain::error())?;
        evidence.push(b'\n');
        domain
            .store()
            .map_err(|_| crate::commands::domain::error())?
            .put("history", &id, &evidence)
            .map_err(|_| crate::commands::domain::error())?;
        if let ControlResponse::Refused { error, .. } = &mut response {
            *error = "interrupt refused".into();
        }
    }

    // Through the shared writer, not `println!`: a supervisor piping this into
    // `head`, or dying between the interrupt and reading its answer, closes
    // stdout — and `println!` panics on that instead of reporting it. The same
    // writer every other JSON-emitting command uses, so the answer frame fails
    // the way a report does.
    print_report(&response, args.stdout, render_text)?;
    Ok(i32::from(!response.is_ok()))
}

fn sealed_context(cwd: &std::path::Path) -> Result<Option<SealedContext>, OneharnessError> {
    let loaded = match oneharness_core::io::config::load(&[], false, cwd) {
        Ok(loaded) => loaded,
        Err(_) if std::env::var_os("ONEHARNESS_DOMAIN").is_some() => {
            return Err(crate::commands::domain::error())
        }
        Err(_) => return Err(crate::commands::domain::error()),
    };
    let Some(domain) = oneharness_core::io::confidentiality::Domain::from_config(&loaded.config)
        .map_err(|_| crate::commands::domain::error())?
    else {
        return Ok(None);
    };
    let live = domain
        .inherited_live()
        .map_err(|_| crate::commands::domain::error())?
        .ok_or_else(crate::commands::domain::error)?;
    Ok(Some((domain, live)))
}

/// The answer for a person: served (by which mechanism, and whether the
/// redirection was delivered as the next turn's prompt) or refused (the reason token and the run's own
/// words).
fn render_text(response: &ControlResponse) -> String {
    match response {
        ControlResponse::Served {
            mechanism,
            redirected,
        } => format!(
            "interrupt served via {} · redirection {}\n",
            mechanism.as_str(),
            if *redirected { "delivered" } else { "none" }
        ),
        ControlResponse::Refused { error, reason } => {
            format!(
                "interrupt refused ({}): {}\n",
                reason.as_str(),
                printable(error)
            )
        }
    }
}

/// The `unsupported` refusal, when the store says this session is bound to a
/// harness with no control mechanism. `None` means "ask the run": either the
/// session is unknown here (so the socket is the only authority) or its harness
/// is control-capable.
///
/// Answering from the store matters because it is the one refusal a supervisor
/// can get *before* wasting a dispatch: a harness that can never be interrupted
/// says so whether or not a run happens to be alive.
///
/// The store read is validated at the boundary by the record's own type: a
/// `harness` that is not a well-formed
/// [`oneharness_core::domain::harness::HarnessIdentity`] fails to deserialize and
/// [`session_io::read`] reports no record, so the only value reaching the
/// registry here is one parsing already proved names a harness.
///
/// Deliberately NOT filtered through
/// [`oneharness_core::domain::session::resumable`], unlike the `run` path. That
/// filter drops a record whose *token* this build will not resume;
/// control capability is a property of the adapter, which every store version
/// records faithfully — a `0.1` record's bare `"cursor"` answers "can this ever be
/// interrupted?" exactly as well as a qualified one. Dropping it would make a
/// supervisor spend a dispatch to learn what the store already knew.
fn refuse_unsupported(
    dir: &std::path::Path,
    cwd: &std::path::Path,
    name: &str,
) -> Option<ControlResponse> {
    let record = session_io::read(&session_io::session_path(dir, cwd, name))?;
    // The record's identity is variant-qualified (`claude-code:alternate`), and
    // control is a property of the adapter, so read the registry entry off the
    // identity rather than looking the whole composed id up as a bare harness id.
    let spec = record.harness.spec();
    if spec.control.is_some() {
        return None;
    }
    Some(ControlResponse::refused(
        format!(
            "harness `{}` has no out-of-band turn control (control-capable: {})",
            spec.id,
            control_capable_ids()
        ),
        ControlReason::Unsupported,
    ))
}

/// The comma-joined ids of every control-capable harness, for the diagnostic.
fn control_capable_ids() -> String {
    let ids: Vec<&str> = harness::all()
        .iter()
        .filter(|spec| spec.control.is_some())
        .map(|spec| spec.id)
        .collect();
    if ids.is_empty() {
        "none".to_string()
    } else {
        ids.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oneharness_core::domain::control::ControlShape;

    #[test]
    fn text_view_says_served_or_refused_with_the_reason_and_redirection() {
        assert_eq!(
            render_text(&ControlResponse::Served {
                mechanism: ControlShape::CodexAppServer,
                redirected: true,
            }),
            "interrupt served via codex-app-server · redirection delivered\n"
        );
        assert_eq!(
            render_text(&ControlResponse::Served {
                mechanism: ControlShape::ClaudeControlRequest,
                redirected: false,
            }),
            "interrupt served via claude-control-request · redirection none\n"
        );
        assert_eq!(
            render_text(&ControlResponse::refused(
                "no run is listening\u{1b}[0m".to_string(),
                ControlReason::NotRunning,
            )),
            "interrupt refused (not_running): no run is listening [0m\n"
        );
    }
}
