//! The lean-session surface as a Rust dependent drives it: `RunRequest`'s
//! `auto_compact_tokens`, `tool_set`, `load_skills`, `load_mcp` and `images`,
//! and `compact_session` — completed, and cancelled through
//! `RunControls::cancel` mid-rewrite — against the mock harness standing in
//! for each harness's process.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Mutex;
#[cfg(unix)]
use std::time::{Duration, Instant};

use oneharness_core::domain::compact::CompactStatus;
use oneharness_core::domain::lean::{
    base64_encode, image_capacity, image_label, ImageRegion, PartPosition, Setting, ToolClass,
    IMAGE_PART_OVERLAP,
};
#[cfg(unix)]
use oneharness_core::io::cancel::CancelToken;
use oneharness_core::io::compact::{compact_session, CompactRequest};
use oneharness_core::io::run::{run, RunControls, RunRequest};
use oneharness_core::io::runner::ProcessSupervisor;
use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;

#[path = "common/library_fixture.rs"]
mod fixture;
use fixture::{bin_override, ProfileScratch};

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).expect("the mock recorded it")).unwrap()
}

/// A small real PNG at `path`.
fn png(path: &Path) {
    write_png(path, 4, 3);
}

#[test]
fn a_run_request_delivers_every_lean_setting_and_image_to_claude_code() {
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-claude").unwrap();
    let input = scratch.join("input.json");
    let env_file = scratch.join("env.json");
    let image = scratch.join("frame.png");
    png(&image);
    let input_env = format!("{}", input.display());
    let env_env = format!("{}", env_file.display());
    let req = RunRequest {
        harness: vec!["claude-code".to_string()],
        prompt: vec!["hi".to_string()],
        bin: vec![bin_override("claude-code")],
        env: vec![
            format!("MOCK_INPUT_FILE={input_env}"),
            format!("MOCK_ENV_FILE={env_env}"),
            profiles.as_str().to_string(),
        ],
        no_config: true,
        timeout: Some(60),
        auto_compact_tokens: std::num::NonZeroU64::new(200_000),
        tool_set: Some(vec![ToolClass::Shell, ToolClass::Read]),
        load_skills: Some(false),
        load_mcp: Some(false),
        images: vec![image.clone()],
        ..RunRequest::default()
    };
    let outcome = run(&req, RunControls::default()).expect("a valid request");
    assert_eq!(outcome.exit_code, 0, "{:?}", outcome.report.results[0]);

    let recorded = read_json(&input);
    let argv: Vec<&str> = recorded["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    let at = argv.iter().position(|a| *a == "--tools").unwrap();
    assert_eq!(&argv[at + 1..at + 3], ["Bash", "Read"]);
    assert!(argv.contains(&"--disable-slash-commands"));
    assert!(argv.contains(&"--strict-mcp-config"));
    let frame: Value = serde_json::from_str(recorded["stdin"].as_str().unwrap().trim()).unwrap();
    let content = &frame["message"]["content"];
    assert_eq!(
        content[0]["text"],
        image_label(image.to_str().unwrap(), None)
    );
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["source"]["media_type"], "image/png");
    assert_eq!(
        content[1]["source"]["data"],
        base64_encode(&std::fs::read(&image).unwrap()),
        "the file's own bytes, base64-encoded"
    );
    assert_eq!(content[2]["text"], "hi");
    let env = read_json(&env_file);
    assert_eq!(env["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "233000");
}

#[test]
fn a_run_request_delivers_codex_its_overrides_and_image_flag() {
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-codex").unwrap();
    let input = scratch.join("input.json");
    let image = scratch.join("frame.png");
    png(&image);
    let input_env = format!("{}", input.display());
    let req = RunRequest {
        harness: vec!["codex".to_string()],
        prompt: vec!["hi".to_string()],
        bin: vec![bin_override("codex")],
        env: vec![
            format!("MOCK_INPUT_FILE={input_env}"),
            profiles.as_str().to_string(),
        ],
        no_config: true,
        timeout: Some(60),
        auto_compact_tokens: std::num::NonZeroU64::new(50_000),
        load_skills: Some(false),
        images: vec![image.clone()],
        ..RunRequest::default()
    };
    let outcome = run(&req, RunControls::default()).expect("a valid request");
    assert_eq!(outcome.exit_code, 0, "{:?}", outcome.report.results[0]);
    let argv: Vec<String> = read_json(&input)["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect();
    let pair = |value: &str| argv.windows(2).any(|w| w[0] == "-c" && w[1] == value);
    assert!(pair("model_auto_compact_token_limit=50000"), "{argv:?}");
    assert!(pair("skills.include_instructions=false"), "{argv:?}");
    let absolute = std::path::absolute(&image).unwrap();
    assert!(
        argv.contains(&format!("--image={}", absolute.display())),
        "{argv:?}"
    );
    let applied = &outcome.report.results[0].diagnostics;
    assert!(
        applied.iter().all(|d| d.setting == Setting::Calls),
        "codex applied both settings: {applied:?}"
    );
}

/// `replace_system` and an image beside a schema, as a Rust dependent asks
/// for them: claude-code receives the system text on its replacing flag, the
/// image in its stream-json frame and the schema on `--json-schema`, and the
/// result carries the validated value from the stream's `result` event; a
/// harness with no replacing knob is refused for the same request.
#[test]
fn a_run_request_replaces_the_system_prompt_and_takes_an_image_beside_a_schema() {
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-replace").unwrap();
    let input = scratch.join("input.json");
    let image = scratch.join("frame.png");
    png(&image);
    let schema = scratch.join("schema.json");
    std::fs::write(
        &schema,
        r#"{"type":"object","properties":{"color":{"type":"string"}},"required":["color"],"additionalProperties":false}"#,
    )
    .unwrap();
    let stdout = [
        r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","name":"StructuredOutput","input":{"color":"red"}}],"usage":{"input_tokens":5,"output_tokens":2}}}"#,
        r#"{"type":"result","subtype":"success","result":"","structured_output":{"color":"red"}}"#,
    ]
    .join("\n");
    let req = RunRequest {
        harness: vec!["claude-code".to_string(), "goose".to_string()],
        run_mode: Some(oneharness_core::domain::fallback::RunMode::Parallel),
        prompt: vec!["what colour?".to_string()],
        system: Some("You are the print supervisor.".to_string()),
        replace_system: Some(true),
        schema: Some(schema.clone()),
        bin: vec![bin_override("claude-code"), bin_override("goose")],
        env: vec![
            format!("MOCK_INPUT_FILE={}", input.display()),
            format!("MOCK_STDOUT={stdout}"),
            profiles.as_str().to_string(),
        ],
        no_config: true,
        timeout: Some(60),
        images: vec![image.clone()],
        ..RunRequest::default()
    };
    let outcome = run(&req, RunControls::default()).expect("a valid request");
    let claude = &outcome.report.results[0];
    assert_eq!(claude.structured, Some(serde_json::json!({"color": "red"})));
    assert_eq!(claude.schema_valid, Some(true), "{claude:?}");
    assert_eq!(claude.schema_error, None);
    assert_eq!(claude.calls.as_ref().map(Vec::len), Some(1));
    let goose = &outcome.report.results[1];
    assert_eq!(
        goose.failure_kind,
        Some(oneharness_core::domain::signals::FailureKind::UnsupportedInput),
        "{goose:?}"
    );

    let recorded = read_json(&input);
    let argv: Vec<&str> = recorded["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert!(argv.contains(&"--system-prompt-file"), "{argv:?}");
    assert!(
        !argv.iter().any(|a| a.contains("append-system-prompt")),
        "{argv:?}"
    );
    assert!(argv.contains(&"--json-schema"), "{argv:?}");
    let frame: Value = serde_json::from_str(recorded["stdin"].as_str().unwrap().trim()).unwrap();
    assert_eq!(frame["message"]["content"][1]["type"], "image");
}

/// A session kept by a session-keeping mock of `id`, driven as a library.
struct Kept {
    dir: ScratchDir,
    id: &'static str,
}

impl Kept {
    fn new(id: &'static str, tag: &str) -> Self {
        let dir = ScratchDir::new(&format!("library-compact-{tag}")).unwrap();
        for sub in ["proj", "store", "home"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        Self { dir, id }
    }

    fn env(&self, profiles: &ProfileScratch) -> Vec<String> {
        let home = self.dir.join("home").display().to_string();
        let mut env = match self.id {
            "claude-code" => vec![
                format!("CLAUDE_CONFIG_DIR={home}"),
                "MOCK_CLAUDE_SESSIONS=1".to_string(),
            ],
            _ => vec![
                format!("CODEX_HOME={home}"),
                "MOCK_CODEX_SESSIONS=1".to_string(),
            ],
        };
        env.push(profiles.as_str().to_string());
        env
    }

    fn turn(&self, prompt: &str) -> (String, String) {
        let profiles = ProfileScratch::new();
        let req = RunRequest {
            harness: vec![self.id.to_string()],
            prompt: vec![prompt.to_string()],
            session: Some("watch".to_string()),
            session_dir: Some(self.dir.join("store")),
            cwd: Some(self.dir.join("proj")),
            bin: vec![bin_override(self.id)],
            env: self.env(&profiles),
            mode: Some(oneharness_core::domain::mode::PermissionMode::Bypass),
            no_config: true,
            timeout: Some(60),
            ..RunRequest::default()
        };
        let outcome = run(&req, RunControls::default()).expect("a valid turn");
        let result = &outcome.report.results[0];
        assert_eq!(outcome.exit_code, 0, "{result:?}");
        (
            result.text.clone().unwrap_or_default(),
            outcome
                .report
                .session
                .as_ref()
                .unwrap()
                .token
                .clone()
                .unwrap(),
        )
    }

    fn request(&self, profiles: &ProfileScratch, extra: &[String]) -> CompactRequest {
        let mut env = self.env(profiles);
        env.extend(extra.iter().cloned());
        CompactRequest {
            harness: Some(self.id.parse().unwrap()),
            session_dir: Some(self.dir.join("store")),
            cwd: Some(self.dir.join("proj")),
            env,
            bin: vec![bin_override(self.id)],
            no_config: true,
            timeout: Some(60),
            ..CompactRequest::new("watch".try_into().unwrap())
        }
    }

    /// Every file under the harness's own store and oneharness's, with bytes.
    #[cfg(unix)]
    fn stored(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![self.dir.join("home"), self.dir.join("store")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push((path.clone(), std::fs::read(path).unwrap()));
                }
            }
        }
        out.sort();
        out
    }
}

#[test]
fn compact_session_completes_on_claude_and_codex() {
    for id in ["claude-code", "codex"] {
        let kept = Kept::new(id, &format!("done-{id}"));
        kept.turn("alpha");
        let (_, original) = kept.turn("beta");
        let profiles = ProfileScratch::new();
        let outcome = compact_session(&kept.request(&profiles, &[]), RunControls::default(), None)
            .expect("a valid compaction");
        assert_eq!(
            outcome.status,
            CompactStatus::Completed,
            "{id}: {outcome:?}"
        );
        assert_ne!(outcome.token.as_deref(), Some(original.as_str()));
        if id == "claude-code" {
            assert_eq!(outcome.context_tokens_before, Some(6_809));
            assert_eq!(
                outcome.usage.input_tokens,
                Some(58_305),
                "the compaction's own usage"
            );
            assert_eq!(outcome.usage.output_tokens, Some(1_538));
            assert_eq!(outcome.usage.cache_write_tokens, Some(13_711));
            assert_eq!(outcome.usage.cost_usd, Some(0.008_313_375));
        }
        let (text, token) = kept.turn("gamma");
        assert_eq!(text, "context: [summary of: alpha, beta, gamma]", "{id}");
        assert_eq!(Some(token), outcome.token);
    }
}

/// Records what a caller's supervisor is handed: the command about to spawn
/// and the live child's pid.
#[derive(Default)]
struct Watcher {
    commands: Mutex<Vec<(String, Vec<String>)>>,
    pids: Mutex<Vec<u32>>,
}

impl ProcessSupervisor for Watcher {
    fn spawning(&self, command: &mut Command) {
        let program = command.get_program().to_string_lossy().into_owned();
        let args = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        self.commands.lock().unwrap().push((program, args));
    }

    fn spawned(&self, child: &Child) {
        self.pids.lock().unwrap().push(child.id());
    }
}

#[test]
fn a_callers_supervisor_is_handed_the_compaction_process() {
    for id in ["claude-code", "codex"] {
        let kept = Kept::new(id, &format!("supervised-{id}"));
        kept.turn("alpha");
        let profiles = ProfileScratch::new();
        let watcher = Watcher::default();
        let outcome = compact_session(
            &kept.request(&profiles, &[]),
            RunControls::default(),
            Some(&watcher),
        )
        .expect("a valid compaction");
        assert_eq!(
            outcome.status,
            CompactStatus::Completed,
            "{id}: {outcome:?}"
        );
        let commands = watcher.commands.lock().unwrap();
        assert_eq!(
            commands.len(),
            1,
            "{id}: one compaction process {commands:?}"
        );
        assert_eq!(Path::new(&commands[0].0), fixture::mock_bin(), "{id}");
        assert!(!commands[0].1.is_empty(), "{id}: the harness's own argv");
        let pids = watcher.pids.lock().unwrap();
        assert_eq!(pids.len(), 1, "{id}: the live child handed over");
        assert_ne!(pids[0], std::process::id(), "{id}");
    }
}

#[test]
fn compact_session_takes_its_binary_from_config_and_an_explicit_bin_over_it() {
    let kept = Kept::new("claude-code", "config-bin");
    kept.turn("alpha");
    let profiles = ProfileScratch::new();
    let write_config = |bin: &Path| {
        let path = kept.dir.join("oneharness.toml");
        let bin = bin.display().to_string().replace('\\', "/");
        std::fs::write(&path, format!("[harness.claude-code]\nbin = \"{bin}\"\n")).unwrap();
        path
    };
    let configured = |config: PathBuf, bin: Vec<String>| CompactRequest {
        config: vec![config],
        no_config: false,
        bin,
        ..kept.request(&profiles, &[])
    };

    // A configured binary that does not exist is the one tried.
    let missing = kept.dir.join("no-such-claude");
    let outcome = compact_session(
        &configured(write_config(&missing), Vec::new()),
        RunControls::default(),
        None,
    )
    .expect("a valid compaction");
    assert_eq!(outcome.status, CompactStatus::Failed, "{outcome:?}");
    assert!(
        outcome
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("no-such-claude"),
        "{outcome:?}"
    );

    // An explicit `bin` beats it.
    let outcome = compact_session(
        &configured(write_config(&missing), vec![bin_override("claude-code")]),
        RunControls::default(),
        None,
    )
    .expect("a valid compaction");
    assert_eq!(outcome.status, CompactStatus::Completed, "{outcome:?}");

    // A configured binary that exists runs the compaction.
    let outcome = compact_session(
        &configured(write_config(&fixture::mock_bin()), Vec::new()),
        RunControls::default(),
        None,
    )
    .expect("a valid compaction");
    assert_eq!(outcome.status, CompactStatus::Completed, "{outcome:?}");
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
#[test]
fn a_cancelled_compaction_ends_the_harness_and_leaves_the_session_as_it_was() {
    for id in ["claude-code", "codex"] {
        let kept = Kept::new(id, &format!("cancel-{id}"));
        kept.turn("alpha");
        let (_, original) = kept.turn("beta");
        let before = kept.stored();

        let begun = kept.dir.join("begun");
        let profiles = ProfileScratch::new();
        let req = kept.request(
            &profiles,
            &[format!("MOCK_COMPACT_BEGUN={}", begun.display())],
        );
        let cancel = CancelToken::new();
        let watcher = {
            let cancel = cancel.clone();
            let begun = begun.clone();
            std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(30);
                while !begun.is_file()
                    || std::fs::read_to_string(&begun)
                        .unwrap_or_default()
                        .is_empty()
                {
                    assert!(
                        Instant::now() < deadline,
                        "the compaction never began rewriting"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                cancel.cancel();
            })
        };
        let controls = RunControls {
            cancel,
            ..RunControls::default()
        };
        let outcome = compact_session(&req, controls, None).expect("a valid compaction");
        watcher.join().unwrap();
        assert_eq!(
            outcome.status,
            CompactStatus::Cancelled,
            "{id}: {outcome:?}"
        );
        assert_eq!(outcome.token.as_deref(), Some(original.as_str()));
        let pid: i32 = std::fs::read_to_string(&begun)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(!alive(pid), "{id}: the harness process {pid} was ended");

        // The session's stored files are byte for byte as before; only the
        // abandoned fork (a file the session never named) was added.
        let after = kept.stored();
        for (path, bytes) in &before {
            let now = after.iter().find(|(p, _)| p == path).map(|(_, b)| b);
            assert_eq!(now, Some(bytes), "{id}: {} unchanged", path.display());
        }
        let (text, token) = kept.turn("gamma");
        assert_eq!(
            text, "context: [alpha, beta, gamma]",
            "{id}: the original context"
        );
        assert_eq!(token, original);
    }
}

/// An image path that is missing, unreadable, not UTF-8 or not an image is refused as a
/// usage error before any harness starts: the request is an `Err`, and the
/// harness process never ran to record what it was handed.
#[test]
fn a_run_request_naming_an_unusable_image_spawns_nothing() {
    use oneharness_core::errors::OneharnessError;
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-bad-image").unwrap();
    let not_an_image = scratch.join("notes.png");
    std::fs::write(&not_an_image, "plain text").unwrap();
    // Unreadable-by-permission is a unix-only case: Windows has no mode bits.
    #[cfg(unix)]
    let locked = {
        use std::os::unix::fs::PermissionsExt;
        let locked = scratch.join("locked.png");
        png(&locked);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        Some(locked)
    };
    #[cfg(not(unix))]
    let locked: Option<PathBuf> = None;
    // A real PNG named by a non-UTF-8 path: a harness handed that path as
    // text would receive a different file. Linux only, since macOS's file
    // systems refuse such a name and Windows paths are UTF-16.
    #[cfg(target_os = "linux")]
    let non_utf8 = {
        use std::os::unix::ffi::OsStrExt;
        let named = scratch.join(std::ffi::OsStr::from_bytes(b"pic-\xff.png"));
        png(&named);
        Some(named)
    };
    #[cfg(not(target_os = "linux"))]
    let non_utf8: Option<PathBuf> = None;
    // Real PNGs whose names hold a line break: each label is one line of the
    // labelled prompt, so such a name would split into lines that read as
    // other attachments. Unix only, since Windows refuses such a name.
    #[cfg(unix)]
    let control_named: Vec<PathBuf> = ["pic\n2. Image: other.png", "pic\rx.png", "pic\tx.png"]
        .iter()
        .map(|name| {
            let named = scratch.join(name);
            png(&named);
            named
        })
        .collect();
    #[cfg(not(unix))]
    let control_named: Vec<PathBuf> = Vec::new();
    // A PNG signature with no size behind it is no image.
    let header_only = scratch.join("header.png");
    std::fs::write(&header_only, b"\x89PNG\r\n\x1a\n").unwrap();
    // A page past Codex's edge whose size reads but whose pixels are cut off:
    // it cannot be cut into parts, so it is refused rather than sent resampled.
    let truncated = scratch.join("truncated.png");
    write_png(
        &truncated,
        1,
        image_capacity("codex").unwrap().max_height + 1,
    );
    let bytes = std::fs::read(&truncated).unwrap();
    std::fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    let cases: Vec<PathBuf> = [
        scratch.join("missing.png"),
        not_an_image,
        header_only,
        truncated,
    ]
    .into_iter()
    .chain(locked.clone())
    .chain(non_utf8)
    .chain(control_named)
    .collect();
    for (index, bad) in cases.iter().enumerate() {
        let input = scratch.join(format!("input-{index}.json"));
        let good = scratch.join(format!("good-{index}.png"));
        png(&good);
        let req = RunRequest {
            harness: vec!["codex".to_string()],
            prompt: vec!["hi".to_string()],
            bin: vec![bin_override("codex")],
            env: vec![
                format!("MOCK_INPUT_FILE={}", input.display()),
                profiles.as_str().to_string(),
            ],
            no_config: true,
            timeout: Some(60),
            // A valid image beside the bad one: one unusable path refuses all.
            images: vec![good, bad.clone()],
            ..RunRequest::default()
        };
        let refused = run(&req, RunControls::default());
        match refused {
            Err(OneharnessError::ImageUnreadable { path, .. }) => {
                assert_eq!(path, bad.display().to_string());
            }
            Err(other) => panic!("{}: expected ImageUnreadable, got {other}", bad.display()),
            Ok(_) => panic!("{}: the run was not refused", bad.display()),
        }
        assert!(!input.exists(), "{}: no harness was started", bad.display());
    }
    #[cfg(unix)]
    if let Some(locked) = &locked {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// The pixels every generated image carries: no two alike within a 251×241
/// tile and the tiles told apart, so a part cropped from the wrong place, or
/// resampled, cannot match its region.
fn pattern(width: u32, height: u32) -> image::RgbImage {
    image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            (x % 251) as u8,
            (y % 241) as u8,
            ((x / 251 + (y / 241) * 7) % 256) as u8,
        ])
    })
}

/// A `width`×`height` PNG of [`pattern`] at `path`, returning its pixels.
fn write_png(path: &Path, width: u32, height: u32) -> image::RgbImage {
    use image::ImageEncoder;
    let pixels = pattern(width, height);
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut bytes,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    )
    .write_image(&pixels, width, height, image::ExtendedColorType::Rgb8)
    .unwrap();
    std::fs::write(path, bytes).unwrap();
    pixels
}

fn base64_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = ALPHABET.iter().position(|a| *a == c).expect("base64") as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// One image as the stand-in harness received it: its label and its bytes.
#[derive(Debug)]
struct Received {
    label: String,
    bytes: Vec<u8>,
}

/// What a stand-in harness was handed for its turn: each image with its
/// label, the prompt it read, and its argv.
struct Delivery {
    images: Vec<Received>,
    prompt: String,
    argv: Vec<String>,
}

/// Read what the mock recorded as `id`: Claude Code's labels and images
/// from its one stream-json frame, Codex's labels from the numbered lines
/// opening its prompt and its images from the files `--image=` named, copied
/// into `copies` while it ran.
fn delivered(id: &str, input: &Path, copies: &Path) -> Delivery {
    let recorded = read_json(input);
    let argv: Vec<String> = recorded["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect();
    let stdin = recorded["stdin"].as_str().unwrap();
    if id == "claude-code" {
        let frame: Value = serde_json::from_str(stdin.trim()).unwrap();
        let content = frame["message"]["content"].as_array().unwrap().clone();
        let (prompt, blocks) = content.split_last().unwrap();
        assert_eq!(
            blocks.len() % 2,
            0,
            "a label before every image: {blocks:?}"
        );
        let images = blocks
            .chunks(2)
            .map(|pair| {
                assert_eq!(pair[0]["type"], "text", "{pair:?}");
                assert_eq!(pair[1]["type"], "image", "{pair:?}");
                Received {
                    label: pair[0]["text"].as_str().unwrap().to_string(),
                    bytes: base64_decode(pair[1]["source"]["data"].as_str().unwrap()),
                }
            })
            .collect();
        return Delivery {
            images,
            prompt: prompt["text"].as_str().unwrap().to_string(),
            argv,
        };
    }
    let attached = argv.iter().filter(|a| a.starts_with("--image=")).count();
    let mut lines = stdin.lines();
    let images = (0..attached)
        .map(|index| {
            let line = lines.next().expect("a label line per image");
            let label = line
                .strip_prefix(&format!("{}. ", index + 1))
                .unwrap_or_else(|| panic!("line {} numbers image {}: {line}", index, index + 1));
            Received {
                label: label.to_string(),
                bytes: std::fs::read(copies.join(format!("{index}.bin"))).unwrap(),
            }
        })
        .collect();
    if attached > 0 {
        assert_eq!(lines.next(), Some(""), "a blank line ends the labels");
    }
    Delivery {
        images,
        prompt: lines.collect::<Vec<_>>().join("\n"),
        argv,
    }
}

/// `images` run through the library on a stand-in `id`, and what it received.
fn deliver_through_library(id: &str, images: Vec<PathBuf>, scratch: &ScratchDir) -> Delivery {
    let profiles = ProfileScratch::new();
    let input = scratch.join(format!("{id}-input.json"));
    let copies = scratch.join(format!("{id}-copies"));
    std::fs::create_dir_all(&copies).unwrap();
    let req = RunRequest {
        harness: vec![id.to_string()],
        prompt: vec!["name every file".to_string()],
        bin: vec![bin_override(id)],
        env: vec![
            format!("MOCK_INPUT_FILE={}", input.display()),
            format!("MOCK_IMAGE_COPY_DIR={}", copies.display()),
            profiles.as_str().to_string(),
        ],
        no_config: true,
        timeout: Some(120),
        images,
        ..RunRequest::default()
    };
    let outcome = run(&req, RunControls::default()).expect("a valid request");
    assert_eq!(outcome.exit_code, 0, "{:?}", outcome.report.results[0]);
    delivered(id, &input, &copies)
}

/// The region a part's label states, read back out of it.
fn labelled_region(label: &str) -> (ImageRegion, u32, u32) {
    let spec = label
        .rsplit_once(": x ")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("no region in {label}"));
    let numbers: Vec<u32> = spec
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty())
        .map(|n| n.parse().unwrap())
        .collect();
    let [x0, x1, y0, y1, width, height] = numbers[..] else {
        panic!("a region and a size in {label}");
    };
    (ImageRegion { x0, x1, y0, y1 }, width, height)
}

