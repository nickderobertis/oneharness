//! Pure core: no process, filesystem, env, clock, or terminal I/O lives here.
//! These modules build commands, shape the report, and parse output; all real
//! I/O stays behind the `io` and `commands` boundaries.

// The shared Codex app-server's environment, pool key and frame ownership.
pub mod answer_settings;
pub mod app_server;
pub mod batch;
// The declared capability surface the parity gate reconciles against.
pub mod capability;
pub mod compact;
pub mod config;
// Whether a named session's conversation can be resumed, and its size.
pub mod context;
pub mod control;
// Reading a `crush run` reply its stdout cut short back from crush's session
// store. Internal: only `io::crush_store` reads it.
pub(crate) mod crush_store;
pub mod dialogue;
pub mod events;
pub mod fallback;
// The `files_changed` event every Rust consumer reads through these types.
pub mod file_changes;
pub mod gate;
// The run-level allowlist one run applies (`allowed_tools` outside `[sync]`).
pub mod grant;
pub mod harness;
pub mod history;
pub mod history_index;
pub mod hooks;
pub mod http;
pub mod lean;
pub mod mock;
pub mod mode;
// The shared Codex model catalog's pure half; only `io::model_catalog` reads
// it, so it is no surface of this crate.
pub(crate) mod model_catalog;
pub mod normalize;
// What the open-network proxy (`io::proxy`) makes of a request head.
pub(crate) mod proxy;
pub mod recorded;
pub mod render;
pub mod report;
// A sealed turn's harness sandbox settings and its Codex command allowlist.
pub mod sandbox;
pub mod sdk;
pub mod select;
pub mod session;
pub mod shape;
pub mod shim;
pub mod signals;
pub mod skill_invocation;
pub mod structured;
pub mod sync;
pub mod usage;

pub mod billing;
pub mod boundary;
