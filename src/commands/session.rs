//! `oneharness session <SUBCOMMAND>`: read what a named session holds.
//!
//! `session context` is a library call
//! ([`oneharness_core::io::context::session_context`]); this shell turns the
//! flags into its request and prints the answer.

use oneharness_core::domain::context::{ContextStatus, SessionContext};
use oneharness_core::errors::OneharnessError;
use oneharness_core::io::context::{session_context, ContextRequest};

use crate::cli::{SessionArgs, SessionCommand, SessionContextArgs};
use crate::commands::{print_report, printable};

pub fn run(args: &SessionArgs) -> Result<i32, OneharnessError> {
    match &args.command {
        SessionCommand::Context(args) => context(args),
    }
}

impl From<&SessionContextArgs> for ContextRequest {
    fn from(args: &SessionContextArgs) -> Self {
        Self {
            cwd: args.cwd.clone().unwrap_or_else(|| {
                std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
            }),
            session: args.session.to_string(),
            session_dir: args.session_dir.clone(),
        }
    }
}

/// Both statuses are answers, so both exit 0; only a refused invocation
/// (exit 2, through the caller) is not.
fn context(args: &SessionContextArgs) -> Result<i32, OneharnessError> {
    let answer = session_context(&ContextRequest::from(args), &args.config, args.no_config)?;
    print_report(&answer, args.stdout, render_text)?;
    Ok(0)
}

fn render_text(answer: &SessionContext) -> String {
    let on = answer
        .harness
        .as_deref()
        .map_or_else(String::new, |harness| format!(" on {harness}"));
    let tokens = answer
        .context_tokens
        .map_or_else(String::new, |tokens| format!(" · context {tokens} tokens"));
    let mut out = format!(
        "{status} · session {session}{on}{tokens}\n",
        status = answer.status.as_str(),
        session = printable(&answer.session),
    );
    if let Some(reason) = &answer.reason {
        let label = match answer.status {
            ContextStatus::Resumable => "size unknown",
            ContextStatus::NotResumable => "why",
        };
        out.push_str(&format!("  {label}: {}\n", printable(reason)));
    }
    out
}