/// `received` is `original` (named `named`) cut for harness `id`: every part
/// labelled with its region, within each of the harness's declared limits,
/// exactly that region's pixels, overlapping each neighbour by the declared
/// overlap, in reading order, and together covering every pixel.
fn assert_cut(
    id: &str,
    named: &str,
    original: &image::RgbImage,
    received: &[Received],
) -> (usize, usize) {
    let cap = image_capacity(id).expect("a measured capacity");
    let (width, height) = original.dimensions();
    let count = received.len();
    assert!(count > 1, "{id}: {named} {width}x{height} was not cut");
    // Per pixel row, the column spans the parts put over it.
    let mut covered: Vec<Vec<(u32, u32)>> = vec![Vec::new(); height as usize];
    let mut rows: Vec<Vec<ImageRegion>> = Vec::new();
    for (index, part) in received.iter().enumerate() {
        let (region, w, h) = labelled_region(&part.label);
        assert_eq!((w, h), (width, height), "{}", part.label);
        let position = PartPosition {
            index: index + 1,
            count,
            region,
            width,
            height,
        };
        assert_eq!(part.label, image_label(named, Some(&position)));
        let pixels = image::load_from_memory_with_format(&part.bytes, image::ImageFormat::Png)
            .expect("a PNG part")
            .to_rgb8();
        assert_eq!(
            pixels.dimensions(),
            (region.width(), region.height()),
            "{}: full resolution, never resampled",
            part.label
        );
        assert!(region.width() <= cap.max_width, "{}", part.label);
        assert!(region.height() <= cap.max_height, "{}", part.label);
        assert!(
            u64::from(region.width()) * u64::from(region.height()) <= cap.max_area,
            "{}",
            part.label
        );
        let expected = image::imageops::crop_imm(
            original,
            region.x0,
            region.y0,
            region.width(),
            region.height(),
        )
        .to_image();
        assert!(
            pixels.as_raw() == expected.as_raw(),
            "{}: its pixels are that region of the original",
            part.label
        );
        for spans in &mut covered[region.y0 as usize..region.y1 as usize] {
            spans.push((region.x0, region.x1));
        }
        match rows.last_mut() {
            Some(row) if row[0].y0 == region.y0 => row.push(region),
            _ => rows.push(vec![region]),
        }
    }
    for (y, spans) in covered.iter_mut().enumerate() {
        spans.sort_unstable();
        let reached = spans
            .iter()
            .try_fold(0, |end, &(x0, x1)| (x0 <= end).then_some(end.max(x1)));
        assert_eq!(
            reached,
            Some(width),
            "{id}: {named}: every pixel of row {y} is in a part"
        );
    }
    assert_eq!(rows[0][0].y0, 0);
    assert_eq!(rows.last().unwrap()[0].y1, height);
    for pair in rows.windows(2) {
        assert_eq!(
            pair[0][0].y1 - pair[1][0].y0,
            IMAGE_PART_OVERLAP,
            "{id}: rows overlap by the declared overlap"
        );
    }
    for row in &rows {
        assert_eq!(row.len(), rows[0].len(), "{id}: a grid, in reading order");
        assert_eq!((row[0].x0, row.last().unwrap().x1), (0, width));
        for pair in row.windows(2) {
            assert_eq!(pair[0].y0, pair[1].y0);
            assert_eq!(
                pair[0].x1 - pair[1].x0,
                IMAGE_PART_OVERLAP,
                "{id}: columns overlap by the declared overlap"
            );
        }
    }
    (rows[0].len(), rows.len())
}

