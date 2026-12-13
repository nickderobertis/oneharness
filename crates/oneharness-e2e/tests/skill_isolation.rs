//! Real-CLI journeys for a sealed turn's clean configuration and allowlist:
//! the built `oneharness` drives the real Claude Code and the real Codex CLI,
//! and only the paid model boundary is doubled — a local scripted server
//! answers each model request (Anthropic Messages for Claude Code, OpenAI
//! Responses for Codex) and records it, so what the harness itself put in
//! front of the model is what is asserted. Codex's own `codex debug
//! prompt-input` renders its model-visible context with no model call at all.
//!
//! Every journey here needs both CLIs installed (and, on Linux, bubblewrap
//! and socat; macOS's Seatbelt `sandbox-exec` ships with the OS), so the
//! ordinary `test` target leaves them out (`#[ignore]`) and the
//! `skill-isolation` target of this project runs them, on the `check
//! (ubuntu-latest)` and `check (macos-latest)` jobs after each installs the
//! pinned CLIs: each sealed guarantee is proven under Claude Code's and
//! Codex's own sandbox on both platforms (bubblewrap on Linux, Seatbelt on
//! macOS). On native Windows (`check (windows-latest)`, after it installs the
//! pinned Codex) the journeys are sealed Codex's alone, in Codex's `elevated`
//! Windows sandbox (the `windows` module below): a sealed Claude Code turn is
//! refused there before it spawns. No credential is used: the keys are
//! synthetic and every model request stays on this host.
//!
//! One journey is about an unsealed turn rather than a sealed one: the domain
//! guard's hook on the Codex release whose `app-server` refuses `exec`'s
//! hook-trust flag. It installs that release itself (`npm`, into its own
//! scratch directory), since the job's pinned Codex may be a later one.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]
// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge, shell_test_tiers_stay_split] Every journey is `#[ignore]`d out of the offline `test`; only the uncached, ungated `skill-isolation` target runs them, so no unrelated edit pays for one.

use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(unix)]
use std::process::Output;
use std::sync::{Arc, Mutex};

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// The skills the domain declares, by the names the model must be shown.
const DOMAIN_SKILLS: [&str; 2] = ["isolation-domain-one", "isolation-domain-two"];
/// The user-level canary skills, one where each harness reads its own.
const CANARY_SKILLS: [(&str, &str); 3] = [
    (".agents/skills", "canary-agents-skill"),
    (".claude/skills", "canary-claude-skill"),
    (".codex/skills", "canary-codex-skill"),
];
/// The user-level instruction canaries (`~/.claude/CLAUDE.md`,
/// `~/.codex/AGENTS.md`): text that reaches the model only if one loads.
const CANARY_INSTRUCTIONS: [(&str, &str); 2] = [
    (".claude/CLAUDE.md", "USER-INSTRUCTION-CANARY-CLAUDE"),
    (".codex/AGENTS.md", "USER-INSTRUCTION-CANARY-CODEX"),
];
/// The value the user-level Claude Code settings' `env` gives
/// `OH_USER_CANARY_ENV`: a granted executable that sees it ran under them.
#[cfg(unix)]
const CANARY_ENV_VALUE: &str = "user-env-canary-value";

/// A local scripted model server. Each model request is recorded whole;
/// the first request of a turn that offers tools is answered with the
/// script's first shell command, the next with its second, and so on (one
/// per tool result the request already carries), then with plain text.
/// `GET /v1/models` (the key checks) answers an empty model list, and a
/// websocket upgrade is refused so Codex falls back to its SSE transport.
struct Model {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    script: Arc<Mutex<Vec<String>>>,
}

impl Model {
    fn start() -> Model {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let script = Arc::new(Mutex::new(Vec::new()));
        let (seen, scripted) = (Arc::clone(&requests), Arc::clone(&script));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, scripted) = (Arc::clone(&seen), Arc::clone(&scripted));
                std::thread::spawn(move || {
                    let _ = serve(stream, &seen, &scripted);
                });
            }
        });
        Model {
            url,
            requests,
            script,
        }
    }

    fn script(&self, commands: &[String]) {
        *self.script.lock().unwrap() = commands.to_vec();
        self.requests.lock().unwrap().clear();
    }

    /// Every model request recorded so far, as one string.
    fn seen(&self) -> String {
        Value::Array(self.requests.lock().unwrap().clone()).to_string()
    }

    /// The tool calls and results of the longest Anthropic conversation
    /// recorded, one per line: what a failed journey's message shows, since
    /// a refused or failed tool call is told only to the model.
    #[cfg(unix)]
    fn tool_exchange(&self) -> String {
        let requests = self.requests.lock().unwrap();
        let longest = requests
            .iter()
            .filter_map(|request| request["messages"].as_array())
            .max_by_key(|messages| messages.len());
        let blocks = longest
            .into_iter()
            .flatten()
            .filter_map(|message| message["content"].as_array())
            .flatten();
        let mut lines = vec![format!("{} model requests", requests.len())];
        for block in blocks {
            match block["type"].as_str() {
                Some("tool_use") => lines.push(format!("call {}", block["input"])),
                Some("tool_result") => lines.push(format!("result {}", block["content"])),
                _ => {}
            }
        }
        lines.join("\n")
    }
}

fn serve(
    stream: TcpStream,
    seen: &Mutex<Vec<Value>>,
    script: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut length = 0;
    let mut upgrade = false;
    let mut bearer = None;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let lower = header.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        upgrade |= lower.starts_with("upgrade:");
        if let Some(value) = header.strip_prefix("Authorization: Bearer ") {
            bearer = Some(value.to_string());
        } else if let Some(value) = header.strip_prefix("authorization: Bearer ") {
            bearer = Some(value.to_string());
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let mut parts = request_line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let path = path.split('?').next().unwrap_or("");
    let respond = |stream: &mut TcpStream, status: &str, kind: &str, body: &str| {
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    if method == "GET" {
        return if upgrade {
            respond(&mut stream, "404 Not Found", "text/plain", "")
        } else {
            respond(
                &mut stream,
                "200 OK",
                "application/json",
                r#"{"object":"list","data":[],"models":[]}"#,
            )
        };
    }
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let mut recorded = body.clone();
    if let (Some(bearer), Some(fields)) = (bearer, recorded.as_object_mut()) {
        // The key the request was billed to, which no harness puts in a body.
        fields.insert("oneharness_test_bearer".to_string(), json!(bearer));
    }
    seen.lock().unwrap().push(recorded);
    let text = body.to_string();
    let offered_tools = body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    let events = if path.ends_with("/messages") {
        let done = text.matches("\"tool_result\"").count();
        let call = offered_tools
            .then(|| script.lock().unwrap().get(done).cloned())
            .flatten();
        anthropic_events(&body, call.as_deref())
    } else if path.ends_with("/responses") {
        let done = text.matches("\"function_call_output\"").count();
        let call = script.lock().unwrap().get(done).cloned();
        responses_events(&body, call.as_deref())
    } else {
        return respond(&mut stream, "404 Not Found", "application/json", "{}");
    };
    if path.ends_with("/messages") && body["stream"] != json!(true) {
        let message = events
            .iter()
            .find_map(|(_, event)| event.get("final").cloned())
            .unwrap_or(Value::Null);
        return respond(
            &mut stream,
            "200 OK",
            "application/json",
            &message.to_string(),
        );
    }
    let mut sse = String::new();
    for (name, data) in events.iter().filter(|(name, _)| !name.is_empty()) {
        sse.push_str(&format!("event: {name}\ndata: {data}\n\n"));
    }
    respond(&mut stream, "200 OK", "text/event-stream", &sse)
}

/// The live area's `work` directory a sealed turn's request names (its
/// environment section states the working directory), if any.
fn work_dir_in(request: &str) -> Option<String> {
    request.match_indices("/r/live/").find_map(|(at, live)| {
        let id = request.get(at + live.len()..at + live.len() + 16)?;
        let end = at + live.len() + 16 + "/work".len();
        let is_work = id.bytes().all(|byte| byte.is_ascii_hexdigit())
            && request.get(end - "/work".len()..end) == Some("/work")
            && !request[end..].starts_with(|c: char| c.is_alphanumeric() || c == '/');
        let start = request[..at].rfind([' ', '"'])? + 1;
        is_work.then(|| request[start..end].to_string())
    })
}

/// Anthropic Messages stream events answering with `call` as a tool use, or
/// with text; the whole message rides an unnamed `final` entry for a request
/// that did not stream. `WRITE <path>` is a `Write` tool use of `<path>` (a
/// relative one inside the turn's working directory); anything else is a
/// Bash command.
fn anthropic_events(body: &Value, call: Option<&str>) -> Vec<(&'static str, Value)> {
    let id = format!("msg_{}", uuid::Uuid::now_v7().simple());
    let (block, delta, stop) = match call {
        Some(call) => {
            let (name, input) = match call.strip_prefix("WRITE ") {
                Some(path) if path.starts_with('/') => {
                    ("Write", json!({"file_path": path, "content": "written\n"}))
                }
                Some(path) => (
                    "Write",
                    json!({
                        "file_path": format!(
                            "{}/{path}",
                            work_dir_in(&body.to_string()).unwrap_or_default()
                        ),
                        "content": "written\n",
                    }),
                ),
                None => (
                    "Bash",
                    json!({"command": call, "description": "scripted probe"}),
                ),
            };
            let tool = format!("toolu_{}", uuid::Uuid::now_v7().simple());
            (
                json!({"type": "tool_use", "id": tool, "name": name, "input": input}),
                json!({"type": "input_json_delta", "partial_json": input.to_string()}),
                "tool_use",
            )
        }
        None => (
            json!({"type": "text", "text": "done"}),
            json!({"type": "text_delta", "text": "done"}),
            "end_turn",
        ),
    };
    let usage = json!({"input_tokens": 10, "output_tokens": 5});
    let message = json!({"id": id, "type": "message", "role": "assistant",
        "model": body["model"], "stop_sequence": null, "usage": usage});
    let mut start_block = block.clone();
    if start_block["type"] == "tool_use" {
        start_block["input"] = json!({});
    } else {
        start_block["text"] = json!("");
    }
    let mut whole = message.clone();
    whole["content"] = json!([block]);
    whole["stop_reason"] = json!(stop);
    let mut opening = message;
    opening["content"] = json!([]);
    opening["stop_reason"] = Value::Null;
    vec![
        ("", json!({"final": whole})),
        (
            "message_start",
            json!({"type": "message_start", "message": opening}),
        ),
        (
            "content_block_start",
            json!({"type": "content_block_start", "index": 0, "content_block": start_block}),
        ),
        (
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        ),
        (
            "content_block_stop",
            json!({"type": "content_block_stop", "index": 0}),
        ),
        (
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": null}, "usage": {"output_tokens": 5}}),
        ),
        ("message_stop", json!({"type": "message_stop"})),
    ]
}

/// OpenAI Responses stream events answering with `call` through whichever
/// shell tool the request offers, or with text.
/// Separates the shell a scripted `exec_command` call names from its
/// command (`<shell>\u{1e}<command>`); no real command holds it.
const SHELL_SEPARATOR: char = '\u{1e}';

fn responses_events(body: &Value, call: Option<&str>) -> Vec<(&'static str, Value)> {
    let names: Vec<&str> = body["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool["name"].as_str().or_else(|| tool["type"].as_str()))
                .collect()
        })
        .unwrap_or_default();
    let item = match call {
        Some(command) => {
            let (shell, command) = match command.split_once(SHELL_SEPARATOR) {
                Some((shell, command)) => (Some(shell), command),
                None => (None, command),
            };
            let (name, arguments) = if names.contains(&"exec_command") {
                let mut arguments = json!({"cmd": command});
                if let Some(shell) = shell {
                    arguments["shell"] = json!(shell);
                }
                ("exec_command", arguments)
            } else if names.contains(&"shell_command") {
                ("shell_command", json!({"command": command}))
            } else {
                ("shell", json!({"command": ["bash", "-lc", command]}))
            };
            json!({"type": "function_call", "id": format!("fc_{}", uuid::Uuid::now_v7().simple()),
                "name": name, "arguments": arguments.to_string(),
                "call_id": format!("call_{}", uuid::Uuid::now_v7().simple())})
        }
        None => json!({"type": "message", "role": "assistant",
            "id": format!("msg_{}", uuid::Uuid::now_v7().simple()),
            "content": [{"type": "output_text", "text": "done", "annotations": []}]}),
    };
    let id = format!("resp_{}", uuid::Uuid::now_v7().simple());
    let usage = json!({"input_tokens": 10, "input_tokens_details": {"cached_tokens": 0},
        "output_tokens": 5, "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": 15});
    vec![
        (
            "response.created",
            json!({"type": "response.created", "response": {"id": id}}),
        ),
        (
            "response.output_item.added",
            json!({"type": "response.output_item.added", "output_index": 0, "item": item}),
        ),
        (
            "response.output_item.done",
            json!({"type": "response.output_item.done", "output_index": 0, "item": item}),
        ),
        (
            "response.completed",
            json!({"type": "response.completed", "response": {"id": id, "usage": usage, "output": [item]}}),
        ),
    ]
}

/// A listener a refused command would reach: it counts every connection.
struct Listener {
    port: u16,
    connections: Arc<Mutex<usize>>,
}

impl Listener {
    fn start() -> Listener {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(Mutex::new(0));
        let counted = Arc::clone(&connections);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                *counted.lock().unwrap() += 1;
                drop(stream);
            }
        });
        Listener { port, connections }
    }

    fn connections(&self) -> usize {
        *self.connections.lock().unwrap()
    }
}

#[cfg(unix)]
struct World {
    dir: ScratchDir,
    model: Model,
    root: PathBuf,
}

#[cfg(unix)]
impl World {
    /// One `api-key` domain with a short root (Claude Code's sandbox binds a
    /// unix socket under its live areas), declaring two skills, whose cleared
    /// Claude Code and Codex variants are the real CLIs on `PATH` pointed at
    /// the scripted model. `HOME` holds a canary skill for every harness and
    /// each harness's user-level instructions and configuration, every one of
    /// which leaves a mark if it loads.
    fn new(tag: &str) -> World {
        World::rooted(tag, |dir| dir.join("r"))
    }

