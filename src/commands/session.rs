//! `oneharness session <SUBCOMMAND>`: read what a named session holds.
//!
//! `session context` is a library call
//! ([`oneharness_core::io::context::session_context`]); this shell turns the
//! flags into its request and prints the answer.

use oneharness_core::domain::render::render_session_context_text;
use oneharness_core::errors::OneharnessError;
use oneharness_core::io::context::{session_context, ContextRequest};

use crate::cli::{SessionArgs, SessionCommand, SessionContextArgs};
use crate::commands::print_report;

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
    print_report(&answer, args.stdout, render_session_context_text)?;
    Ok(0)
}