/// Each image reaches Claude Code labelled with `image_label` of its path, the
/// label a text block immediately before its image block in the one
/// stream-json message, and Codex (`exec --image`) with every label opening
/// its prompt, one numbered line per image in attachment order. Both in the
/// order named, a path named twice delivered once at its first position.
#[test]
fn a_run_request_labels_each_image_in_the_order_named_and_delivers_a_repeat_once() {
    let scratch = ScratchDir::new("library-lean-labels").unwrap();
    let [a, b, c] = ["alpha.png", "beta.png", "gamma.png"].map(|name| scratch.join(name));
    for (i, path) in [&a, &b, &c].into_iter().enumerate() {
        write_png(path, 8 + i as u32, 6);
    }
    let named = vec![b.clone(), a.clone(), b.clone(), c.clone()];
    let unique = [&b, &a, &c];
    for id in ["claude-code", "codex"] {
        let got = deliver_through_library(id, named.clone(), &scratch);
        let labels: Vec<&str> = got.images.iter().map(|r| r.label.as_str()).collect();
        let expected: Vec<String> = unique
            .iter()
            .map(|p| image_label(p.to_str().unwrap(), None))
            .collect();
        assert_eq!(labels, expected, "{id}");
        for (received, path) in got.images.iter().zip(unique) {
            assert_eq!(
                received.bytes,
                std::fs::read(path).unwrap(),
                "{id}: whole and unchanged"
            );
        }
        assert_eq!(got.prompt, "name every file", "{id}");
        if id == "codex" {
            let images: Vec<&String> = got
                .argv
                .iter()
                .filter(|a| a.starts_with("--image="))
                .collect();
            let expected: Vec<String> = unique
                .iter()
                .map(|p| format!("--image={}", std::path::absolute(p).unwrap().display()))
                .collect();
            assert_eq!(
                images,
                expected.iter().collect::<Vec<_>>(),
                "the files themselves"
            );
        }
    }
}