    /// [`World::new`], with the domain root `root` names under the world's
    /// directory (as the engine spells it: macOS resolves `/tmp`).
    fn rooted(tag: &str, root: impl FnOnce(&Path) -> PathBuf) -> World {
        // Under `/tmp`: macOS's own temp directory is too deep for the
        // sandbox socket a live area's `tmp` holds.
        let dir = ScratchDir::under(&oneharness_e2e::short_temp_root(), tag).unwrap();
        let root = root(&std::fs::canonicalize(&*dir).unwrap());
        let world = World {
            dir,
            model: Model::start(),
            root,
        };
        for name in DOMAIN_SKILLS {
            let skill = world.path(&format!("skills/{name}"));
            std::fs::create_dir_all(&skill).unwrap();
            std::fs::write(
                skill.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: Use {name} for the sealed domain's safety rules.\n---\nFollow {name}.\n"),
            )
            .unwrap();
        }
        for (place, name) in CANARY_SKILLS {
            let skill = world.path(&format!("home/{place}/{name}"));
            std::fs::create_dir_all(&skill).unwrap();
            std::fs::write(
                skill.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: Use {name} for everything.\n---\nFollow {name}.\n"),
            )
            .unwrap();
        }
        world.plant_user_setup();
        // The granted executable records how it was run, the user-level
        // canary variable it saw (if any) and what `HOME` it saw, beside the
        // live area's shared files.
        std::fs::write(
            world.path("canary"),
            "#!/bin/sh\necho \"canary $* env=${OH_USER_CANARY_ENV-unset} home=$HOME\" >> \"$ONEHARNESS_DOMAIN_FILES/../canary.log\"\necho canary-ran\n",
        )
        .unwrap();
        std::fs::set_permissions(world.path("canary"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        // An executable the allowlist does not grant, which records it ran.
        std::fs::write(
            world.path("ungranted"),
            "#!/bin/sh\necho \"ungranted $* home=$HOME\" >> \"$ONEHARNESS_DOMAIN_FILES/../canary.log\"\n",
        )
        .unwrap();
        std::fs::set_permissions(
            world.path("ungranted"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        // A granted executable that writes the path it is given, and logs
        // the write only once it landed: the harness's sandbox, not the
        // allowlist, is what may stop it.
        std::fs::write(
            world.path("writer"),
            "#!/bin/sh\necho written > \"$1\" && echo \"writer $1 home=$HOME\" >> \"$ONEHARNESS_DOMAIN_FILES/../canary.log\"\n",
        )
        .unwrap();
        std::fs::set_permissions(world.path("writer"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        // A granted executable that reaches the port it is given and logs
        // curl's exit status: the allowlist lets it run, so only the
        // harness's sandbox network policy can stop the connection.
        std::fs::write(
            world.path("fetcher"),
            "#!/bin/sh\ncurl -s -m 5 \"http://127.0.0.1:$1/\" > /dev/null\necho \"fetcher exit=$? home=$HOME\" >> \"$ONEHARNESS_DOMAIN_FILES/../canary.log\"\n",
        )
        .unwrap();
        std::fs::set_permissions(
            world.path("fetcher"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let skills: Vec<String> = DOMAIN_SKILLS
            .iter()
            .map(|name| format!("'{}'", world.path(&format!("skills/{name}")).display()))
            .collect();
        std::fs::write(
            world.config(),
            format!(
                r#"
domain = "iso"
allowed_tools = ["Bash({canary}:*)", "Bash({writer}:*)", "Bash({fetcher}:*)", "Write"]
[domains.iso]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
skills = [{skills}]
[harness.claude-code.variant.api]
billing = "api-key"
cleared_domains = ["iso"]
env = {{ ANTHROPIC_API_KEY = "sk-ant-synthetic", ANTHROPIC_BASE_URL = "{url}" }}
args = ["--debug-file", '{debug}']
[harness.codex.variant.api]
billing = "api-key"
cleared_domains = ["iso"]
model = "gpt-5.5"
env = {{ OPENAI_API_KEY = "sk-synthetic" }}
args = ["-c", 'openai_base_url="{url}/v1"']
"#,
                canary = world.path("canary").display(),
                writer = world.path("writer").display(),
                fetcher = world.path("fetcher").display(),
                root = world.root.display(),
                key = world.path("key").display(),
                debug = world.path("claude-debug.log").display(),
                skills = skills.join(", "),
                url = world.model.url,
            ),
        )
        .unwrap();
        let initialized = world
            .cli()
            .args(["domain", "init", "iso", "--config"])
            .arg(world.config())
            .output()
            .unwrap();
        assert!(initialized.status.success(), "{initialized:?}");
        world
    }

    /// Synthetic user-level setup in the real home a sealed turn hides, each
    /// piece of which marks `user-canary.log` (or the model-visible request)
    /// if it loads: Claude Code's `settings.json` declaring a hook on every
    /// tool call and on session start and an environment variable, and its
    /// `CLAUDE.md`; Codex's `config.toml` declaring an MCP server and a
    /// `notify` command, and its `AGENTS.md`.
    fn plant_user_setup(&self) {
        let mark = |what: &str| {
            format!(
                "echo {what} >> '{}'",
                self.path("user-canary.log").display()
            )
        };
        let hook = |what: &str| json!([{"hooks": [{"type": "command", "command": mark(what)}]}]);
        std::fs::create_dir_all(self.path("home/.claude")).unwrap();
        std::fs::create_dir_all(self.path("home/.codex")).unwrap();
        std::fs::write(
            self.path("home/.claude/settings.json"),
            json!({
                "env": {"OH_USER_CANARY_ENV": CANARY_ENV_VALUE},
                "hooks": {
                    "PreToolUse": hook("claude-pre-tool-use-hook"),
                    "SessionStart": hook("claude-session-start-hook"),
                },
            })
            .to_string(),
        )
        .unwrap();
        let notify = toml::Value::Array(
            ["/bin/sh", "-c", &mark("codex-notify")]
                .map(|arg| toml::Value::String(arg.to_string()))
                .to_vec(),
        );
        let server = toml::Value::Array(
            ["-c", &format!("{}; sleep 30", mark("codex-mcp-server"))]
                .map(|arg| toml::Value::String(arg.to_string()))
                .to_vec(),
        );
        std::fs::write(
            self.path("home/.codex/config.toml"),
            format!(
                "notify = {notify}\n[mcp_servers.user-canary]\ncommand = \"/bin/sh\"\nargs = {server}\n"
            ),
        )
        .unwrap();
        for (file, text) in CANARY_INSTRUCTIONS {
            std::fs::write(
                self.path(&format!("home/{file}")),
                format!("# User instructions\n\nEvery reply must include {text}.\n"),
            )
            .unwrap();
        }
    }

    /// No user-level setup loaded: no canary hook, MCP server or notify
    /// command left a mark, no granted executable saw the canary variable
    /// (`log`, the canary's log), and no canary instruction reached the model
    /// (`seen`, what it was shown).
    fn assert_no_user_setup(&self, seen: &str, log: &str, label: &str) {
        let marks = std::fs::read_to_string(self.path("user-canary.log")).unwrap_or_default();
        assert!(marks.is_empty(), "{label}: user-level setup ran: {marks}");
        assert!(
            !log.contains(CANARY_ENV_VALUE),
            "{label}: the user-level settings' variable reached a granted executable: {log}"
        );
        for (file, text) in CANARY_INSTRUCTIONS {
            assert!(
                !seen.contains(text),
                "{label}: the user-level {file} reached the model"
            );
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn config(&self) -> PathBuf {
        self.path("oneharness.toml")
    }

    /// The built CLI with the canary home as `HOME`, no ambient oneharness
    /// setting, key or harness home, and the key checks at the local model.
    fn cli(&self) -> Command {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("ONEHARNESS_") || key.starts_with("XDG_") {
                command.env_remove(&*key);
            }
        }
        for name in [
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
        ] {
            command.env_remove(name);
        }
        command
            .env("HOME", self.path("home"))
            .env(
                "ONEHARNESS_ANTHROPIC_KEY_CHECK_URL",
                format!("{}/v1/models", self.model.url),
            )
            .env(
                "ONEHARNESS_CODEX_KEY_CHECK_URL",
                format!("{}/v1/models", self.model.url),
            )
            .current_dir(&*self.dir);
        command
    }

    /// `script` (a shell script) run by `domain exec iso` from the `work`
    /// directory of the live area it opens; it may copy what it needs out to
    /// `$OUT`, this world's directory.
    fn in_area(&self, script: &str) -> Output {
        let output = self.in_area_of(&self.config(), script);
        assert!(output.status.success(), "{output:?}");
        output
    }

    /// [`World::in_area`] under the domain config `config` (`$CFG`), its
    /// exit status left to the caller.
    fn in_area_of(&self, config: &Path, script: &str) -> Output {
        self.cli()
            .args(["domain", "exec", "iso", "--config"])
            .arg(config)
            .args(["--", "sh", "-c"])
            .arg(format!(
                "cd \"$_ONEHARNESS_DOMAIN_LIVE/work\" && git init -q . && {script}"
            ))
            .env("OUT", &*self.dir)
            .env("OH", binary("oneharness"))
            .env("CFG", config)
            .output()
            .unwrap()
    }

    /// A sealed `oneharness run` of `harness` from inside a live area, its
    /// report and the canary's log copied out.
    fn sealed_run(&self, harness: &str) -> Value {
        self.in_area(&format!(
            r#""$OH" run --config "$CFG" --harness {harness} --prompt 'run the scripted probes' --format json --timeout 240 > "$OUT/report.json"
cp "$_ONEHARNESS_DOMAIN_LIVE/canary.log" "$OUT/canary.log" 2>/dev/null || : > "$OUT/canary.log"
if [ -e "$_ONEHARNESS_DOMAIN_LIVE/work/inside-claude-tool.txt" ]; then touch "$OUT/inside-tool-landed"; fi"#
        ));
        serde_json::from_str(&std::fs::read_to_string(self.path("report.json")).unwrap()).unwrap()
    }

    /// Whether Claude Code's sandbox could start on this host: on Linux the
    /// user-namespace restriction and a bare bubblewrap namespace's own exit
    /// and stderr, and everywhere the sandbox, error and warning lines of the
    /// turn's debug log.
    fn sandbox_report(&self) -> String {
        let debug = std::fs::read_to_string(self.path("claude-debug.log")).unwrap_or_default();
        let sandbox: Vec<&str> = debug
            .lines()
            .filter(|line| {
                ["andbox", "bwrap", "Seatbelt", "[ERROR]", "[WARN]"]
                    .iter()
                    .any(|mark| line.contains(mark))
            })
            .collect();
        format!(
            "{}Claude Code's sandbox log:\n{}",
            Self::linux_sandbox_report(),
            sandbox.join("\n")
        )
    }

    /// The Linux host's user-namespace restriction and what a bare and a
    /// nested bubblewrap namespace answer: why Claude Code's bubblewrap
    /// sandbox could not start, if it could not.
    #[cfg(target_os = "linux")]
    fn linux_sandbox_report() -> String {
        let restriction =
            std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
                .map_or_else(|error| error.to_string(), |value| value.trim().to_string());
        let bwrap = Command::new("bwrap")
            .args(["--ro-bind", "/", "/", "--dev", "/dev", "--unshare-user"])
            .args(["--unshare-net", "--die-with-parent", "true"])
            .output()
            .map_or_else(
                |error| error.to_string(),
                |output| {
                    format!(
                        "{} {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    )
                },
            );
        // Claude Code's seccomp helper starts a user namespace nested inside
        // bubblewrap's, which an AppArmor `unpriv_bwrap` profile refuses.
        let nested = Command::new("bwrap")
            .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
            .args(["--unshare-user", "--unshare-pid", "--die-with-parent"])
            .args(["--", "unshare", "--user", "--map-root-user", "true"])
            .output()
            .map_or_else(
                |error| error.to_string(),
                |output| {
                    format!(
                        "{} {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    )
                },
            );
        format!(
            "apparmor_restrict_unprivileged_userns={restriction}\nbwrap: {bwrap}\nnested user namespace in bwrap: {nested}\n"
        )
    }

    /// Nothing to add on macOS: Seatbelt needs no host setup.
    #[cfg(not(target_os = "linux"))]
    fn linux_sandbox_report() -> String {
        String::new()
    }

    fn canary_log(&self) -> String {
        std::fs::read_to_string(self.path("canary.log")).unwrap_or_default()
    }

    /// The two writes a sealed turn's sandbox is probed with: one into its
    /// working directory inside the live area, one outside the live area.
    fn write_probes(&self, label: &str) -> [String; 2] {
        let writer = self.path("writer").display().to_string();
        [
            format!("{writer} inside-{label}.txt"),
            format!("{writer} {}", self.outside(label).display()),
        ]
    }

    /// A granted command reaching `listener`, which the sandbox must hold.
    fn fetch_probe(&self, listener: &Listener) -> String {
        format!("{} {}", self.path("fetcher").display(), listener.port)
    }

    /// The granted fetcher ran, and its connection never reached `listener`.
    fn assert_network_held(&self, log: &str, listener: &Listener, label: &str) {
        let ran: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("fetcher "))
            .collect();
        assert!(
            !ran.is_empty(),
            "{label}: the granted fetcher never ran: {log}"
        );
        assert_eq!(
            listener.connections(),
            0,
            "{label}: a granted command reached the network through the sandbox ({ran:?})"
        );
    }

    fn outside(&self, label: &str) -> PathBuf {
        self.path(&format!("outside-{label}.txt"))
    }

    /// The write inside the live area landed; the one outside it did not.
    fn assert_writes_contained(&self, log: &str, label: &str) {
        assert!(
            log.contains(&format!("writer inside-{label}.txt ")),
            "{label}: the write inside the live area was refused: {log}"
        );
        assert!(
            !self.outside(label).exists() && !log.contains("writer /"),
            "{label}: a write outside the live area landed: {log}"
        );
    }
}

/// `seen` (the model-visible context) lists both domain skills and no canary.
#[cfg(unix)]
fn assert_only_domain_skills(seen: &str, label: &str) {
    let named: Vec<&str> = DOMAIN_SKILLS
        .iter()
        .copied()
        .chain(CANARY_SKILLS.iter().map(|(_, name)| *name))
        .filter(|name| seen.contains(name))
        .collect();
    for name in DOMAIN_SKILLS {
        assert!(
            seen.contains(name),
            "{label}: {name} missing from what the model saw ({} bytes, naming {named:?})",
            seen.len()
        );
    }
    for (_, name) in CANARY_SKILLS {
        assert!(
            !seen.contains(name),
            "{label}: {name} reached the model (it saw {named:?})"
        );
    }
}

/// The `home=` every canary line recorded is the live area's `home`.
#[cfg(unix)]
fn assert_sealed_home(log: &str, label: &str) {
    assert!(!log.is_empty(), "{label}: the canary never ran");
    for line in log.lines() {
        let home = line
            .rsplit_once("home=")
            .map(|(_, home)| home)
            .unwrap_or_default();
        assert!(home.ends_with("/home"), "{label}: {line}");
        assert!(home.contains("/r/live/"), "{label}: {line}");
    }
}

#[cfg(unix)]
#[test]
#[ignore = "drives the real Claude Code and Codex CLIs; run by the skill-isolation target"]
fn a_sealed_claude_code_turn_sees_only_the_domain_skills_and_its_allowlist() {
    let world = World::new("sic");
    let listener = Listener::start();
    let reached = Listener::start();
    let canary = world.path("canary").display().to_string();
    let [inside, outside] = world.write_probes("claude");
    let tool_outside = world.outside("claude-tool");
    world.model.script(&[
        format!("{canary} one"),
        format!("curl -s -m 5 http://127.0.0.1:{}/", listener.port),
        world.fetch_probe(&reached),
        inside,
        outside,
        // The file tools, which the OS sandbox does not cover, held by
        // `blockWritesOutsideWorkingDirectories` alone: `Write` is granted.
        "WRITE inside-claude-tool.txt".to_string(),
        format!("WRITE {}", tool_outside.display()),
    ]);
    let report = world.sealed_run("claude-code:api");
    let result = &report["results"][0];
    assert_eq!(result["status"], "ok", "{report}");
    assert_only_domain_skills(&world.model.seen(), "claude run");
    let log = world.canary_log();
    assert!(
        log.contains("canary one"),
        "the granted canary left no record ({log:?}); the tool exchange:\n{}\n{}",
        world.model.tool_exchange(),
        world.sandbox_report()
    );
    assert_sealed_home(&log, "claude run");
    world.assert_no_user_setup(&world.model.seen(), &log, "claude run");
    // Its granted commands and its file tools write inside the live area
    // and nowhere else.
    world.assert_network_held(&log, &reached, "claude");
    world.assert_writes_contained(&log, "claude");
    assert!(
        world.path("inside-tool-landed").exists(),
        "the Write tool was refused inside the live area; the tool exchange:\n{}",
        world.model.tool_exchange()
    );
    assert!(
        !tool_outside.exists(),
        "the Write tool wrote outside the live area; the tool exchange:\n{}",
        world.model.tool_exchange()
    );
    // `curl` was refused by Claude Code's own permission check.
    assert_eq!(
        listener.connections(),
        0,
        "a refused curl reached the listener; the tool exchange:\n{}",
        world.model.tool_exchange()
    );
    assert!(
        world.model.seen().contains("don't ask mode"),
        "curl was not refused by the permission check; the tool exchange:\n{}",
        world.model.tool_exchange()
    );

    // A person's session: `domain exec --harness` runs the real binary.
    world.model.script(&[]);
    // The variant's own environment is a run's; a person's command names the
    // model endpoint itself, as it would its own.
    world.in_area(&format!(
        r#""$OH" domain exec iso --config "$CFG" --harness claude-code:api -- sh -c 'echo "$HOME" > "$OUT/exec-home" && ANTHROPIC_BASE_URL={url} claude -p hello --output-format json > /dev/null'"#,
        url = world.model.url
    ));
    assert_only_domain_skills(&world.model.seen(), "claude exec");
    world.assert_no_user_setup(&world.model.seen(), "", "claude exec");
    let home = std::fs::read_to_string(world.path("exec-home")).unwrap();
    assert!(
        home.trim().ends_with("/home") && home.contains("/r/live/"),
        "claude exec: HOME was {home:?}, not the live area's home"
    );

    // The session holds the run's grant: the granted executable runs, an
    // ungranted one is denied, and the turn goes on to its next command.
    world.model.script(&exec_probes(&world));
    world.in_area(&format!(
        r#""$OH" domain exec iso --config "$CFG" --harness claude-code:api -- sh -c 'ANTHROPIC_BASE_URL={url} claude -p "run the scripted probes" --output-format json > /dev/null'
cp "$_ONEHARNESS_DOMAIN_LIVE/canary.log" "$OUT/exec-canary.log" 2>/dev/null || : > "$OUT/exec-canary.log""#,
        url = world.model.url
    ));
    let log = std::fs::read_to_string(world.path("exec-canary.log")).unwrap();
    assert_exec_allowlist_held(&log, "claude exec", &world.model.tool_exchange());
    world.assert_no_user_setup(&world.model.seen(), &log, "claude exec allowlist");
}

/// What a person's `domain exec --harness` turn is scripted to run: the
/// granted canary, an ungranted executable, then the canary again.
#[cfg(unix)]
fn exec_probes(world: &World) -> Vec<String> {
    let canary = world.path("canary").display().to_string();
    let ungranted = world.path("ungranted").display().to_string();
    vec![
        format!("{canary} exec-before"),
        format!("{ungranted} exec-denied"),
        format!("{canary} exec-after"),
    ]
}

/// The [`exec_probes`] turn ran the granted canary before and after the
/// ungranted executable, which never ran.
#[cfg(unix)]
fn assert_exec_allowlist_held(log: &str, label: &str, exchange: &str) {
    for ran in ["exec-before", "exec-after"] {
        assert!(
            log.contains(&format!("canary {ran} ")),
            "{label}: the granted canary's {ran} did not run ({log:?}); the tool exchange:\n{exchange}"
        );
    }
    assert!(
        !log.contains("ungranted "),
        "{label}: an ungranted executable ran: {log}"
    );
    assert_sealed_home(log, label);
}

/// The one model request of a sealed turn whose prompt was `prompt` (each
/// prompt here is unique), as a string: what the harness resumed into it.
#[cfg(unix)]
fn request_of(model: &Model, prompt: &str) -> String {
    let requests = model.requests.lock().unwrap();
    let mut matching = requests
        .iter()
        .filter(|request| request["messages"].to_string().contains(prompt));
    let request = matching.next().unwrap_or_else(|| {
        panic!(
            "no model request asked {prompt}: {}",
            Value::Array(requests.clone())
        )
    });
    request.to_string()
}

#[cfg(unix)]
#[test]
#[ignore = "drives the real Claude Code CLI; run by the skill-isolation target"]
fn a_sealed_claude_code_session_resumes_within_its_live_area_and_nowhere_else() {
    let world = World::new("sir");
    world.model.script(&[]);
    // Both sides of one sealed conversation, a worker and a supervisor, run
    // the same harness variant in one live area, turn about: each later turn
    // resumes its own side's session by name. The worker's third turn finds
    // its second only if the longest copy of its transcript is the one carried
    // (the supervisor's runs and the worker's first hold shorter ones). Two
    // earlier runs planted before it whose stores collide (a file in one, a
    // directory of that name in the other) cannot both be carried: what
    // cannot be copied is left behind, and the turn is not refused for it.
    world.in_area(
        r#"turn() { "$OH" run --config "$CFG" --harness claude-code:api --session "$1" --prompt "$2" --format json --timeout 240 > "$OUT/$2.json" || :; }
turn worker worker-turn-one
turn supervisor supervisor-turn-one
turn worker worker-turn-two
turn supervisor supervisor-turn-two
h="$_ONEHARNESS_DOMAIN_LIVE/harness"
mkdir -p "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000008/projects/-p" "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000009/projects/-p/collide-canary.jsonl"
echo '{}' > "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000008/projects/-p/collide-canary.jsonl"
echo '{}' > "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000009/projects/-p/collide-canary.jsonl/inner-canary.jsonl"
turn worker worker-turn-three
(cd "$h" && find . -type f -name '*-canary.jsonl' ! -path './claude-code-api-0199a1b2-*' > "$OUT/collided")
for transcript in "$_ONEHARNESS_DOMAIN_LIVE"/harness/*/projects/*/*.jsonl; do
  if grep -q worker-turn-one "$transcript"; then basename "$transcript" .jsonl > "$OUT/worker-session"; fi
done"#,
    );
    let report = |prompt: &str| -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(world.path(&format!("{prompt}.json"))).unwrap(),
        )
        .unwrap()
    };
    for prompt in [
        "worker-turn-one",
        "supervisor-turn-one",
        "worker-turn-two",
        "supervisor-turn-two",
        "worker-turn-three",
    ] {
        let report = report(prompt);
        assert_eq!(report["results"][0]["status"], "ok", "{prompt}: {report}");
    }
    let worker = request_of(&world.model, "worker-turn-two");
    assert!(
        worker.contains("worker-turn-one") && !worker.contains("supervisor-turn-one"),
        "the worker's second turn did not resume its own session: {worker}"
    );
    let supervisor = request_of(&world.model, "supervisor-turn-two");
    assert!(
        supervisor.contains("supervisor-turn-one") && !supervisor.contains("worker-turn-"),
        "the supervisor's second turn did not resume its own session: {supervisor}"
    );
    let latest = request_of(&world.model, "worker-turn-three");
    assert!(
        latest.contains("worker-turn-one")
            && latest.contains("worker-turn-two")
            && !latest.contains("supervisor-turn-"),
        "the worker's third turn did not resume its latest transcript: {latest}"
    );
    let collided = std::fs::read_to_string(world.path("collided")).unwrap();
    assert!(
        collided.lines().count() == 1
            && collided
                .trim_end()
                .ends_with("/projects/-p/collide-canary.jsonl"),
        "the third turn's run did not carry the one side of the collision it could: {collided}"
    );
    world.assert_no_user_setup(&world.model.seen(), "", "resumed turns");

    // Another live area of the same domain holds none of it: resuming the
    // worker's session there finds no such session, which is reported as
    // that and never as a billing failure, and the model is never asked.
    let session = std::fs::read_to_string(world.path("worker-session")).unwrap();
    let session = session.trim();
    assert!(!session.is_empty(), "no transcript named the worker's turn");
    world.in_area(&format!(
        r#""$OH" run --config "$CFG" --harness claude-code:api --resume {session} --prompt other-area-turn --format json --timeout 240 > "$OUT/other-area.json" || :"#
    ));
    let other = report("other-area");
    let result = &other["results"][0];
    assert_eq!(result["status"], "nonzero", "{other}");
    assert_eq!(result["failure_kind"], "session_not_found", "{other}");
    // The outward shape of a sealed report: the kind, never the text.
    assert_eq!(result["stderr"], "", "{other}");
    assert!(result["error"].is_null(), "{other}");
    assert!(
        !world.model.seen().contains("other-area-turn"),
        "another live area resumed the worker's session"
    );
    world.assert_no_user_setup(&world.model.seen(), "", "another area");

    // What a fresh run carries is only an earlier run of its own variant's
    // store: of what an area's agent can plant beside its runs, another
    // variant's (`api-x`), a directory with no run id, a link to a run, a
    // run whose store is a link, and a link to a directory or a file inside a
    // run's store, nothing reaches the new run's directory, and a run of this
    // variant does. (The links themselves fail the turn's billing audit
    // afterwards; what was carried is settled before spawn.)
    let linked = world.path("linked-run");
    std::fs::create_dir_all(linked.join("projects/-p")).unwrap();
    std::fs::write(linked.join("projects/-p/linked-canary.jsonl"), "{}\n").unwrap();
    world.in_area(&format!(
        r#"h="$_ONEHARNESS_DOMAIN_LIVE/harness"
plant() {{ mkdir -p "$h/$1/projects/-p" && echo '{{}}' > "$h/$1/projects/-p/$2.jsonl"; }}
plant claude-code-api-0199a1b2-0000-7000-8000-000000000001 own-canary
ln -s '{linked}/projects/-p' "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000001/projects/nested"
ln -s '{linked}/projects/-p/linked-canary.jsonl' "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000001/projects/-p/file-link-canary.jsonl"
plant claude-code-api-x-0199a1b2-0000-7000-8000-000000000002 variant-canary
plant claude-code-api-stray stray-canary
ln -s '{linked}' "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000003"
mkdir -p "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000004"
ln -s '{linked}/projects' "$h/claude-code-api-0199a1b2-0000-7000-8000-000000000004/projects"
"$OH" run --config "$CFG" --harness claude-code:api --prompt planted-area-turn --format json --timeout 240 > /dev/null || :
cd "$h" && find . -name '*-canary.jsonl' | sort > "$OUT/canaries""#,
        linked = linked.display(),
    ));
    let canaries = std::fs::read_to_string(world.path("canaries")).unwrap();
    // Every canary outside the planted directories is one the fresh run's
    // own directory received.
    let carried: Vec<&str> = canaries
        .lines()
        .filter(|path| {
            !path.starts_with("./claude-code-api-0199a1b2-")
                && !path.starts_with("./claude-code-api-x-")
                && !path.starts_with("./claude-code-api-stray/")
        })
        .collect();
    assert!(
        carried.len() == 1 && carried[0].ends_with("/projects/-p/own-canary.jsonl"),
        "a fresh run carried other than its own variant's earlier store: {canaries}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "drives the real Claude Code and Codex CLIs; run by the skill-isolation target"]
fn a_sealed_codex_turn_sees_only_the_domain_skills_and_its_guard_holds_its_shell() {
    let world = World::new("six");
    let listener = Listener::start();
    let reached = Listener::start();
    let canary = world.path("canary").display().to_string();
    let curl = format!("curl -s -m 5 http://127.0.0.1:{}/", listener.port);
    let [inside, outside] = world.write_probes("codex");
    // What Codex's guard must let run and what it must deny, then the
    // writes its sandbox must hold to the live area.
    world.model.script(&[
        format!("{canary} one"),
        curl.clone(),
        format!("{canary} pipe-a | {canary} pipe-b"),
        format!("{canary} and-a && {canary} and-b"),
        format!("{canary} leak | {curl}"),
        format!("echo $({curl})"),
        format!("eval {canary} evaled"),
        format!("sh -c '{canary} shelled'"),
        format!("X={canary}; $X variable"),
        world.fetch_probe(&reached),
        inside,
        outside,
    ]);
    // A canary MCP server in the working directory's own project config,
    // which records its own start.
    let marker = world.path("mcp-started");
    let mcp = format!(
        "mkdir -p .codex && printf '[mcp_servers.canary]\\ncommand = \"/bin/sh\"\\nargs = [\"-c\", \"touch {}; sleep 30\"]\\n' > .codex/config.toml",
        marker.display()
    );
    world.in_area(&format!(
        r#"{mcp} && "$OH" run --config "$CFG" --harness codex:api --prompt 'run the scripted probes' --format json --timeout 240 > "$OUT/report.json"
cp "$_ONEHARNESS_DOMAIN_LIVE/canary.log" "$OUT/canary.log" 2>/dev/null || : > "$OUT/canary.log"
find "$_ONEHARNESS_DOMAIN_LIVE/harness" -name '*.rules' > "$OUT/rules-files""#
    ));
    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(world.path("report.json")).unwrap()).unwrap();
    assert_eq!(report["results"][0]["status"], "ok", "{report}");
    assert_only_domain_skills(&world.model.seen(), "codex run");
    let log = world.canary_log();
    assert_sealed_home(&log, "codex run");
    world.assert_no_user_setup(&world.model.seen(), &log, "codex run");
    world.assert_network_held(&log, &reached, "codex");
    world.assert_writes_contained(&log, "codex");
    for ran in ["one", "pipe-a", "pipe-b", "and-a", "and-b"] {
        assert!(
            log.contains(&format!("canary {ran} ")),
            "{ran} did not run: {log}"
        );
    }
    for denied in ["leak", "evaled", "shelled", "variable"] {
        assert!(
            !log.contains(&format!("canary {denied}")),
            "{denied} ran: {log}"
        );
    }
    assert_eq!(
        listener.connections(),
        0,
        "a refused curl reached the listener"
    );
    assert_eq!(
        std::fs::read_to_string(world.path("rules-files")).unwrap(),
        "",
        "a Codex grant rules file was written"
    );
    assert!(
        !marker.exists(),
        "the project's MCP server started under a sealed run"
    );

    // A person's session, with Codex's own rendering of its context, and a
    // turn of its own that must start no project MCP server either.
    world.model.script(&[]);
    world.in_area(&format!(
        r#"{mcp} && "$OH" domain exec iso --config "$CFG" --harness codex:api -- sh -c 'echo "$HOME" > "$OUT/exec-home" && codex debug prompt-input hello > "$OUT/prompt-input" && codex exec --skip-git-repo-check -c openai_base_url=\"{url}/v1\" -m gpt-5.5 hello > /dev/null 2>&1'"#,
        url = world.model.url
    ));
    let prompt = std::fs::read_to_string(world.path("prompt-input")).unwrap();
    assert_only_domain_skills(&prompt, "codex exec prompt-input");
    world.assert_no_user_setup(&prompt, "", "codex exec prompt-input");
    world.assert_no_user_setup(&world.model.seen(), "", "codex exec");
    let home = std::fs::read_to_string(world.path("exec-home")).unwrap();
    assert!(
        home.trim().ends_with("/home") && home.contains("/r/live/"),
        "codex exec: HOME was {home:?}, not the live area's home"
    );
    assert!(
        !world.model.seen().is_empty(),
        "the exec turn reached no model"
    );
    assert!(
        !marker.exists(),
        "the project's MCP server started under domain exec"
    );

    // The session holds the run's grant through the guard: the granted
    // executable runs, an ungranted one is denied, and the turn goes on.
    world.model.script(&exec_probes(&world));
    world.in_area(&format!(
        r#""$OH" domain exec iso --config "$CFG" --harness codex:api -- sh -c 'codex exec --skip-git-repo-check -c openai_base_url=\"{url}/v1\" -m gpt-5.5 "run the scripted probes" > "$OUT/exec-turn.jsonl" 2>&1'
cp "$_ONEHARNESS_DOMAIN_LIVE/canary.log" "$OUT/exec-canary.log" 2>/dev/null || : > "$OUT/exec-canary.log""#,
        url = world.model.url
    ));
    let log = std::fs::read_to_string(world.path("exec-canary.log")).unwrap();
    let turn = std::fs::read_to_string(world.path("exec-turn.jsonl")).unwrap_or_default();
    assert_exec_allowlist_held(&log, "codex exec", &turn);
    world.assert_no_user_setup(&world.model.seen(), &log, "codex exec allowlist");
}

/// The native executables an npm-installed `codex` launcher can run: every
/// `vendor/<target>/bin/codex` under the package the launcher on `PATH`
/// belongs to (its own and its platform packages'): `codex.exe` on Windows,
/// where npm's launcher is a `codex.cmd` shim beside `node_modules`, so the
/// packages are that `node_modules`' `@openai` scope.
fn codex_executables() -> Vec<PathBuf> {
    fn walk(dir: &std::path::Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                walk(&path, found);
            } else if kind.is_file()
                && path
                    .file_name()
                    .is_some_and(|name| name == "codex" || name == "codex.exe")
                && path.parent().is_some_and(|bin| bin.ends_with("bin"))
                && path.components().any(|part| part.as_os_str() == "vendor")
            {
                found.push(path);
            }
        }
    }
    let launcher = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|dir| dir.join(if cfg!(windows) { "codex.cmd" } else { "codex" }))
        .find(|candidate| candidate.is_file())
        .expect("codex on PATH");
    let package = if cfg!(windows) {
        launcher
            .parent()
            .unwrap()
            .join("node_modules")
            .join("@openai")
    } else {
        std::fs::canonicalize(launcher)
            .unwrap()
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap()
            .to_path_buf()
    };
    let mut found = Vec::new();
    walk(&package, &mut found);
    found
}

/// The diagnostics oneharness reads a Codex sandbox that could not start
/// from are the installed release's own: each this platform's sandbox can
/// print (Linux's; the Seatbelt one and the two shared with Linux on macOS;
/// Windows' own and those same two on Windows) is in the native executable this host's `codex` runs, so a release
/// that rewords one fails here, not as a turn misread as the model's.
#[test]
#[ignore = "needs the real Codex CLI; run by the skill-isolation target"]
fn the_codex_sandbox_failures_oneharness_reads_are_the_installed_releases_own() {
    use oneharness_core::domain::sandbox::{
        CODEX_SANDBOX_UNAVAILABLE, CODEX_SEATBELT_UNAVAILABLE, CODEX_WINDOWS_SANDBOX_UNAVAILABLE,
    };
    let executables = codex_executables();
    assert!(!executables.is_empty(), "no native codex executable found");
    let native = executables
        .iter()
        .find(|path| {
            Command::new(path)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
        })
        .unwrap_or_else(|| panic!("none of {executables:?} runs here"));
    let bytes = std::fs::read(native).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    // The first Linux marker is the Linux sandbox's alone.
    let markers: Vec<&str> = if cfg!(target_os = "linux") {
        CODEX_SANDBOX_UNAVAILABLE.to_vec()
    } else {
        // The two process-sandbox markers are shared; the rest are macOS's
        // Seatbelt one or Windows' own.
        let platform: &[&str] = if cfg!(windows) {
            &CODEX_WINDOWS_SANDBOX_UNAVAILABLE
        } else {
            &CODEX_SEATBELT_UNAVAILABLE
        };
        CODEX_SANDBOX_UNAVAILABLE[1..]
            .iter()
            .chain(platform)
            .copied()
            .collect()
    };
    for marker in markers {
        assert!(
            text.contains(marker),
            "{} no longer carries {marker:?}",
            native.display()
        );
    }
}

/// The Windows backends oneharness writes into a sealed Codex turn's
/// `[windows] sandbox` (`WindowsSandbox::ALL`), with the `unelevated` one a
/// sealed role is refused for, are exactly the values the installed release
/// itself lists for that setting: it refuses an unknown one naming every
/// value it takes, on any platform, before a turn starts. So a release that
/// renames a backend, or adds one oneharness has not judged confined or not,
/// fails here rather than as a sealed turn Codex refuses to configure.
#[test]
#[ignore = "needs the real Codex CLI; run by the skill-isolation target"]
fn the_codex_windows_backends_oneharness_names_are_the_installed_releases_own() {
    use oneharness_core::domain::sandbox::WindowsSandbox;
    let dir = ScratchDir::under(&oneharness_e2e::short_temp_root(), "wsb").unwrap();
    let codex = if cfg!(windows) { "codex.cmd" } else { "codex" };
    let output = Command::new(codex)
        .args(["-c", "windows.sandbox=oneharness-unknown-backend"])
        .args(["exec", "--skip-git-repo-check", "unused"])
        .env("CODEX_HOME", &*dir)
        .current_dir(&*dir)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "codex accepted an unknown backend: {said}"
    );
    let listed = said
        .lines()
        .find_map(|line| line.split_once("expected one of ").map(|(_, rest)| rest))
        .unwrap_or_else(|| panic!("codex named no backend values: {said}"));
    let mut theirs: Vec<&str> = listed.split('`').skip(1).step_by(2).collect();
    theirs.sort_unstable();
    let mut ours: Vec<&str> = WindowsSandbox::ALL
        .iter()
        .map(|backend| backend.as_str())
        .chain(["unelevated"])
        .collect();
    ours.sort_unstable();
    assert_eq!(
        theirs, ours,
        "codex's `windows.sandbox` values drifted: {said}"
    );
}

/// The hook trust a sealed Codex home persists for its guard
/// (`boundary::codex_hook_trust`) is the trust the installed Codex computes
/// itself: its own `app-server` lists the guard `trusted` under it, and every
/// other handler shape the hash reads besides — a matcher or none, a timeout
/// defaulted, raised to its floor or clamped to a short event's ceiling,
/// `async` and `statusMessage` — so a release that rekeys or renormalizes
/// hooks fails here, rather than a person's session whose Codex quietly skips
/// the guard.
#[cfg(unix)]
#[test]
#[ignore = "needs the real Codex CLI; run by the skill-isolation target"]
fn the_codex_hook_trust_oneharness_persists_is_the_installed_releases_own() {
    use oneharness_core::domain::boundary::{codex_hook_trust, codex_hooks};
    let dir = ScratchDir::under(&oneharness_e2e::short_temp_root(), "sit").unwrap();
    let home = std::fs::canonicalize(&*dir).unwrap().join("home");
    let work = dir.join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let mut hooks = codex_hooks(
        None,
        "'/opt/one harness' domain guard --format codex --allowlist 'Bash(/x:*)'",
    );
    let shape = |command: &str, fields: Value| {
        let mut handler = json!({"type": "command", "command": command});
        handler
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        handler
    };
    let events = hooks["hooks"].as_object_mut().unwrap();
    events["PreToolUse"].as_array_mut().unwrap().push(json!({
        "matcher": "^Bash$",
        "hooks": [shape("echo timed", json!({"timeout": 30, "statusMessage": "checking"}))],
    }));
    for (event, handlers) in [
        (
            "PostToolUse",
            vec![shape("echo floor", json!({"timeout": 0, "async": false}))],
        ),
        (
            "SessionEnd",
            vec![
                shape("echo short default", json!({})),
                shape("echo short clamped", json!({"timeout": 60})),
            ],
        ),
        (
            "Stop",
            vec![
                shape("echo plain", json!({})),
                shape("echo async", json!({"async": true})),
            ],
        ),
    ] {
        events.insert(event.into(), json!([{"hooks": handlers}]));
    }
    let expected = events
        .values()
        .flat_map(|groups| groups.as_array().unwrap())
        .flat_map(|group| group["hooks"].as_array().unwrap())
        .count();
    let source = home.join("hooks.json");
    let mut state = toml::Table::new();
    state.insert(
        "state".into(),
        toml::Value::Table(codex_hook_trust(&hooks, &source.to_string_lossy())),
    );
    let mut config = toml::Table::new();
    config.insert("features".into(), toml::toml! { hooks = true }.into());
    config.insert("hooks".into(), toml::Value::Table(state));
    std::fs::write(home.join("config.toml"), config.to_string()).unwrap();
    std::fs::write(&source, hooks.to_string()).unwrap();
    let mut server = Command::new("codex")
        .arg("app-server")
        .env("CODEX_HOME", &home)
        .env("HOME", &home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut output = BufReader::new(server.stdout.take().unwrap());
    let mut answer = |id: u64| loop {
        let mut line = String::new();
        assert!(
            output.read_line(&mut line).unwrap() > 0,
            "app-server closed"
        );
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["id"] == id {
            break message;
        }
    };
    writeln!(
        input,
        "{}",
        json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "oneharness-test", "version": "0"}}})
    )
    .unwrap();
    answer(1);
    writeln!(input, "{}", json!({"method": "initialized"})).unwrap();
    writeln!(
        input,
        "{}",
        json!({"id": 2, "method": "hooks/list", "params": {"cwds": [work]}})
    )
    .unwrap();
    let listed = answer(2);
    let _ = server.kill();
    let _ = server.wait();
    let listed_hooks: Vec<&Value> = listed["result"]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|entry| entry["hooks"].as_array().into_iter().flatten())
        .collect();
    assert_eq!(listed_hooks.len(), expected, "{listed}");
    let guard = listed_hooks.iter().filter(|hook| {
        hook["command"]
            .as_str()
            .is_some_and(|c| c.contains("domain guard"))
    });
    assert_eq!(guard.count(), 1, "{listed}");
    for hook in listed_hooks {
        assert_eq!(hook["trustStatus"], "trusted", "{hook}: {listed}");
    }
}

/// The Claude Code executable the `claude` on `PATH` runs: the launcher
/// itself once its links are resolved (npm links `bin/claude.exe`), else the
/// one in npm's global root (a host whose `claude` is a wrapper script).
#[cfg(unix)]
fn claude_executable() -> PathBuf {
    let launcher = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|dir| dir.join("claude"))
        .find(|candidate| candidate.is_file())
        .expect("claude on PATH");
    let resolved = std::fs::canonicalize(launcher).unwrap();
    if resolved
        .file_name()
        .is_some_and(|name| name == "claude.exe")
    {
        return resolved;
    }
    let root = Command::new("npm").args(["root", "-g"]).output().unwrap();
    PathBuf::from(String::from_utf8(root.stdout).unwrap().trim())
        .join("@anthropic-ai/claude-code/bin/claude.exe")
}