/// The same journey through the `oneharness run --image` CLI, the stand-in
/// harnesses named by `ONEHARNESS_BIN_<ID>`: each label quotes the path
/// exactly as it was typed, relative spellings included.
#[test]
fn the_cli_labels_each_image_with_the_path_as_typed_in_order_and_once() {
    let scratch = ScratchDir::new("cli-lean-labels").unwrap();
    write_png(&scratch.join("one.png"), 5, 5);
    std::fs::create_dir_all(scratch.join("shots")).unwrap();
    write_png(&scratch.join("shots").join("two.png"), 7, 3);
    // Three spellings of one file and two of another: each is delivered once,
    // under the spelling it was first named by.
    let typed = [
        "./shots/two.png",
        "one.png",
        "shots/two.png",
        "./one.png",
        "./shots/two.png",
    ];
    let unique = ["./shots/two.png", "one.png"];
    for (id, key) in [
        ("claude-code", "ONEHARNESS_BIN_CLAUDE_CODE"),
        ("codex", "ONEHARNESS_BIN_CODEX"),
    ] {
        let profiles = ProfileScratch::new();
        let input = scratch.join(format!("{id}-cli-input.json"));
        let copies = scratch.join(format!("{id}-cli-copies"));
        std::fs::create_dir_all(&copies).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_oneharness"));
        command
            .current_dir(&scratch)
            .env("ONEHARNESS_NO_CONFIG", "1")
            .env(key, fixture::mock_bin())
            .args(["run", "--harness", id, "--prompt", "name every file"])
            .args(["--timeout", "60"])
            .arg("--env")
            .arg(format!("MOCK_INPUT_FILE={}", input.display()))
            .arg("--env")
            .arg(format!("MOCK_IMAGE_COPY_DIR={}", copies.display()))
            .arg("--env")
            .arg(profiles.as_str());
        for path in typed {
            command.args(["--image", path]);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{id}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got = delivered(id, &input, &copies);
        let labels: Vec<&str> = got.images.iter().map(|r| r.label.as_str()).collect();
        let expected: Vec<String> = unique.iter().map(|p| image_label(p, None)).collect();
        assert_eq!(labels, expected, "{id}");
        for (received, path) in got.images.iter().zip(unique) {
            assert_eq!(
                received.bytes,
                std::fs::read(scratch.join(path)).unwrap(),
                "{id}"
            );
        }
    }
}

/// For each harness, a tall page past its declared edge, a wide strip past
/// it and a square within both edges but past its declared area each arrive
/// as full-resolution parts (`assert_cut`); an image within every limit
/// arrives byte-identical and uncut.
#[test]
fn an_image_over_a_harness_s_limits_arrives_cut_into_full_resolution_labelled_parts() {
    let scratch = ScratchDir::new("library-lean-cut").unwrap();
    for id in ["claude-code", "codex"] {
        let cap = image_capacity(id).unwrap();
        // The largest square within the area, plus a pixel or two: inside both
        // edges, over the area.
        let side = (cap.max_area as f64).sqrt() as u32 + 2;
        assert!(side < cap.max_width && side < cap.max_height);
        let mut shapes = vec![
            ("tall", 64, cap.max_height * 2 + 100),
            ("wide", cap.max_width * 2 + 100, 64),
            ("square", side, side),
            ("small", 40, 30),
        ];
        if id == "claude-code" {
            // Past both edges: a grid of columns and rows. Codex cuts by the
            // same rule, whose smallest grid would be some 20 Mpx to generate.
            shapes.push(("grid", cap.max_width + 100, cap.max_height + 100));
        }
        let mut originals = Vec::new();
        for (name, width, height) in shapes {
            let path = scratch.join(format!("{id}-{name}.png"));
            originals.push((path.clone(), write_png(&path, width, height)));
        }
        let got = deliver_through_library(
            id,
            originals.iter().map(|(p, _)| p.clone()).collect(),
            &scratch,
        );
        let mut received = got.images.iter();
        for (path, original) in &originals {
            let named = path.to_str().unwrap();
            let (width, height) = original.dimensions();
            let fits = image_capacity(id).is_some_and(|c| {
                width <= c.max_width
                    && height <= c.max_height
                    && u64::from(width) * u64::from(height) <= c.max_area
            });
            if fits {
                let whole = received.next().unwrap();
                assert_eq!(whole.label, image_label(named, None), "{id}");
                assert_eq!(whole.bytes, std::fs::read(path).unwrap(), "{id}: uncut");
                continue;
            }
            let prefix = format!("Image: {named} (part ");
            let parts: Vec<Received> = std::iter::from_fn(|| {
                received
                    .clone()
                    .next()
                    .filter(|r| r.label.starts_with(&prefix))?;
                received.next().map(|r| Received {
                    label: r.label.clone(),
                    bytes: r.bytes.clone(),
                })
            })
            .collect();
            let (columns, rows) = assert_cut(id, named, original, &parts);
            if named.ends_with("-grid.png") {
                assert!(columns > 1 && rows > 1, "{id}: several columns and rows");
            }
        }
        assert!(received.next().is_none(), "{id}: nothing else was attached");
    }
}

/// `count` distinct images, each one pixel wide and one past `id`'s declared
/// height limit, so each is cut into exactly two parts for it.
fn two_part_images(scratch: &ScratchDir, id: &str, count: usize) -> Vec<PathBuf> {
    let height = image_capacity(id).unwrap().max_height + 1;
    (0..count)
        .map(|i| {
            let path = scratch.join(format!("{id}-strip-{i}.png"));
            write_png(&path, 1, height);
            path
        })
        .collect()
}

/// A run whose images, counted after cutting, exceed Claude Code's declared
/// per-turn count is refused there like a harness without image input and
/// falls through to Codex, which carries every one of them.
#[test]
fn a_run_whose_parts_exceed_a_harness_s_count_falls_through_to_the_next() {
    use oneharness_core::domain::signals::FailureKind;
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-count").unwrap();
    let cap = image_capacity("claude-code").unwrap().per_turn.cap();
    let images = two_part_images(&scratch, "claude-code", cap / 2 + 1);
    let input = scratch.join("input.json");
    let req = RunRequest {
        harness: vec!["claude-code".to_string(), "codex".to_string()],
        prompt: vec!["hi".to_string()],
        bin: vec![bin_override("claude-code"), bin_override("codex")],
        env: vec![
            format!("MOCK_INPUT_FILE={}", input.display()),
            profiles.as_str().to_string(),
        ],
        no_config: true,
        timeout: Some(120),
        images: images.clone(),
        ..RunRequest::default()
    };
    let outcome = run(&req, RunControls::default()).expect("a valid request");
    let claude = &outcome.report.results[0];
    assert_eq!(
        claude.failure_kind,
        Some(FailureKind::UnsupportedInput),
        "{claude:?}"
    );
    assert_eq!(
        claude.status,
        oneharness_core::domain::report::Status::Skipped
    );
    assert!(claude.available, "refused for the request, not missing");
    assert_eq!(
        claude.failure_kind_source.as_deref(),
        Some("request:images")
    );
    assert_eq!(claude.exit_code, None, "never started");
    let error = claude.error.as_deref().unwrap();
    let count = (cap / 2 + 1) * 2;
    assert!(
        error.contains(&format!("at most {cap} images"))
            && error.contains(&format!("make {count}")),
        "{error}"
    );
    let codex = &outcome.report.results[1];
    assert_eq!(codex.exit_code, Some(0), "{codex:?}");
    assert_eq!(outcome.exit_code, 0);
    let argv = read_json(&input)["argv"].clone();
    let attached = argv
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a.as_str().unwrap().starts_with("--image="))
        .count();
    assert_eq!(
        attached,
        images.len(),
        "codex carried every image, none dropped"
    );
}

/// A run whose images every harness of its chain refuses for their count
/// fails with the typed error naming each count and cap, and spawns nothing:
/// one image more than Codex's declared count, the larger, each within every
/// limit so each counts once.
#[test]
fn a_run_whose_images_no_harness_carries_fails_naming_the_count_and_spawns_nothing() {
    use oneharness_core::domain::lean::ImageCountRefusal;
    use oneharness_core::errors::OneharnessError;
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-count-none").unwrap();
    let codex_cap = image_capacity("codex").unwrap().per_turn.cap();
    let claude_cap = image_capacity("claude-code").unwrap().per_turn.cap();
    let images: Vec<PathBuf> = (0..=codex_cap)
        .map(|i| {
            let path = scratch.join(format!("dot-{i}.png"));
            write_png(&path, 1, 1);
            path
        })
        .collect();
    let input = scratch.join("input.json");
    let req = RunRequest {
        harness: vec!["claude-code".to_string(), "codex".to_string()],
        prompt: vec!["hi".to_string()],
        bin: vec![bin_override("claude-code"), bin_override("codex")],
        env: vec![
            format!("MOCK_INPUT_FILE={}", input.display()),
            profiles.as_str().to_string(),
        ],
        no_config: true,
        timeout: Some(60),
        images,
        ..RunRequest::default()
    };
    match run(&req, RunControls::default()) {
        Err(OneharnessError::ImageCountExceeded { refusals }) => assert_eq!(
            refusals,
            vec![
                ImageCountRefusal {
                    harness: "claude-code".parse().unwrap(),
                    count: codex_cap + 1,
                    cap: claude_cap,
                },
                ImageCountRefusal {
                    harness: "codex".parse().unwrap(),
                    count: codex_cap + 1,
                    cap: codex_cap,
                },
            ]
        ),
        Err(other) => panic!("expected ImageCountExceeded, got {other}"),
        Ok(outcome) => panic!("the run was not refused: {:?}", outcome.report.results),
    }
    assert!(!input.exists(), "no harness was started");
}