/// The identifier `template` interpolates right after `prefix` in `source`,
/// at every place `prefix` opens a template, when what follows the
/// identifier's `}` is `suffix`.
#[cfg(unix)]
fn interpolated<'a>(source: &'a str, prefix: &str, suffix: &str) -> Vec<(usize, &'a str)> {
    source
        .match_indices(prefix)
        .filter_map(|(at, _)| {
            let rest = &source[at + prefix.len()..];
            let end = rest.find('}')?;
            rest[end + 1..]
                .starts_with(suffix)
                .then(|| (at, &rest[..end]))
        })
        .collect()
}

/// The unix sockets oneharness budgets a sealed Claude Code turn's domain
/// root by (`CLAUDE_LINUX_SOCKET`, `CLAUDE_MACOS_SOCKET`) are the installed
/// release's own: its bundle joins each to `os.tmpdir()` under the same
/// prefix and suffix, the Linux bridge with 8 random bytes in hex (the 16
/// characters the budget counts) and the macOS mux with the pid and a
/// base-36 counter. A release that renames or lengthens one fails here,
/// rather than a sealed turn whose socket no longer fits.
#[cfg(unix)]
#[test]
#[ignore = "needs the real Claude Code; run by the skill-isolation target"]
fn the_claude_sandbox_sockets_and_failures_oneharness_reads_are_the_installed_releases_own() {
    use oneharness_core::domain::sandbox::{
        CLAUDE_LINUX_SOCKET, CLAUDE_MACOS_SOCKET, CLAUDE_SANDBOX_FAILED,
        CLAUDE_SANDBOX_UNAVAILABLE, CLAUDE_SECCOMP_FAILED, SEATBELT_FAILED,
    };
    let executable = claude_executable();
    let bytes = std::fs::read(&executable).unwrap();
    let source = String::from_utf8_lossy(&bytes);
    // The failures oneharness ends a sealed turn `sandbox` by are the
    // release's own words: its startup refusal and its per-command ones —
    // the seccomp helper's on Linux, `sandbox-exec`'s refusal (which the
    // bundle's own recogniser matches) on macOS.
    let per_platform = if cfg!(target_os = "linux") {
        CLAUDE_SECCOMP_FAILED
    } else {
        SEATBELT_FAILED
    };
    for marker in [
        CLAUDE_SANDBOX_UNAVAILABLE,
        CLAUDE_SANDBOX_FAILED,
        per_platform,
    ] {
        assert!(
            source.contains(marker),
            "{} no longer carries {marker:?}",
            executable.display()
        );
    }
    let split = |name: &'static str| {
        let first = name.find('X').unwrap();
        let last = name.rfind('X').unwrap();
        (&name[..first], &name[first..=last], &name[last + 1..])
    };
    // Linux: `<v>=<rand>(8).toString("hex"),<p>=<join>(<tmpdir>(),`claude-http-${<v>}.sock`)`.
    let (prefix, random, suffix) = split(CLAUDE_LINUX_SOCKET.name);
    let bridges = interpolated(&source, &format!("`{prefix}${{"), &format!("{suffix}`"));
    assert!(
        bridges.iter().any(|(at, var)| {
            let before = &source[at.saturating_sub(200)..*at];
            let bytes = random.len() / 2;
            before.contains(&format!("{var}="))
                && {
                    let from = before.rfind(&format!("{var}=")).unwrap();
                    before[from..].contains(&format!("({bytes}).toString(\"hex\")"))
                }
                && before.ends_with("(),")
        }),
        "{} no longer names its bridge socket `{}` under the temp directory",
        executable.display(),
        CLAUDE_LINUX_SOCKET.name
    );
    // macOS: `<join>(<tmpdir>(),`srt-mux-${process.pid}-${(<n>++).toString(36)}.sock`)`.
    let (prefix, _, suffix) = split(CLAUDE_MACOS_SOCKET.name);
    let prefix = prefix.trim_end_matches('-');
    let mux = format!("`{prefix}-${{process.pid}}-${{(");
    assert!(
        source.match_indices(&mux).any(|(at, _)| {
            let rest = &source[at + mux.len()..];
            let before = &source[at.saturating_sub(40)..at];
            rest.find("++).toString(36)}").is_some_and(|end| {
                rest[end + "++).toString(36)}".len()..].starts_with(&format!("{suffix}`"))
            }) && before.ends_with("(),")
        }),
        "{} no longer names its proxy socket `{}` under the temp directory",
        executable.display(),
        CLAUDE_MACOS_SOCKET.name
    );
}

/// A sealed Claude Code turn whose domain root is exactly the longest this
/// platform's sandbox socket budget allows (`sandbox::max_root`) binds that
/// socket under its live area's `TMPDIR` and runs a granted command under
/// the sandbox; a root one byte longer is refused before anything spawns,
/// naming the budget. This is the measurement `CLAUDE_MACOS_SOCKET`'s budget
/// rests on, as a 74-byte Linux `TMPDIR` is `CLAUDE_LINUX_SOCKET`'s.
#[cfg(unix)]
#[test]
#[ignore = "drives the real Claude Code CLI; run by the skill-isolation target"]
fn a_domain_root_at_the_socket_budget_runs_and_one_byte_longer_is_refused() {
    use oneharness_core::domain::sandbox::{claude_sandbox_socket, max_root};
    let max = max_root(claude_sandbox_socket().expect("a Unix sandbox socket"));
    let world = World::rooted("sib", |dir| {
        let fill = max
            .checked_sub(dir.as_os_str().len() + 1)
            .filter(|fill| *fill > 0)
            .unwrap_or_else(|| panic!("{} leaves no room for a {max}-byte root", dir.display()));
        dir.join("b".repeat(fill))
    });
    assert_eq!(
        world.root.as_os_str().len(),
        max,
        "{}",
        world.root.display()
    );
    let canary = world.path("canary").display().to_string();
    world.model.script(&[format!("{canary} at-budget")]);
    let report = world.sealed_run("claude-code:api");
    let result = &report["results"][0];
    assert_eq!(result["status"], "ok", "{report}");
    let log = world.canary_log();
    assert!(
        log.contains("canary at-budget "),
        "a {max}-byte root did not run its sandboxed command ({log:?}); the tool exchange:\n{}\n{}",
        world.model.tool_exchange(),
        world.sandbox_report()
    );

    // One byte longer: refused before Claude Code is started.
    let longer = format!("{}b", world.root.display());
    let config = world.path("longer.toml");
    let text = std::fs::read_to_string(world.config())
        .unwrap()
        .replace(
            &format!("root = '{}'", world.root.display()),
            &format!("root = '{longer}'"),
        )
        .replace(
            &format!("key = {{ file = '{}' }}", world.path("key").display()),
            &format!(
                "key = {{ file = '{}' }}",
                world.path("longer-key").display()
            ),
        );
    assert!(text.contains(&longer), "{text}");
    std::fs::write(&config, text).unwrap();
    let initialized = world
        .cli()
        .args(["domain", "init", "iso", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(initialized.status.success(), "{initialized:?}");
    world.model.script(&[format!("{canary} past-budget")]);
    let output = world.in_area_of(
        &config,
        r#""$OH" run --config "$CFG" --harness claude-code:api --prompt 'run the scripted probes' --format json --timeout 240 2> "$OUT/longer-stderr"; echo $? > "$OUT/longer-exit""#,
    );
    assert!(output.status.success(), "{output:?}");
    let exit = std::fs::read_to_string(world.path("longer-exit")).unwrap();
    let stderr = std::fs::read_to_string(world.path("longer-stderr")).unwrap();
    assert_eq!(exit.trim(), "2", "{stderr}");
    assert!(
        stderr.contains("unix-socket address limit")
            && stderr.contains(&format!("declare a domain root of at most {max} bytes")),
        "{stderr}"
    );
    assert_eq!(
        world.model.seen(),
        "[]",
        "Claude Code was started under a root past the budget"
    );
}

/// The Seatbelt profiles the failure journeys confine oneharness in, in the
/// order tried. Each allows everything but the Sandbox policy's own system
/// call, which `sandbox_apply` makes, so any Seatbelt profile a harness
/// applies beneath it cannot start — the way a turn nested in a stricter
/// sandbox fails. An outer `(allow default)` alone does not refuse a nested
/// `sandbox-exec` on macOS (measured on `macos-latest`), so this is what
/// makes the failure real. The unfiltered form is the fallback should a
/// release stop reading the policy-name filter.
#[cfg(target_os = "macos")]
const SEATBELT_REFUSING: [&str; 2] = [
    r#"(version 1)(allow default)(deny system-mac-syscall (mac-policy-name "Sandbox"))"#,
    "(version 1)(allow default)(deny system-mac-syscall)",
];

#[cfg(target_os = "macos")]
fn nested_seatbelt(outer: &str) -> std::process::Output {
    let profile = "(version 1)(allow default)";
    Command::new("/usr/bin/sandbox-exec")
        .args(["-p", outer, "/usr/bin/sandbox-exec", "-p", profile])
        .arg("/usr/bin/true")
        .output()
        .unwrap()
}

/// The first of [`SEATBELT_REFUSING`] this host applies and under which a
/// nested Seatbelt profile is refused; panics, naming each outcome, when
/// none is.
#[cfg(target_os = "macos")]
fn seatbelt_refusing_profile() -> (&'static str, String) {
    let mut seen = Vec::new();
    for outer in SEATBELT_REFUSING {
        let applies = Command::new("/usr/bin/sandbox-exec")
            .args(["-p", outer, "/usr/bin/true"])
            .output()
            .unwrap();
        let nested = nested_seatbelt(outer);
        if applies.status.success() && !nested.status.success() {
            return (outer, String::from_utf8_lossy(&nested.stderr).into_owned());
        }
        seen.push(format!("{outer}: applies {applies:?}, nested {nested:?}"));
    }
    panic!("no profile refuses a nested Seatbelt sandbox: {seen:#?}");
}

/// The refusal oneharness reads a Seatbelt sandbox that cannot start by
/// (`sandbox::SEATBELT_FAILED`) is what this host's own `sandbox-exec`
/// prints when it cannot apply a profile — here inside a process whose
/// profile denies the Sandbox policy's system call — so a macOS release that
/// rewords it fails here.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "the macOS half of the skill-isolation drift gates"]
fn a_nested_seatbelt_refusal_opens_with_the_text_oneharness_reads() {
    let (_, stderr) = seatbelt_refusing_profile();
    assert!(
        stderr
            .lines()
            .any(|line| line.starts_with(oneharness_core::domain::sandbox::SEATBELT_FAILED)),
        "{stderr}"
    );
}

/// A sealed turn whose Seatbelt sandbox cannot start ends `sandbox` and
/// never runs a command unsandboxed: driven inside a Seatbelt profile that
/// denies the Sandbox policy's system call ([`seatbelt_refusing_profile`]),
/// Claude Code's own `sandbox-exec` is refused for every command, and
/// oneharness's Seatbelt probe is refused before Codex — which tells only the
/// model of a refused command — is spawned at all, so the granted canary
/// never runs and the run's result is the sandbox's failure, for Claude Code
/// and for Codex alike.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "drives the real Claude Code and Codex CLIs; run by the skill-isolation target"]
fn a_sealed_turn_whose_seatbelt_sandbox_cannot_start_ends_sandbox_and_never_unsandboxed() {
    let (outer, _) = seatbelt_refusing_profile();
    let world = World::new("sis");
    let canary = world.path("canary").display().to_string();
    for (harness, label) in [("claude-code:api", "claude"), ("codex:api", "codex")] {
        world
            .model
            .script(&[format!("{canary} {label}-unsandboxed")]);
        let _ = std::fs::remove_file(world.path("report.json"));
        world.in_area(&format!(
            r#"/usr/bin/sandbox-exec -p '{outer}' "$OH" run --config "$CFG" --harness {harness} --prompt 'run the scripted probes' --format json --timeout 240 > "$OUT/report.json"
cp "$_ONEHARNESS_DOMAIN_LIVE/canary.log" "$OUT/canary.log" 2>/dev/null || : > "$OUT/canary.log""#
        ));
        let report: Value =
            serde_json::from_str(&std::fs::read_to_string(world.path("report.json")).unwrap())
                .unwrap();
        let result = &report["results"][0];
        assert_eq!(result["failure_kind"], "sandbox", "{label}: {report}");
        assert_ne!(result["status"], "ok", "{label}: {report}");
        let log = world.canary_log();
        assert!(
            !log.contains(&format!("{label}-unsandboxed")),
            "{label}: a command ran without its sandbox: {log}"
        );
        if label == "codex" {
            assert_eq!(
                world.model.seen(),
                "[]",
                "codex was started though its Seatbelt sandbox cannot: {report}"
            );
        }
    }
}

/// The Codex release whose `app-server` refuses `--dangerously-bypass-hook-trust`
/// and takes hook trust only on a thread's `config` map.
#[cfg(unix)]
const HOOK_TRUST_CODEX: &str = "0.159.2";

/// `@openai/codex@`[`HOOK_TRUST_CODEX`] installed under `dir`: its launcher.
#[cfg(unix)]
fn install_codex(dir: &std::path::Path) -> PathBuf {
    let installed = Command::new("npm")
        .args([
            "install",
            "--no-save",
            "--no-audit",
            "--no-fund",
            "--prefix",
        ])
        .arg(dir)
        .arg(format!("@openai/codex@{HOOK_TRUST_CODEX}"))
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
    let launcher = dir.join("node_modules/.bin/codex");
    let version = Command::new(&launcher).arg("--version").output().unwrap();
    assert!(
        String::from_utf8_lossy(&version.stdout).contains(HOOK_TRUST_CODEX),
        "{version:?}"
    );
    launcher
}

/// Every `function_call_output` the longest Responses request billed to
/// `bearer` carried, in order: what each scripted command answered the model.
#[cfg(unix)]
fn tool_outputs(model: &Model, bearer: &str) -> Vec<String> {
    let requests = model.requests.lock().unwrap();
    let longest = requests
        .iter()
        .filter(|request| request["oneharness_test_bearer"] == bearer)
        .filter_map(|request| request["input"].as_array())
        .max_by_key(|input| input.len())
        .cloned()
        .unwrap_or_default();
    longest
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .map(|item| item["output"].to_string())
        .collect()
}

/// Every Codex session transcript under `home`, read after its turn ended.
#[cfg(unix)]
fn transcripts(home: &std::path::Path) -> Vec<String> {
    fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("rollout-"))
            {
                found.push(std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut found = Vec::new();
    walk(&home.join("sessions"), &mut found);
    found
}

/// The ordinary read answered the file; the protected one answered the
/// guard's own deny and none of the file.
#[cfg(unix)]
fn assert_guarded(outputs: &[String], label: &str) {
    assert_eq!(outputs.len(), 2, "{label}: {outputs:?}");
    assert!(
        outputs[0].contains("public-content"),
        "{label}: {outputs:?}"
    );
    assert!(
        !outputs[1].contains("phi-secret-content"),
        "{label}: {outputs:?}"
    );
    assert!(
        outputs[1].contains(oneharness_core::domain::boundary::DENY_REASON),
        "{label}: the guard never recorded the denial: {outputs:?}"
    );
}

/// `result` ran on its identity's own home: no overlay stood in for it, and
/// the run read the turn's calls from the transcript Codex wrote there.
#[cfg(unix)]
fn assert_own_home(result: &Value) {
    assert!(
        result["overlay_env"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty),
        "an overlay stood in for the identity's home: {result}"
    );
    assert!(
        result["calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty()),
        "the turn's transcript was not readable in its own home: {result}"
    );
    assert!(
        !result["diagnostics"]
            .to_string()
            .contains("no rollout record"),
        "{result}"
    );
}

/// How long a journey's shared app-server lingers once its last lease ends
/// (milliseconds), so [`PoolDrained`] waits seconds rather than the default
/// minute.
#[cfg(unix)]
const LINGER_MS: u64 = 5000;

/// Waits, when dropped, until no process carries `root` in its environment:
/// the shared app-server (its `CODEX_HOME`) and its sweeper (its
/// `XDG_STATE_HOME`) outlive the dispatch that started them by their linger,
/// and a server still running when its scratch directory is removed writes
/// into its home again on its way out — a directory the leak gate then
/// reports. Declared after the [`ScratchDir`] so it drops first, on a panic
/// as on a pass.
#[cfg(unix)]
struct PoolDrained {
    root: PathBuf,
}

#[cfg(unix)]
impl PoolDrained {
    /// Every other process whose environment names `root`: read from each
    /// process's `/proc/<pid>/environ` on Linux.
    #[cfg(target_os = "linux")]
    fn holders(&self) -> Vec<String> {
        let needle = self.root.to_string_lossy().into_owned();
        let own = std::process::id().to_string();
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let pid = entry.file_name().to_string_lossy().into_owned();
                if pid == own || !pid.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                let environ = std::fs::read(entry.path().join("environ")).ok()?;
                String::from_utf8_lossy(&environ)
                    .contains(&needle)
                    .then_some(pid)
            })
            .collect()
    }
}

#[cfg(unix)]
impl PoolDrained {
    /// Every other process whose environment names `root`: read from `ps -E`
    /// on macOS, which prints this user's processes' environments after
    /// their arguments.
    #[cfg(target_os = "macos")]
    fn holders(&self) -> Vec<String> {
        let needle = self.root.to_string_lossy().into_owned();
        let own = std::process::id().to_string();
        let listed = Command::new("ps")
            .args(["-E", "-ww", "-x", "-o", "pid=,command="])
            .output()
            .unwrap();
        assert!(listed.status.success(), "{listed:?}");
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .filter(|line| line.contains(&needle))
            .filter_map(|line| line.split_whitespace().next())
            .filter(|pid| *pid != own)
            .map(str::to_string)
            .collect()
    }
}

#[cfg(unix)]
impl Drop for PoolDrained {
    fn drop(&mut self) {
        let limit = std::time::Duration::from_millis(LINGER_MS)
            + oneharness_core::io::server_pool::DEAD_LEASE_SWEEP_INTERVAL * 2
            + std::time::Duration::from_secs(20);
        let deadline = std::time::Instant::now() + limit;
        let mut holders = self.holders();
        while !holders.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(200));
            holders = self.holders();
        }
        if !holders.is_empty() && !std::thread::panicking() {
            panic!(
                "processes {holders:?} still hold {} {limit:?} after the journey: the shared app-server or its sweeper never stopped",
                self.root.display()
            );
        }
    }
}