/// A PNG of a few dozen bytes whose header declares a `width`×`height` image:
/// its size reads, though it holds no pixels.
fn write_png_header_alone(path: &Path, width: u32, height: u32) {
    let mut header = b"IHDR".to_vec();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 0, 0, 0, 0]); // 8-bit greyscale, not interlaced
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0d".to_vec();
    let crc = !header.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| {
            (c >> 1) ^ (0xedb8_8320 * (c & 1))
        })
    });
    bytes.extend(&header);
    bytes.extend(crc.to_be_bytes());
    // An empty IDAT, where a decoder stops reading the header.
    bytes.extend(b"\0\0\0\0IDAT\x35\xaf\x06\x1e");
    std::fs::write(path, bytes).unwrap();
}

/// A tiny file whose header declares an enormous size, one that would make
/// billions of parts, is refused for its count, never listed part by part into
/// the caller's memory.
#[test]
fn a_tiny_file_declaring_an_enormous_size_is_refused_for_its_count() {
    use oneharness_core::errors::OneharnessError;
    use oneharness_core::io::lean::images_fitting;
    let scratch = ScratchDir::new("library-lean-enormous").unwrap();
    let image = scratch.join("enormous.png");
    // The tallest a PNG can state, no wider than a decoder's row limit allows.
    write_png_header_alone(&image, 1 << 24, i32::MAX as u32);
    let chain = ["claude-code", "codex"];
    assert_eq!(images_fitting(&chain, &[&image]).unwrap(), 0);
    let input = scratch.join("input.json");
    let req = RunRequest {
        harness: chain.map(str::to_string).to_vec(),
        prompt: vec!["hi".to_string()],
        bin: chain.map(bin_override).to_vec(),
        env: vec![format!("MOCK_INPUT_FILE={}", input.display())],
        no_config: true,
        images: vec![image],
        ..RunRequest::default()
    };
    match run(&req, RunControls::default()) {
        Err(OneharnessError::ImageCountExceeded { refusals }) => {
            assert_eq!(refusals.len(), chain.len());
            assert!(refusals.iter().all(|r| r.count > r.cap), "{refusals:?}");
        }
        Err(other) => panic!("expected ImageCountExceeded, got {other}"),
        Ok(outcome) => panic!("the run was not refused: {:?}", outcome.report.results),
    }
    assert!(!input.exists(), "no harness was started");
}

/// `images_fitting` over a chain of Claude Code and Codex (and Goose, which
/// takes no images and so bounds nothing) answers the longest leading run of
/// images every image-capable harness carries, each cut image counted as its
/// parts: Claude Code's, the smaller cap.
#[test]
fn images_fitting_answers_the_longest_prefix_every_image_capable_harness_carries() {
    use oneharness_core::io::lean::images_fitting;
    let scratch = ScratchDir::new("library-lean-fitting").unwrap();
    let cap = image_capacity("claude-code").unwrap().per_turn.cap();
    let mut images = two_part_images(&scratch, "claude-code", cap / 2 + 3);
    // A repeat is delivered once, so it costs nothing where it falls.
    images.insert(1, images[0].clone());
    // An input adding a label item before each image would leave Codex's
    // content array room for fewer; oneharness's own `exec` input adds none.
    let codex = image_capacity("codex").unwrap().per_turn;
    assert!(codex.cap_with_label_items() < codex.cap());
    let claude = image_capacity("claude-code").unwrap().per_turn;
    assert_eq!(
        claude.cap_with_label_items(),
        claude.cap(),
        "a count of images alone"
    );
    let chain = ["claude-code:alternate", "codex", "goose"];
    assert_eq!(
        images_fitting(&chain, &images).unwrap(),
        cap / 2 + 1,
        "the repeat plus every two-part image within Claude Code's cap"
    );
    assert_eq!(images_fitting(&["codex"], &images).unwrap(), images.len());
    assert_eq!(images_fitting(&["goose"], &images).unwrap(), images.len());
    assert!(images_fitting(&["no-such-harness"], &images).is_err());
    // An image it has to read to count is refused when it cannot be; one past
    // the first that does not fit is never read.
    let missing = scratch.join("missing.png");
    let mut unreadable_inside = images.clone();
    unreadable_inside.insert(2, missing.clone());
    assert!(matches!(
        images_fitting(&chain, &unreadable_inside),
        Err(oneharness_core::errors::OneharnessError::ImageUnreadable { .. })
    ));
    let mut unreadable_after = images.clone();
    unreadable_after.push(missing);
    assert_eq!(
        images_fitting(&chain, &unreadable_after).unwrap(),
        cap / 2 + 1
    );
}