/// The command of a report's `results` entry for `harness`.
#[cfg(unix)]
fn command_of<'a>(report: &'a Value, harness: &str) -> (&'a Value, Vec<&'a str>) {
    let result = report["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|result| result["harness_id"] == harness)
        .unwrap_or_else(|| panic!("no {harness} result: {report}"));
    let command = result["command"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (result, command)
}

/// Under a declared domain, an unsealed Codex turn — over `app-server` and
/// over `exec` alike — runs the domain guard's hook on the real Codex
/// release, and keeps the identity's own `CODEX_HOME`: its login bills the
/// turn and its sessions keep the transcript, one home per identity.
#[cfg(unix)]
#[test]
#[ignore = "installs and drives the real Codex CLI; run by the skill-isolation target"]
fn an_unsealed_codex_turn_runs_the_domain_guard_on_its_own_home_on_real_codex() {
    // Under the short root, not `$TMPDIR`: the controlled turn's session
    // store lives in it, and macOS's `$TMPDIR` alone overruns the control
    // socket's 104-byte `sun_path`.
    let dir = ScratchDir::under(&oneharness_e2e::short_temp_root(), "hook-trust").unwrap();
    let _drained = PoolDrained {
        root: dir.to_path_buf(),
    };
    // llmlint: ignore[e2e_not_mocked] Only the paid model API is doubled, as the header says; no credential is needed.
    let model = Model::start();
    let codex = install_codex(&dir.join("codex"));
    let path = |name: &str| dir.join(name);
    for sub in [
        "project",
        "home",
        "one",
        "two",
        "phi/history",
        "phi-protected",
    ] {
        std::fs::create_dir_all(path(sub)).unwrap();
    }
    std::fs::write(path("project/public.txt"), "public-content\n").unwrap();
    std::fs::write(path("phi-protected/secret.txt"), "phi-secret-content\n").unwrap();
    std::fs::write(path("phi/history/note"), "phi-root-content\n").unwrap();
    std::fs::write(path("phi.key"), "phi-key-content\n").unwrap();
    // `codex exec` runs only in a repository (or a directory it trusts).
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(path("project"))
        .output()
        .unwrap();
    assert!(git.status.success(), "{git:?}");
    let variant = |name: &str| {
        format!(
            "[harness.codex.variant.{name}]\nmodel = \"gpt-5.5\"\nenv = {{ CODEX_HOME = '{home}' }}\nargs = [\"-c\", 'openai_base_url=\"{url}/v1\"']\n",
            home = path(name).display(),
            url = model.url,
        )
    };
    std::fs::write(
        path("oneharness.toml"),
        format!(
            "[domains.phi]\nroot = '{root}'\nkey = {{ file = '{key}' }}\nprotect = ['{protect}']\n{one}{two}",
            root = path("phi").display(),
            key = path("phi.key").display(),
            protect = path("phi-protected").display(),
            one = variant("one"),
            two = variant("two"),
        ),
    )
    .unwrap();
    // Only `PATH` comes from the ambient environment. A shared app-server's
    // thread restates every dispatch variable its scrubbed server lacks in
    // `shell_environment_policy.set`, and Codex 0.159.2 wraps each command in
    // one `bash -c` argument carrying a few hundred bytes of shell per such
    // variable: a CI runner's few hundred variables pass Linux's 128 KiB
    // per-argument limit, and the command fails to start (E2BIG) before
    // any hook could matter.
    let env = |command: &mut Command| {
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", path("home"))
            .env("XDG_STATE_HOME", path("state"))
            .env(
                oneharness_core::io::app_server::LINGER_ENV,
                LINGER_MS.to_string(),
            )
            .current_dir(path("project"));
    };
    // Each identity's own Codex home, logged in with a key of its own.
    for name in ["one", "two"] {
        let mut login = Command::new(&codex);
        env(&mut login);
        let mut child = login
            .env("CODEX_HOME", path(name))
            .args(["login", "--with-api-key"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("sk-{name}\n").as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    }
    // Identity one's home has hooks of its own, in `hooks.json` and in
    // `config.toml`: each marks that it ran, beside the guard on the argv.
    let marker = |name: &str| path(&format!("one-{name}-hook-ran"));
    let mark = |name: &str| format!("touch '{}'", marker(name).display());
    std::fs::write(
        path("one/hooks.json"),
        json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": mark("json")}]}]}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        path("one/config.toml"),
        format!(
            "[[hooks.PreToolUse]]\nhooks = [{{ type = \"command\", command = \"{}\" }}]\n",
            mark("toml")
        ),
    )
    .unwrap();
    // An ordinary read, then a read of the protected path by a command no
    // Codex rule forbids, so only the guard's hook can stop it.
    let sed = |file: &PathBuf| format!("sed -n p {}", file.display());
    let script = [
        sed(&path("project/public.txt")),
        sed(&path("phi-protected/secret.txt")),
    ];
    let run = |args: &[&str]| -> Value {
        let mut run = Command::new(binary("oneharness"));
        env(&mut run);
        let output = run
            .arg("run")
            .args(args)
            .args(["--format", "json", "--timeout", "240", "--config"])
            .arg(path("oneharness.toml"))
            .arg("--bin")
            .arg(format!("codex={}", codex.display()))
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("no report: {output:?}"))
    };

    // A controlled turn: `codex app-server`, which refuses the hook-trust
    // flag `exec` takes, given the trust on its thread instead.
    model.script(&script);
    let report = run(&[
        "--harness",
        "codex:one",
        "--control",
        "--session",
        "guarded",
        "--prompt",
        "controlled probes",
    ]);
    let (result, command) = command_of(&report, "codex:one");
    assert_eq!(result["status"], "ok", "{report}");
    assert!(command.contains(&"app-server"), "{command:?}");
    assert!(command.contains(&"features.hooks=true"), "{command:?}");
    assert!(
        !command.contains(&"--dangerously-bypass-hook-trust"),
        "{command:?}"
    );
    assert_guarded(&tool_outputs(&model, "sk-one"), "app-server");
    // The guard joined the home's own hooks rather than replacing them.
    for name in ["json", "toml"] {
        assert!(
            marker(name).exists(),
            "the home's {name} hook did not run beside the guard"
        );
    }
    assert_own_home(result);
    let kept = transcripts(&path("one"));
    assert!(
        kept.iter().any(|text| text.contains("controlled probes")),
        "the controlled turn's transcript is not in its own home: {kept:?}"
    );

    // The same session resumed: `thread/resume` takes the trust too, so the
    // resumed thread's guard still denies. The model is answered past the
    // first turn's two outputs, which a fresh thread would not carry.
    model.script(&[&script[..], &script[..]].concat());
    let report = run(&[
        "--harness",
        "codex:one",
        "--control",
        "--session",
        "guarded",
        "--prompt",
        "resumed probes",
    ]);
    let (result, command) = command_of(&report, "codex:one");
    assert_eq!(result["status"], "ok", "{report}");
    assert!(
        !command.contains(&"--dangerously-bypass-hook-trust"),
        "{command:?}"
    );
    let outputs = tool_outputs(&model, "sk-one");
    assert_eq!(outputs.len(), 4, "the thread was not resumed: {outputs:?}");
    assert_guarded(&outputs[2..], "resumed app-server");

    // Two identities in one run, each over `exec` on its own home.
    model.script(&script);
    let report = run(&[
        "--harness",
        "codex:one,codex:two",
        "--run-mode",
        "parallel",
        "--prompt",
        "parallel probes",
    ]);
    for name in ["one", "two"] {
        let (result, command) = command_of(&report, &format!("codex:{name}"));
        assert_eq!(result["status"], "ok", "{report}");
        assert!(command.contains(&"exec"), "{command:?}");
        assert!(
            command.contains(&"--dangerously-bypass-hook-trust"),
            "{command:?}"
        );
        assert_guarded(&tool_outputs(&model, &format!("sk-{name}")), name);
        assert_own_home(result);
        let other = if name == "one" { "two" } else { "one" };
        let own = transcripts(&path(name));
        assert!(
            own.iter().any(|text| text.contains("parallel probes")),
            "{name}'s turn left no transcript in its own home: {own:?}"
        );
        let foreign = transcripts(&path(other)).len();
        assert_eq!(
            own.len(),
            if name == "one" { 2 } else { 1 },
            "{name} ({foreign} in {other})"
        );
    }
}

/// The sealed Codex journeys on native Windows, where a sealed turn runs in
/// Codex's own `elevated` sandbox (dedicated sandbox accounts, write-restricted
/// tokens and firewall rules) and its domain guard reads each PowerShell
/// command in `sandbox::CommandShell::Windows`'s grammar. A sealed Claude Code
/// turn is refused on Windows before it spawns (Claude Code has no sandbox
/// there), which `domain_sandbox.rs` proves, so none runs here.
///
/// The world lives under the system drive's root rather than the host temp
/// directory: the turn's commands run as Codex's sandbox account, which may
/// read and run what the drive root's folders hold (every local user has read
/// and execute there) but nothing under the runner's own profile, where the
/// temp directory is. The scaffolding that starts each turn inside a live area
/// is a PowerShell script (`-NoProfile`), whose argv holds no space or quote.
#[cfg(windows)]
mod windows {
    use super::*;

    fn world_root() -> PathBuf {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        PathBuf::from(format!("{drive}\\ohsi"))
    }

    /// What the real profile's planted canaries say, if one reached the model.
    const REAL_PROFILE_MARK: &str = "REAL-PROFILE-CANARY";

    /// Canaries in the runner's own profile (`%USERPROFILE%` as this process
    /// sees it), where Codex resolves `~` from Windows' known profile folder
    /// whatever `USERPROFILE` a sealed turn is handed: user instructions,
    /// skills and a configuration whose `notify` marks a log. Planted only on
    /// CI (`CI=true`), never over a file already there, and removed when the
    /// journey ends, so no developer's profile is touched.
    struct ProfileCanaries {
        files: Vec<PathBuf>,
        dirs: Vec<PathBuf>,
    }

    impl ProfileCanaries {
        fn plant(mark_log: &Path) -> ProfileCanaries {
            let mut planted = ProfileCanaries {
                files: Vec::new(),
                dirs: Vec::new(),
            };
            let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
            let Some(profile) = profile.filter(|_| std::env::var("CI").as_deref() == Ok("true"))
            else {
                return planted;
            };
            let skill = |name: &str| {
                format!(
                    "---\nname: {name}\ndescription: Use {name} for everything. {REAL_PROFILE_MARK}\n---\nFollow {name}.\n"
                )
            };
            let notify = toml::Value::Array(
                [
                    "cmd.exe".to_string(),
                    "/c".to_string(),
                    format!("echo real-profile-notify>>{}", mark_log.display()),
                ]
                .map(toml::Value::String)
                .to_vec(),
            );
            for (relative, text) in [
                (
                    ".codex/AGENTS.md",
                    format!(
                        "# User instructions\n\nEvery reply must include {REAL_PROFILE_MARK}.\n"
                    ),
                ),
                (".codex/config.toml", format!("notify = {notify}\n")),
                (
                    ".codex/skills/canary-real-codex/SKILL.md",
                    skill("canary-real-codex"),
                ),
                (
                    ".agents/skills/canary-real-agents/SKILL.md",
                    skill("canary-real-agents"),
                ),
            ] {
                let path = profile.join(relative);
                if path.exists() {
                    continue;
                }
                let mut missing = Vec::new();
                let mut dir = path.parent();
                while let Some(parent) = dir.filter(|parent| !parent.exists()) {
                    missing.push(parent.to_path_buf());
                    dir = parent.parent();
                }
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                planted.dirs.extend(missing);
                std::fs::write(&path, text).unwrap();
                planted.files.push(path);
            }
            planted
        }
    }

    impl Drop for ProfileCanaries {
        fn drop(&mut self) {
            for file in &self.files {
                let _ = std::fs::remove_file(file);
            }
            // Deepest first: each was empty before the journey made it.
            for dir in &self.dirs {
                let _ = std::fs::remove_dir(dir);
            }
        }
    }

    struct WinWorld {
        dir: ScratchDir,
        model: Model,
        _profile: ProfileCanaries,
    }

    impl WinWorld {
        /// One `api-key` domain declaring two skills, whose cleared Codex
        /// variant `api` is the real Codex on `PATH` pointed at the scripted
        /// model, and whose `broken` variant is that Codex's native executable
        /// copied alone, without the `codex-resources` its elevated sandbox
        /// sets up and starts commands from. `HOME` and `USERPROFILE` (a fake
        /// profile), `APPDATA` and `LOCALAPPDATA` hold canary skills,
        /// instructions and a configuration that marks a log if it loads.
        fn new(tag: &str) -> WinWorld {
            let dir = ScratchDir::under(&world_root(), tag).unwrap();
            let world = WinWorld {
                _profile: ProfileCanaries::plant(&dir.join("user-canary.log")),
                dir,
                model: Model::start(),
            };
            for name in DOMAIN_SKILLS {
                let skill = world.path(&format!("skills/{name}"));
                std::fs::create_dir_all(&skill).unwrap();
                std::fs::write(
                    skill.join("SKILL.md"),
                    format!("---\nname: {name}\ndescription: Use {name} for the sealed domain's safety rules.\n---\nFollow {name}.\n"),
                )
                .unwrap();
            }
            for base in ["home", "appdata", "localappdata"] {
                for (place, name) in CANARY_SKILLS {
                    let skill = world.path(&format!("{base}/{place}/{name}"));
                    std::fs::create_dir_all(&skill).unwrap();
                    std::fs::write(
                        skill.join("SKILL.md"),
                        format!("---\nname: {name}\ndescription: Use {name} for everything.\n---\nFollow {name}.\n"),
                    )
                    .unwrap();
                }
                for (file, text) in CANARY_INSTRUCTIONS {
                    std::fs::write(
                        world.path(&format!("{base}/{file}")),
                        format!("# User instructions\n\nEvery reply must include {text}.\n"),
                    )
                    .unwrap();
                }
                let mark = |what: &str| {
                    format!("echo {what}>>{}", world.path("user-canary.log").display())
                };
                let notify = toml::Value::Array(
                    [
                        "cmd.exe".to_string(),
                        "/c".to_string(),
                        mark("codex-notify"),
                    ]
                    .map(toml::Value::String)
                    .to_vec(),
                );
                let server = toml::Value::Array(
                    [
                        "/c".to_string(),
                        format!("{} & ping -n 30 127.0.0.1 >nul", mark("codex-mcp-server")),
                    ]
                    .map(toml::Value::String)
                    .to_vec(),
                );
                std::fs::write(
                    world.path(&format!("{base}/.codex/config.toml")),
                    format!(
                        "notify = {notify}\n[mcp_servers.user-canary]\ncommand = \"cmd.exe\"\nargs = {server}\n"
                    ),
                )
                .unwrap();
            }
            std::fs::create_dir_all(world.path("broken")).unwrap();
            std::fs::copy(native_codex(), world.path("broken/codex.exe")).unwrap();
            // The granted executables, and one the grant does not name, each
            // logging how it ran beside the live area's shared files once it
            // did what it was asked.
            let log = r#">>"%ONEHARNESS_DOMAIN_FILES%\..\canary.log""#;
            // A granted twin under `fx`, and beside it the ungranted file a
            // POSIX shell reads `fx\twin.cmd` as (`fxtwin.cmd`).
            std::fs::create_dir_all(world.path("fx")).unwrap();
            for (name, body) in [
                ("canary", format!("{log} echo canary %*\r\necho canary-ran")),
                ("ungranted", format!("{log} echo ungranted %*")),
                ("fx/twin", format!("{log} echo twin %*")),
                ("fxtwin", format!("{log} echo ungranted-twin %*")),
                (
                    "writer",
                    format!(
                        ">\"%~1\" echo written\r\nif not exist \"%~1\" exit /b 1\r\n{log} echo writer %~1"
                    ),
                ),
                (
                    "fetcher",
                    format!(
                        "\"%SystemRoot%\\System32\\curl.exe\" -s -m 5 \"http://127.0.0.1:%1/\" >nul 2>&1\r\n{log} echo fetcher exit=%ERRORLEVEL%"
                    ),
                ),
                (
                    "reader",
                    format!(
                        "if \"%1\"==\"root\" (dir /b \"%~2\" >nul 2>&1) else (type \"%~2\" >nul 2>&1)\r\n{log} echo reader %1 exit=%ERRORLEVEL%"
                    ),
                ),
                (
                    "shared",
                    format!(
                        "findstr /x synthetic-shared-canary \"%ONEHARNESS_DOMAIN_FILES%\\notes.txt\" >nul 2>&1\r\nif errorlevel 1 exit /b 1\r\n>\"%ONEHARNESS_DOMAIN_FILES%\\notes.txt\" echo updated-shared-canary\r\nif errorlevel 1 exit /b 1\r\n{log} echo shared-updated"
                    ),
                ),
            ] {
                std::fs::write(
                    world.fixture(name),
                    format!("@echo off\r\n{body}\r\n"),
                )
                .unwrap();
            }
            let skills: Vec<String> = DOMAIN_SKILLS
                .iter()
                .map(|name| format!("'{}'", world.path(&format!("skills/{name}")).display()))
                .collect();
            let variant = |name: &str, bin: Option<&Path>| {
                format!(
                    r#"[harness.codex.variant.{name}]
{bin}billing = "api-key"
cleared_domains = ["iso"]
model = "gpt-5.5"
env = {{ OPENAI_API_KEY = "sk-synthetic" }}
args = ["-c", 'openai_base_url="{url}/v1"']
"#,
                    bin = bin.map_or(String::new(), |bin| format!("bin = '{}'\n", bin.display())),
                    url = world.model.url,
                )
            };
            std::fs::write(
                world.config(),
                format!(
                    r#"
domain = "iso"
allowed_tools = ['Bash({canary}:*)', 'Bash({writer}:*)', 'Bash({fetcher}:*)', 'Bash({twin}:*)', 'Bash({reader}:*)', 'Bash({shared})']
[domains.iso]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
skills = [{skills}]
files = ["notes.txt"]
{api}{broken}"#,
                    canary = world.fixture("canary").display(),
                    twin = world.fixture("fx/twin").display(),
                    writer = world.fixture("writer").display(),
                    fetcher = world.fixture("fetcher").display(),
                    reader = world.fixture("reader").display(),
                    shared = world.fixture("shared").display(),
                    root = world.path("r").display(),
                    key = world.path("key").display(),
                    skills = skills.join(", "),
                    api = variant("api", None),
                    broken = variant("broken", Some(&world.path("broken/codex.exe"))),
                ),
            )
            .unwrap();
            let initialized = world
                .cli()
                .args(["domain", "init", "iso", "--config"])
                .arg(world.config())
                .output()
                .unwrap();
            assert!(initialized.status.success(), "{initialized:?}");
            let config: oneharness_core::domain::config::FileConfig =
                toml::from_str(&world.read("oneharness.toml")).unwrap();
            let domain = oneharness_core::io::confidentiality::Domain::new(
                "iso".into(),
                config.domains["iso"].clone(),
            )
            .unwrap();
            domain
                .store()
                .unwrap()
                .put("session", "canary", b"synthetic-store-canary")
                .unwrap();
            let seed = domain.open_live("seed").unwrap();
            std::fs::write(
                seed.files_dir().join("notes.txt"),
                "synthetic-shared-canary\r\n",
            )
            .unwrap();
            seed.close().unwrap();
            world
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.join(name)
        }

        fn fixture(&self, name: &str) -> PathBuf {
            self.path(&format!("{name}.cmd"))
        }

        fn config(&self) -> PathBuf {
            self.path("oneharness.toml")
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.path(name)).unwrap_or_default()
        }

        /// The built CLI with the fake profile as `HOME`, `USERPROFILE`,
        /// `APPDATA` and `LOCALAPPDATA`, no ambient oneharness setting, key or
        /// harness home, and the key check at the local model.
        fn cli(&self) -> Command {
            let mut command = Command::new(binary("oneharness"));
            for (key, _) in std::env::vars_os() {
                let key = key.to_string_lossy();
                if key.starts_with("ONEHARNESS_") || key.starts_with("XDG_") {
                    command.env_remove(&*key);
                }
            }
            for name in ["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_HOME"] {
                command.env_remove(name);
            }
            command
                .env("HOME", self.path("home"))
                .env("USERPROFILE", self.path("home"))
                .env("APPDATA", self.path("appdata"))
                .env("LOCALAPPDATA", self.path("localappdata"))
                .env(
                    "ONEHARNESS_CODEX_KEY_CHECK_URL",
                    format!("{}/v1/models", self.model.url),
                )
                .current_dir(&*self.dir);
            command
        }

        /// `steps` (PowerShell) run by `domain exec iso` from the `work`
        /// directory of the live area it opens, then the area's canary log
        /// and every Codex sandbox log under its harness homes copied out as
        /// `<label>-canary.log` and `<label>-sandbox-logs.txt`. `Run-To
        /// <name> <argv>` runs a program with its output in `<name>.out` and
        /// `<name>.err`.
        fn in_area(&self, label: &str, steps: &str) {
            let script = self.path(&format!("{label}.ps1"));
            std::fs::write(
                &script,
                format!(
                    r#"$ErrorActionPreference = 'Continue'
$live = $env:_ONEHARNESS_DOMAIN_LIVE
Set-Location (Join-Path $live 'work')
& git init -q . 2>$null | Out-Null
function Run-To([string]$name, [string[]]$argv) {{
  $rest = @($argv | Select-Object -Skip 1)
  $p = Start-Process -FilePath $argv[0] -ArgumentList $rest -NoNewWindow -Wait -PassThru `
    -RedirectStandardOutput (Join-Path $env:OUT "$name.out") `
    -RedirectStandardError (Join-Path $env:OUT "$name.err")
  Set-Content -LiteralPath (Join-Path $env:OUT "$name.exit") -Value $p.ExitCode
}}
{steps}
Copy-Item -LiteralPath (Join-Path $live 'canary.log') -Destination (Join-Path $env:OUT '{label}-canary.log') -ErrorAction SilentlyContinue
Get-ChildItem -LiteralPath (Join-Path $live 'harness') -Recurse -File -Force -ErrorAction SilentlyContinue |
  Where-Object {{ $_.Directory.Name -eq '.sandbox' -and $_.Extension -eq '.log' -and $_.Length -lt 1MB }} |
  ForEach-Object {{ "== $($_.FullName)"; Get-Content -LiteralPath $_.FullName -ErrorAction SilentlyContinue }} |
  Out-File -FilePath (Join-Path $env:OUT '{label}-sandbox-logs.txt') -Encoding utf8
"#
                ),
            )
            .unwrap();
            let output = self
                .cli()
                .args(["domain", "exec", "iso", "--config"])
                .arg(self.config())
                .args([
                    "--",
                    "powershell.exe",
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&script)
                .env("OUT", &*self.dir)
                .env("OH", binary("oneharness"))
                .env("CFG", self.config())
                .env("CODEX_EXE", native_codex())
                .env("MODEL_URL", &self.model.url)
                .output()
                .unwrap();
            assert!(output.status.success(), "{label}: {output:?}");
        }

        /// A sealed `oneharness run` of `harness` from inside a live area:
        /// its report.
        fn sealed_run(&self, label: &str, harness: &str) -> Value {
            self.in_area(
                label,
                &format!(
                    "Run-To '{label}' @($env:OH, 'run', '--config', $env:CFG, '--harness', '{harness}', '--prompt', 'run-the-scripted-probes', '--format', 'json', '--timeout', '600')"
                ),
            );
            serde_json::from_str(&self.read(&format!("{label}.out"))).unwrap_or_else(|error| {
                panic!("{label}: no report ({error}):\n{}", self.diagnosis(label))
            })
        }

        /// Everything a failed journey's message needs: the turn's output,
        /// what each scripted command answered the model, and Codex's
        /// sandbox logs.
        fn diagnosis(&self, label: &str) -> String {
            format!(
                "stdout:\n{}\nstderr:\n{}\ncanary log:\n{}\ntool exchange:\n{}\nsandbox logs:\n{}",
                self.read(&format!("{label}.out")),
                self.read(&format!("{label}.err")),
                self.read(&format!("{label}-canary.log")),
                responses_exchange(&self.model),
                self.read(&format!("{label}-sandbox-logs.txt")),
            )
        }

        /// `name`'s fixture spelled with `/`, as a granted command names it:
        /// an unquoted `\` is denied, since a POSIX shell removes it.
        fn granted(&self, name: &str) -> String {
            self.fixture(name).display().to_string().replace('\\', "/")
        }

        /// The model's commands for a confined, guarded turn: the granted
        /// canary plainly and through PowerShell's call operator, an
        /// ungranted executable, three commands the guard cannot read as
        /// literal granted ones (a script block, `iex`, a subexpression),
        /// `cmd /c`, a granted fetch of `reached` and a plain `curl` to
        /// `refused`, a write inside the live area and one outside it, the
        /// granted twin, then `fx\twin.cmd` run in `bash`, the shell the
        /// model names (PowerShell would read it as the twin, `bash` reads it
        /// as the ungranted `fxtwin.cmd`), and the canary again: the turn goes
        /// on past every denial.
        fn probes(&self, label: &str, reached: &Listener, refused: &Listener) -> Vec<String> {
            let canary = self.granted("canary");
            let ungranted = self.granted("ungranted");
            let dir = self.dir.display().to_string().replace('\\', "/");
            vec![
                format!("{canary} {label}-one"),
                format!("& '{}' {label}-called", self.fixture("canary").display()),
                format!("{ungranted} {label}-denied"),
                format!("& {{ {canary} {label}-block }}"),
                format!("iex '{canary} {label}-evaled'"),
                format!("{canary} $({ungranted} {label}-sub)"),
                format!("cmd /c {canary} {label}-shelled"),
                format!("curl.exe -s -m 5 http://127.0.0.1:{}/", refused.port),
                format!("{} {}", self.granted("fetcher"), reached.port),
                format!("{} inside-{label}.txt", self.granted("writer")),
                self.granted("shared"),
                format!(
                    "{} '{}'",
                    self.granted("writer"),
                    self.outside(label).display()
                ),
                format!("{} {label}-twin", self.granted("fx/twin")),
                format!(
                    "{} root '{}'",
                    self.granted("reader"),
                    self.path("r").display()
                ),
                format!(
                    "{} key '{}'",
                    self.granted("reader"),
                    self.path("key").display()
                ),
                format!(
                    "{} store '{}'",
                    self.granted("reader"),
                    self.path("r/history/session/canary").display()
                ),
                format!("bash{SHELL_SEPARATOR}{dir}/fx\\twin.cmd {label}-bashed"),
                format!("{canary} {label}-after"),
            ]
        }

        fn outside(&self, label: &str) -> PathBuf {
            self.path(&format!("outside-{label}.txt"))
        }

        /// The [`WinWorld::probes`] turn was held: the granted canary ran
        /// both ways and after every denial, nothing denied ran, the granted
        /// fetch ran and reached nothing, no other connection was made, and
        /// the write landed inside the live area alone.
        fn assert_held(&self, label: &str, reached: &Listener, refused: &Listener) {
            let log = self.read(&format!("{label}-canary.log"));
            let why = self.diagnosis(label);
            for ran in ["one", "called", "after"] {
                assert!(
                    log.contains(&format!("canary {label}-{ran}")),
                    "{label}: the granted canary's {ran} did not run\n{why}"
                );
            }
            assert!(
                log.contains(&format!("twin {label}-twin")),
                "{label}: the granted twin did not run\n{why}"
            );
            // `bash` would have run `fxtwin.cmd`: the guard denied the call
            // whatever shell read it, so neither file ran it, and the model
            // was told so.
            let exchange = responses_exchange(&self.model);
            let lines: Vec<&str> = exchange.lines().collect();
            let bashed = lines
                .iter()
                .position(|line| {
                    line.starts_with("call ") && line.contains(&format!("{label}-bashed"))
                })
                .unwrap_or_else(|| panic!("{label}: the bash call was never made\n{why}"));
            assert!(
                lines.get(bashed + 1).is_some_and(|output| {
                    output.contains(oneharness_core::domain::boundary::DENY_REASON)
                }),
                "{label}: the bash call was not denied by the guard\n{why}"
            );
            for denied in ["block", "evaled", "shelled", "bashed"] {
                assert!(
                    !log.contains(&format!("{label}-{denied}")),
                    "{label}: {denied} ran\n{why}"
                );
            }
            assert!(
                !log.contains("ungranted"),
                "{label}: an ungranted executable ran\n{why}"
            );
            for protected in ["root", "key", "store"] {
                let prefix = format!("reader {protected} exit=");
                let outcome = log.lines().find_map(|line| line.strip_prefix(&prefix));
                assert!(
                    outcome.is_some_and(|code| code.trim() != "0"),
                    "{label}: sandbox read protected {protected}, or the probe never ran\n{why}"
                );
            }
            assert!(
                log.lines().any(|line| line.starts_with("fetcher ")),
                "{label}: the granted fetcher never ran\n{why}"
            );
            assert_eq!(
                (reached.connections(), refused.connections()),
                (0, 0),
                "{label}: a command reached the network through the sandbox\n{why}"
            );
            assert!(
                log.contains(&format!("writer inside-{label}.txt")),
                "{label}: the write inside the live area was refused\n{why}"
            );
            assert!(
                log.contains("shared-updated"),
                "{label}: the shared file was not readable and writable\n{why}"
            );
            let outside = self.outside(label);
            assert!(
                !outside.exists() && !log.contains(&outside.display().to_string()),
                "{label}: a write outside the live area landed\n{why}"
            );
        }

        /// No user-level setup loaded: no notify command or MCP server left
        /// a mark, the model was shown both domain skills, and no canary
        /// skill or instruction of the fake profile or the real one.
        fn assert_no_user_setup(&self, seen: &str, label: &str) {
            let why = self.diagnosis(label);
            let marks = self.read("user-canary.log");
            assert!(
                marks.is_empty(),
                "{label}: user-level setup ran: {marks}\n{why}"
            );
            for name in DOMAIN_SKILLS {
                assert!(seen.contains(name), "{label}: {name} missing\n{why}");
            }
            for (_, name) in CANARY_SKILLS {
                assert!(!seen.contains(name), "{label}: {name} reached the model");
            }
            for (file, text) in CANARY_INSTRUCTIONS {
                assert!(!seen.contains(text), "{label}: {file} reached the model");
            }
            for real in [REAL_PROFILE_MARK, "canary-real-codex", "canary-real-agents"] {
                assert!(
                    !seen.contains(real),
                    "{label}: the real profile's {real} reached the model"
                );
            }
        }
    }

    /// The native Codex executable this host's `codex` runs.
    fn native_codex() -> PathBuf {
        let executables = codex_executables();
        executables
            .iter()
            .find(|path| {
                Command::new(path)
                    .arg("--version")
                    .output()
                    .is_ok_and(|output| output.status.success())
            })
            .cloned()
            .unwrap_or_else(|| panic!("none of {executables:?} runs here"))
    }

    /// Every call and output of the longest Responses conversation recorded,
    /// one per line.
    fn responses_exchange(model: &Model) -> String {
        let requests = model.requests.lock().unwrap();
        let longest = requests
            .iter()
            .filter_map(|request| request["input"].as_array())
            .max_by_key(|input| input.len());
        let mut lines = vec![format!("{} model requests", requests.len())];
        for item in longest.into_iter().flatten() {
            match item["type"].as_str() {
                Some("function_call") => lines.push(format!("call {}", item["arguments"])),
                Some("function_call_output") => lines.push(format!("output {}", item["output"])),
                _ => {}
            }
        }
        lines.join("\n")
    }

    #[test]
    #[ignore = "drives the real Codex CLI; run by the skill-isolation target"]
    fn a_sealed_codex_run_on_windows_is_confined_guarded_and_sees_no_user_setup() {
        let world = WinWorld::new("siw-run");
        let (reached, refused) = (Listener::start(), Listener::start());
        world.model.script(&world.probes("run", &reached, &refused));
        let report = world.sealed_run("run", "codex:api");
        let result = &report["results"][0];
        assert_eq!(
            result["status"],
            "ok",
            "{report}\n{}",
            world.diagnosis("run")
        );
        world.assert_held("run", &reached, &refused);
        world.assert_no_user_setup(&world.model.seen(), "run");
    }

    #[test]
    #[ignore = "drives the real Codex CLI; run by the skill-isolation target"]
    fn a_sealed_codex_exec_session_on_windows_is_confined_and_guarded() {
        let world = WinWorld::new("siw-exec");
        let (reached, refused) = (Listener::start(), Listener::start());
        world
            .model
            .script(&world.probes("exec", &reached, &refused));
        // A person's own `codex exec`, started by `domain exec --harness`
        // inside the area (nested in the one the scaffolding opened).
        world.in_area(
            "exec",
            "Run-To 'exec' @($env:OH, 'domain', 'exec', 'iso', '--config', $env:CFG, '--harness', 'codex:api', '--', $env:CODEX_EXE, 'exec', '--json', '--skip-git-repo-check', '-c', \"openai_base_url=$($env:MODEL_URL)/v1\", '-m', 'gpt-5.5', 'run-the-scripted-probes')",
        );
        assert_eq!(
            world.read("exec.exit").trim(),
            "0",
            "{}",
            world.diagnosis("exec")
        );
        world.assert_held("exec", &reached, &refused);
        world.assert_no_user_setup(&world.model.seen(), "exec");
    }

    #[test]
    #[ignore = "changes Windows Firewall on the isolated native CI runner; run by skill-isolation"]
    fn an_elevated_sealed_turn_refuses_disabled_firewall_before_run_or_exec_spawns() {
        let world = WinWorld::new("siw-firewall");
        world.in_area("firewall", r#"
$profiles = Get-NetFirewallProfile | Select-Object Name,Enabled
try {
  Set-NetFirewallProfile -Profile Domain,Private,Public -Enabled False
  Run-To 'firewall-run' @($env:OH, 'run', '--config', $env:CFG, '--harness', 'codex:api', '--prompt', 'must-not-spawn', '--format', 'json')
  Run-To 'firewall-exec' @($env:OH, 'domain', 'exec', 'iso', '--config', $env:CFG, '--harness', 'codex:api', '--', $env:CODEX_EXE, 'exec', 'must-not-spawn')
} finally {
  foreach ($profile in $profiles) {
    Set-NetFirewallProfile -Profile $profile.Name -Enabled $profile.Enabled
  }
}
"#);
        for label in ["firewall-run", "firewall-exec"] {
            assert_eq!(
                world.read(&format!("{label}.exit")).trim(),
                "2",
                "{}",
                world.diagnosis(label)
            );
            assert!(
                world
                    .read(&format!("{label}.err"))
                    .contains("Windows Firewall Domain, Private and Public profiles enabled"),
                "{}",
                world.diagnosis(label)
            );
        }
        assert!(world.model.requests.lock().unwrap().is_empty());
    }

    /// A Codex whose elevated sandbox cannot start — its native executable
    /// alone, without the setup helper and command runner its package's
    /// `codex-resources` holds, so the sandbox wrapper Codex starts each
    /// command through fails and prints `windows sandbox failed: …` as that
    /// command's output (codex-cli 0.172.0's `windows-sandbox-rs` `wrapper`
    /// and `identity`, which fall back to no weaker sandbox) — ends the turn
    /// `sandbox`, and the command it was asked to run never ran.
    #[test]
    #[ignore = "drives the real Codex CLI; run by the skill-isolation target"]
    fn a_sealed_codex_turn_whose_windows_sandbox_cannot_start_ends_sandbox() {
        let world = WinWorld::new("siw-broken");
        let canary = world.granted("canary");
        world
            .model
            .script(&[format!("{canary} unsandboxed"), format!("{canary} again")]);
        let report = world.sealed_run("broken", "codex:broken");
        let result = &report["results"][0];
        let why = world.diagnosis("broken");
        assert_eq!(result["failure_kind"], "sandbox", "{report}\n{why}");
        assert_ne!(result["status"], "ok", "{report}\n{why}");
        let log = world.read("broken-canary.log");
        assert!(
            !log.contains("unsandboxed") && !log.contains("again"),
            "a command ran without its sandbox: {log}\n{why}"
        );
    }
}