/// `--print-command` writes no part: each part a path-taking harness would
/// read is shown as a placeholder, in order, labelled in the prompt as a run
/// would deliver it.
#[test]
fn a_dry_run_names_each_cut_part_by_a_placeholder() {
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-dry-cut").unwrap();
    let tall = scratch.join("tall.png");
    write_png(&tall, 1, image_capacity("codex").unwrap().max_height + 1);
    let req = RunRequest {
        harness: vec!["codex".to_string()],
        prompt: vec!["hi".to_string()],
        bin: vec![bin_override("codex")],
        env: vec![profiles.as_str().to_string()],
        no_config: true,
        print_command: true,
        images: vec![tall],
        ..RunRequest::default()
    };
    let outcome = run(&req, RunControls::default()).expect("a valid request");
    let command = &outcome.report.results[0].command;
    let images: Vec<&str> = command
        .iter()
        .filter(|a| a.starts_with("--image="))
        .map(String::as_str)
        .collect();
    assert_eq!(
        images,
        [
            "--image=<private-image-part-0>",
            "--image=<private-image-part-1>"
        ],
        "{command:?}"
    );
}

/// A JPEG, GIF or WebP over Claude Code's edge is cut from its decoded pixels
/// into lossless PNG parts, each exactly its region of what that file decodes
/// to.
#[test]
fn an_oversized_jpeg_gif_or_webp_arrives_as_lossless_png_parts_of_its_pixels() {
    let scratch = ScratchDir::new("library-lean-cut-formats").unwrap();
    let height = image_capacity("claude-code").unwrap().max_height + 300;
    let pixels = pattern(48, height);
    let mut originals = Vec::new();
    for (name, format) in [
        ("page.jpg", image::ImageFormat::Jpeg),
        ("page.gif", image::ImageFormat::Gif),
        ("page.webp", image::ImageFormat::WebP),
    ] {
        let path = scratch.join(name);
        let mut bytes = Vec::new();
        let source = if format == image::ImageFormat::WebP {
            image::DynamicImage::ImageRgba8(
                image::DynamicImage::ImageRgb8(pixels.clone()).to_rgba8(),
            )
        } else {
            image::DynamicImage::ImageRgb8(pixels.clone())
        };
        source
            .write_to(&mut std::io::Cursor::new(&mut bytes), format)
            .unwrap();
        std::fs::write(&path, &bytes).unwrap();
        // What the file decodes to, not what was encoded: a JPEG is lossy.
        let decoded = image::load_from_memory_with_format(&bytes, format)
            .unwrap()
            .to_rgb8();
        originals.push((path, decoded));
    }
    let got = deliver_through_library(
        "claude-code",
        originals.iter().map(|(p, _)| p.clone()).collect(),
        &scratch,
    );
    let mut received = got.images.into_iter().peekable();
    for (path, decoded) in &originals {
        let named = path.to_str().unwrap();
        let prefix = format!("Image: {named} (part ");
        let mut parts = Vec::new();
        while received
            .peek()
            .is_some_and(|r| r.label.starts_with(&prefix))
        {
            parts.push(received.next().unwrap());
        }
        assert_cut("claude-code", named, decoded, &parts);
    }
    assert!(received.next().is_none());
}

/// Through the CLI, a run whose images its one harness cannot carry exits 2
/// before starting it, its diagnostic on stderr naming the count and the cap,
/// and nothing on stdout.
#[test]
fn the_cli_refuses_more_images_than_its_harness_carries_with_exit_2() {
    let scratch = ScratchDir::new("cli-lean-count").unwrap();
    let cap = image_capacity("claude-code").unwrap().per_turn.cap();
    let profiles = ProfileScratch::new();
    let input = scratch.join("input.json");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oneharness"));
    command
        .current_dir(&scratch)
        .env("ONEHARNESS_NO_CONFIG", "1")
        .env("ONEHARNESS_BIN_CLAUDE_CODE", fixture::mock_bin())
        .args(["run", "--harness", "claude-code", "--prompt", "hi"])
        .arg("--env")
        .arg(format!("MOCK_INPUT_FILE={}", input.display()))
        .arg("--env")
        .arg(profiles.as_str());
    for i in 0..=cap {
        let name = format!("dot-{i}.png");
        write_png(&scratch.join(&name), 1, 1);
        command.args(["--image", &name]);
    }
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty(), "no report on a usage error");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let named = format!(
        "`claude-code` carries at most {cap} images in one turn, and this run's images make {} once cut",
        cap + 1
    );
    assert!(stderr.contains(&named), "{stderr}");
    assert!(!input.exists(), "no harness was started");
}

/// The stand-in's own copy of an image fails loudly rather than letting a test
/// read a delivery that never happened.
#[test]
fn the_stand_in_fails_when_it_cannot_copy_an_image_it_was_handed() {
    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-lean-copy-fails").unwrap();
    let image = scratch.join("frame.png");
    png(&image);
    let missing = scratch.join("no-such-dir");
    let req = RunRequest {
        harness: vec!["codex".to_string()],
        prompt: vec!["hi".to_string()],
        bin: vec![bin_override("codex")],
        env: vec![
            format!("MOCK_IMAGE_COPY_DIR={}", missing.display()),
            profiles.as_str().to_string(),
        ],
        no_config: true,
        timeout: Some(60),
        images: vec![image],
        ..RunRequest::default()
    };
    let outcome = run(&req, RunControls::default()).expect("a valid request");
    let result = &outcome.report.results[0];
    assert_eq!(result.exit_code, Some(2), "{result:?}");
    assert!(
        result.stderr.contains("MOCK_IMAGE_COPY_DIR could not copy"),
        "{}",
        result.stderr
    );
}
