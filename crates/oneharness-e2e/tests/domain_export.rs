//! Domain journeys for `oneharness domain export`: the real CLI over a real
//! domain root, with the domain's checks as real fixture scripts that count
//! their own runs, so a cached pass is seen as a check that did not run.

use oneharness_core::domain::config::DomainDeclaration;
use oneharness_core::io::confidentiality::Domain;
use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// One journey's domain: its root and key, a config the checks are declared
/// in, and the fixture scripts those checks run.
struct World {
    dir: ScratchDir,
}

impl World {
    fn new(tag: &str) -> World {
        let world = World {
            dir: ScratchDir::new(&format!("domain-export-{tag}")).unwrap(),
        };
        world.declare("");
        let initialized = world
            .cli()
            .args(["domain", "init", "priv", "--json", "--config"])
            .arg(world.config())
            .output()
            .unwrap();
        assert!(initialized.status.success(), "{initialized:?}");
        world
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn config(&self) -> PathBuf {
        self.path("oneharness.toml")
    }

    fn root(&self) -> PathBuf {
        self.path("root")
    }

    /// Declare the domain with `export` as its export tables.
    fn declare(&self, export: &str) {
        std::fs::write(
            self.config(),
            format!(
                "[domains.priv]\nroot = '{}'\nkey = {{ file = '{}' }}\n{export}",
                self.root().display(),
                self.path("key").display()
            ),
        )
        .unwrap();
    }

    fn cli(&self) -> Command {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                command.env_remove(key);
            }
        }
        command.current_dir(&*self.dir);
        command
    }

    /// An executable fixture check: it appends a line to its own counter,
    /// then runs `body` with the request on stdin in `$input`.
    fn check(&self, name: &str, body: &str) -> PathBuf {
        oneharness_e2e::sh_fixture(
            &self.path(name),
            &format!(
                "input=$(cat)\necho run >> '{}'\n{body}",
                self.path(&format!("{name}.count")).display()
            ),
        )
    }

    /// A fixture check that counts its run, then ends without answering: by
    /// `SIGKILL` on Unix, and on Windows (which has no signals, and where
    /// Cygwin's emulated one reaches a native parent as an ordinary exit
    /// code) by ending its process with `STATUS_CONTROL_C_EXIT`, the status
    /// Windows gives a console process an interrupt ends.
    fn killed_check(&self, name: &str) -> PathBuf {
        if cfg!(windows) {
            self.cmd_check(name, -1_073_741_510)
        } else {
            self.check(name, "kill -KILL $$")
        }
    }

    /// A native Windows fixture check: it counts its run, then ends its
    /// process with `status`, which no shell in between can narrow.
    fn cmd_check(&self, name: &str, status: i32) -> PathBuf {
        let path = self.path(&format!("{name}.cmd"));
        std::fs::write(
            &path,
            format!(
                "@ECHO off\r\nECHO run>> \"{}\"\r\nEXIT {status}\r\n",
                self.path(&format!("{name}.count")).display()
            ),
        )
        .unwrap();
        path
    }

    /// How many times the fixture check `name` has run.
    fn runs(&self, name: &str) -> usize {
        std::fs::read_to_string(self.path(&format!("{name}.count")))
            .map_or(0, |text| text.lines().count())
    }

    fn export_with(&self, kind: &str, input: &Value, extra: &[&str]) -> Output {
        let file = self.path("input.json");
        std::fs::write(&file, input.to_string()).unwrap();
        self.cli()
            .args(["domain", "export", "--domain", "priv", "--kind", kind])
            .arg("--input")
            .arg(&file)
            .arg("--config")
            .arg(self.config())
            .args(extra)
            .output()
            .unwrap()
    }

    /// The exit code and JSON verdict of exporting `content` as `kind`.
    fn export(&self, kind: &str, content: &Value, history_ids: &[&str]) -> (i32, Value) {
        let output = self.export_with(
            kind,
            &json!({"content": content, "history_ids": history_ids}),
            &["--json"],
        );
        let verdict = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("no verdict ({error}): {output:?}"));
        (output.status.code().unwrap(), verdict)
    }

    /// The passes the domain store holds cached.
    fn cached(&self) -> usize {
        std::fs::read_dir(self.root().join("history/export-cache")).map_or(0, Iterator::count)
    }

    /// Every export record the domain holds, oldest first, read with its key
    /// as a cleared person's library call reads them.
    fn records(&self) -> Vec<Value> {
        let store = self.domain().store().unwrap();
        let mut ids: Vec<String> = std::fs::read_dir(self.root().join("history/export"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        ids.sort();
        ids.iter()
            .map(|id| {
                let reference = format!("priv:export/{id}").parse().unwrap();
                serde_json::from_slice(&store.get(&reference, "export-journey").unwrap()).unwrap()
            })
            .collect()
    }

    /// The domain as the library opens it, to write the sealed sessions a
    /// journey's `history_ids` name.
    fn domain(&self) -> Domain {
        let declaration: DomainDeclaration = toml::from_str(&format!(
            "root = '{}'\nkey = {{ file = '{}' }}",
            self.root().display(),
            self.path("key").display()
        ))
        .unwrap();
        Domain::new("priv".into(), declaration).unwrap()
    }

    fn seal(&self, id: &str, content: &str) {
        self.domain()
            .store()
            .unwrap()
            .put("history", id, format!("{content}\n").as_bytes())
            .unwrap();
    }

    /// A cacheable check that reads each session `history_ids` names through
    /// `oneharness history show --domain` and fails when the content's
    /// `value` appears in one.
    fn session_check(&self) -> PathBuf {
        self.check(
            "sessions",
            &format!(
                r#"value=$(printf %s "$input" | sed -n 's/.*"content":{{"value":"\([^"]*\)".*/\1/p')
ids=$(printf %s "$input" | sed -n 's/.*"history_ids":\[\([^]]*\)\].*/\1/p' | tr -d '"' | tr ',' ' ')
for id in $ids; do
  session=$('{}' history show --domain priv "$id" --config '{}') || exit 2
  case "$session" in *"$value"*) exit 1;; esac
done"#,
                binary("oneharness").display(),
                self.config().display()
            ),
        )
    }
}

fn table(kind: &str, name: &str, command: &Path, rest: &str) -> String {
    format!(
        "[[domains.priv.export.{kind}]]\nname = '{name}'\ncommand = ['{}']\n{rest}\n",
        command.display()
    )
}

/// Make `path` unreadable to this process, which a superuser's cannot be.
fn unreadable(path: &Path) {
    oneharness_e2e::make_unreadable(path);
}

#[test]
fn export_passes_what_every_check_passes_and_fails_closed() {
    let world = World::new("verdicts");
    let count = world.check("count", "exit 0");
    let scan = world.check("scan", r#"case "$input" in *reject*) exit 3;; esac"#);
    let slow = world.check("slow", "sleep 30");
    let failing = world.check("failing", "exit 1");
    let later = world.check("later", "exit 0");
    world.declare(&format!(
        "{}{}{}{}{}{}{}{}[domains.priv.export]\nempty = []\n",
        table("failed-first", "failing", &failing, ""),
        table("failed-first", "later", &later, ""),
        table("errored-first", "gone", &world.path("no-such-check"), ""),
        table("errored-first", "later", &later, ""),
        table("note", "count", &count, "cacheable = false"),
        table("note", "scan", &scan, ""),
        table("slow", "slow", &slow, "timeout_secs = 1"),
        table("gone", "gone", &world.path("no-such-check"), ""),
    ));

    let (code, verdict) = world.export("note", &json!({"text": "fine"}), &[]);
    assert_eq!(code, 0, "{verdict}");
    assert_eq!(
        verdict,
        json!({"verdict": "pass", "checks": [
            {"name": "count", "verdict": "pass"},
            {"name": "scan", "verdict": "pass"},
        ]})
    );
    // The request each check read: the kind, the content and the ids, on stdin.
    let text = world.export_with("note", &json!({"content": {"text": "fine"}}), &[]);
    assert_eq!(text.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&text.stdout),
        "pass\n  count: pass\n  scan: pass\n"
    );

    // What a check is given: the request on stdin, the domain's name and root
    // and the kind in its environment, and the domain root to run in.
    let contract = world.check(
        "contract",
        &format!(
            r#"for part in '"schema_version":1' '"kind":"contract"' '"content":{{"text":"fine"}}' '"history_ids":["an-id"]'; do
  case "$input" in *"$part"*) ;; *) exit 1;; esac
done
[ "$ONEHARNESS_DOMAIN" = priv ] || exit 2
[ "$ONEHARNESS_DOMAIN_ROOT" = '{root}' ] || exit 3
[ "$ONEHARNESS_EXPORT_KIND" = contract ] || exit 4
[ "$(pwd -P)" = "$(cd '{root}' && pwd -P)" ] || exit 5"#,
            // The root as the domain resolves it, which a temp directory
            // reached through a link (macOS's `/var`) is not spelled as.
            root = oneharness_e2e::resolved(&world.root()).display()
        ),
    );
    let declared = std::fs::read_to_string(world.config()).unwrap();
    std::fs::write(
        world.config(),
        format!("{declared}{}", table("contract", "contract", &contract, "")),
    )
    .unwrap();
    let (code, verdict) = world.export("contract", &json!({"text": "fine"}), &["an-id"]);
    assert_eq!(code, 0, "{verdict}");

    // One failing check fails the export, and every check still ran.
    let before = world.runs("count");
    let (code, verdict) = world.export("note", &json!({"text": "reject"}), &[]);
    assert_eq!(code, 1);
    assert_eq!(verdict["verdict"], "fail");
    assert_eq!(
        verdict["checks"][0],
        json!({"name": "count", "verdict": "pass"})
    );
    assert_eq!(
        verdict["checks"][1],
        json!({"name": "scan", "verdict": "fail"})
    );
    assert_eq!(world.runs("count"), before + 1);

    // A check that gives no answer, by timing out or by never starting, is an
    // error, and an error fails the export.
    for kind in ["slow", "gone"] {
        let (code, verdict) = world.export(kind, &json!("fine"), &[]);
        assert_eq!(code, 1, "{kind}");
        assert_eq!(
            verdict,
            json!({"verdict": "fail", "checks": [{"name": kind, "verdict": "error"}]})
        );
    }

    // A check that fails or gives no answer does not stop the ones declared
    // after it: each still runs, and the verdict carries its answer.
    for (kind, first, outcome) in [
        ("failed-first", "failing", "fail"),
        ("errored-first", "gone", "error"),
    ] {
        let before = world.runs("later");
        let (code, verdict) = world.export(kind, &json!("fine"), &[]);
        assert_eq!(code, 1, "{kind}");
        assert_eq!(
            verdict,
            json!({"verdict": "fail", "checks": [
                {"name": first, "verdict": outcome},
                {"name": "later", "verdict": "pass"},
            ]}),
            "{kind}"
        );
        assert_eq!(world.runs("later"), before + 1, "{kind}");
    }

    // A kind the domain does not declare, or declares with no check, fails
    // with no check process started.
    let spawned = ["count", "scan", "slow"].map(|name| world.runs(name));
    for kind in ["undeclared", "empty"] {
        let (code, verdict) = world.export(kind, &json!("fine"), &[]);
        assert_eq!(code, 1, "{kind}");
        assert_eq!(verdict, json!({"verdict": "fail", "checks": []}), "{kind}");
    }
    assert_eq!(
        ["count", "scan", "slow"].map(|name| world.runs(name)),
        spawned
    );

    // An error is neither verdict: nothing is checked and the exit is 2,
    // naming none of the input.
    for (input, extra) in [
        (json!("input-content-marker"), vec![]),
        (
            json!({"content": 1, "history_ids": ["../input-content-marker"]}),
            vec![],
        ),
        (json!({"content": 1}), vec!["--live-history"]),
    ] {
        let output = world.export_with("note", &input, &extra);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("input-content-marker"));
    }
    let undeclared = world
        .cli()
        .args([
            "domain", "export", "--domain", "other", "--kind", "note", "--input",
        ])
        .arg(world.path("input.json"))
        .arg("--config")
        .arg(world.config())
        .output()
        .unwrap();
    assert_eq!(undeclared.status.code(), Some(2));
    assert_eq!(
        ["count", "scan", "slow"].map(|name| world.runs(name)),
        spawned
    );
}

/// An input that cannot be read is an error, never a verdict: the CLI exits 2
/// with nothing on stdout, starts no check and writes no export record.
#[test]
fn an_export_input_that_cannot_be_read_is_an_error_with_nothing_checked_or_recorded() {
    let world = World::new("input");
    let count = world.check("count", "exit 0");
    world.declare(&table("note", "count", &count, ""));
    let (code, _) = world.export("note", &json!("fine"), &[]);
    assert_eq!(code, 0);
    let exports =
        || std::fs::read_dir(world.root().join("history/export")).map_or(0, Iterator::count);
    let (ran, recorded) = (world.runs("count"), exports());
    assert_eq!((ran, recorded), (1, 1));

    let locked = world.path("locked.json");
    std::fs::write(&locked, r#"{"content": "fine"}"#).unwrap();
    unreadable(&locked);
    let binary_input = world.path("not-utf8.json");
    std::fs::write(&binary_input, b"{\"content\": \"\xff\xfe\"}").unwrap();
    for input in [world.path("missing.json"), locked, binary_input] {
        let output = world
            .cli()
            .args(["domain", "export", "--domain", "priv", "--kind", "note"])
            .arg("--input")
            .arg(&input)
            .arg("--config")
            .arg(world.config())
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{input:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{input:?}: {output:?}");
        assert_eq!(
            (world.runs("count"), exports()),
            (ran, recorded),
            "{input:?}"
        );
    }
}

/// A domain whose key is gone cannot keep a check's output, so nothing is
/// checked: the CLI exits 2 with no verdict.
#[test]
fn an_export_from_a_domain_whose_store_cannot_open_is_an_error_with_nothing_checked() {
    let world = World::new("store");
    let count = world.check("count", "exit 0");
    world.declare(&table("note", "count", &count, ""));
    std::fs::remove_file(world.path("key")).unwrap();
    let output = world.export_with("note", &json!({"content": "fine"}), &["--json"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(world.runs("count"), 0);
}

/// A verdict reaches the caller only once its record is kept: a store that
/// cannot take the record, or a pass's cache entry, is an error with no
/// verdict printed, and a record already kept stays readable.
#[test]
fn an_export_whose_record_or_cache_entry_cannot_be_kept_prints_no_verdict() {
    let world = World::new("persist");
    let count = world.check("count", "exit 0");
    world.declare(&table("note", "count", &count, "cacheable = true"));
    std::fs::create_dir_all(world.root().join("history")).unwrap();

    std::fs::write(world.root().join("history/export"), "in the way").unwrap();
    let output = world.export_with("note", &json!({"content": "first"}), &["--json"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(world.cached(), 0);
    std::fs::remove_file(world.root().join("history/export")).unwrap();

    std::fs::write(world.root().join("history/export-cache"), "in the way").unwrap();
    let output = world.export_with("note", &json!({"content": "second"}), &["--json"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(world.runs("count"), 2);
    let records = world.records();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["content"], "second");
    assert_eq!(records[0]["verdict"], "pass");
    assert_eq!(records[0]["cached"], false);
}

#[test]
fn a_passed_export_is_reused_until_its_checks_or_their_inputs_change() {
    let world = World::new("reuse");
    std::fs::write(world.path("terms"), "allowed\n").unwrap();
    let policy = world.check(
        "policy",
        &format!(
            "grep -q deny '{}' && exit 1; exit 0",
            world.path("terms").display()
        ),
    );
    let declared = table(
        "note",
        "policy",
        &policy,
        "cacheable = true\ncache_inputs = ['terms']",
    );
    world.declare(&declared);
    let content = json!({"text": "fine"});

    assert_eq!(world.export("note", &content, &[]).0, 0);
    assert_eq!(world.runs("policy"), 1);
    // The repeat is answered from the cached pass: the check does not run.
    let (code, verdict) = world.export("note", &content, &[]);
    assert_eq!((code, &verdict["verdict"]), (0, &json!("pass")));
    assert_eq!(
        verdict["checks"],
        json!([{"name": "policy", "verdict": "pass"}])
    );
    assert_eq!(world.runs("policy"), 1);
    // Both exports are in the domain record: the first with what its check
    // answered, the repeat marked as answered from the cache, with the request
    // it answered and each check's classification and no output of its own.
    let records = world.records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["cached"], false);
    assert_eq!(records[0]["checks"][0]["exit_code"], 0);
    assert_eq!(
        records[1],
        json!({
            "type": "export",
            "schema_version": 1,
            "kind": "note",
            "content": content,
            "history_ids": [],
            "verdict": "pass",
            "cached": true,
            "checks": [{"name": "policy", "verdict": "pass"}],
        })
    );

    // A file under the check's `cache_inputs` changes so the check fails.
    std::fs::write(world.path("terms"), "deny\n").unwrap();
    assert_eq!(world.export("note", &content, &[]).0, 1);
    assert_eq!(world.runs("policy"), 2);
    std::fs::write(world.path("terms"), "allowed\n").unwrap();

    // The check's executable changes in place, under the same argv.
    world.check("policy", "exit 1");
    assert_eq!(world.export("note", &content, &[]).0, 1);
    assert_eq!(world.runs("policy"), 3);

    // The kind's checks change to a failing one.
    let failing = world.check("failing", "exit 1");
    world.declare(&table("note", "failing", &failing, "cacheable = true"));
    assert_eq!(world.export("note", &content, &[]).0, 1);
    assert_eq!(world.runs("failing"), 1);

    // Only a pass is cached: an identical export a cacheable check failed, or
    // gave no answer to, runs that check again and leaves the store no entry.
    let killed = world.killed_check("killed");
    world.declare(&format!(
        "{}{}",
        table("note", "failing", &failing, "cacheable = true"),
        table("unanswered", "killed", &killed, "cacheable = true"),
    ));
    let cached = world.cached();
    for (kind, check, outcome, already) in [
        ("note", "failing", "fail", 1),
        ("unanswered", "killed", "error", 0),
    ] {
        for repeat in 1..=2 {
            let (code, verdict) = world.export(kind, &content, &[]);
            assert_eq!(code, 1, "{kind}");
            assert_eq!(verdict["checks"][0]["verdict"], outcome, "{kind}");
            assert_eq!(world.runs(check), already + repeat, "{kind}");
        }
    }
    assert_eq!(world.cached(), cached);

    // Only Windows' system error statuses are no answer there: a check that
    // ends with an ordinary `exit(-1)`, `0xFFFFFFFF`, answered and failed.
    if cfg!(windows) {
        let minus_one = world.cmd_check("minus-one", -1);
        world.declare(&table("minus-one", "minus-one", &minus_one, ""));
        let (code, verdict) = world.export("minus-one", &content, &[]);
        assert_eq!(
            (code, &verdict["checks"][0]["verdict"]),
            (1, &json!("fail"))
        );
        assert_eq!(world.runs("minus-one"), 1);
    }
}

/// A directory entry or link target that is not Unicode has no exact text to
/// key a pass on, so no pass over that tree is cached or reused. (A filesystem
/// that refuses such a name cannot hold the case, which Linux's do not.)
#[cfg(target_os = "linux")]
#[test]
fn a_cache_input_name_the_key_cannot_hold_exactly_leaves_the_pass_uncached() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let world = World::new("names");
    std::fs::create_dir(world.path("terms")).unwrap();
    let count = world.check("count", "exit 0");
    world.declare(&table(
        "note",
        "count",
        &count,
        "cacheable = true\ncache_inputs = ['terms']",
    ));
    let content = json!({"text": "fine"});
    let export = || {
        assert_eq!(world.export("note", &content, &[]).0, 0);
        world.runs("count")
    };
    assert_eq!((export(), export()), (1, 1));
    let cached = world.cached();

    let unnamed = OsStr::from_bytes(b"caf\xe9");
    let file = world.path("terms").join(unnamed);
    std::fs::write(&file, "").unwrap();
    assert_eq!((export(), export()), (2, 3), "an entry name");
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(unnamed, world.path("terms/link")).unwrap();
    assert_eq!((export(), export()), (4, 5), "a link target");
    assert_eq!(world.cached(), cached);

    // With the tree as it first was, the pass cached then answers again.
    std::fs::remove_file(world.path("terms/link")).unwrap();
    assert_eq!(export(), 5);
}

#[test]
fn a_cached_pass_follows_the_sealed_sessions_its_history_ids_name() {
    let world = World::new("sessions");
    let sessions = world.session_check();
    world.declare(&table("note", "sessions", &sessions, "cacheable = true"));
    world.seal("clean", "nothing of note");
    world.seal("holding", "it holds second-value here");
    let first = json!({"value": "first-value"});

    assert_eq!(world.export("note", &first, &["clean"]).0, 0);
    assert_eq!(world.export("note", &first, &["clean"]).0, 0);
    assert_eq!(world.runs("sessions"), 1);
    // The session gains the value: the identical export is checked again.
    world.seal("clean", "now it holds first-value too");
    assert_eq!(world.export("note", &first, &["clean"]).0, 1);
    assert_eq!(world.runs("sessions"), 2);

    // The same content naming a session that holds the value is its own
    // export: the pass cached beside it answers nothing.
    let second = json!({"value": "second-value"});
    world.seal("other", "nothing of note");
    assert_eq!(world.export("note", &second, &["other"]).0, 0);
    assert_eq!(world.runs("sessions"), 3);
    assert_eq!(world.export("note", &second, &["holding"]).0, 1);
    assert_eq!(world.runs("sessions"), 4);
    // Every read the check made of a session is in the domain's audit.
    let audit = world.domain().store().unwrap().audit().unwrap();
    assert!(audit
        .iter()
        .any(|entry| entry.reader == "oneharness history show"));
}

#[test]
fn a_pass_is_cached_only_when_every_check_of_the_kind_opts_in() {
    let world = World::new("opt-in");
    let plain = world.check("plain", "exit 0");
    let beside = world.check("beside", "exit 0");
    let opted = world.check("opted", "exit 0");
    world.declare(&format!(
        "{}{}{}",
        table("plain", "plain", &plain, ""),
        table("mixed", "beside", &beside, ""),
        table("mixed", "opted", &opted, "cacheable = true"),
    ));
    // Every cache-key input is readable, the named session included, so
    // only the missing opt-in keeps these passes out of the cache.
    world.seal("one", "a session");
    let content = json!({"text": "fine"});
    for _ in 0..2 {
        assert_eq!(world.export("plain", &content, &["one"]).0, 0);
        assert_eq!(world.export("mixed", &content, &["one"]).0, 0);
    }
    assert_eq!(
        ["plain", "beside", "opted"].map(|name| world.runs(name)),
        [2, 2, 2]
    );
    assert_eq!(world.cached(), 0);
}

#[test]
fn an_unreadable_cache_key_input_leaves_the_pass_uncached() {
    // A check's `cache_inputs` file.
    let world = World::new("unreadable-input");
    std::fs::write(world.path("terms"), "allowed\n").unwrap();
    let (one, two) = (world.check("one", "exit 0"), world.check("two", "exit 0"));
    world.declare(&format!(
        "{}{}",
        table(
            "note",
            "one",
            &one,
            "cacheable = true\ncache_inputs = ['terms']"
        ),
        table("note", "two", &two, "cacheable = true"),
    ));
    unreadable(&world.path("terms"));
    for _ in 0..2 {
        assert_eq!(world.export("note", &json!("fine"), &[]).0, 0);
    }
    assert_eq!([world.runs("one"), world.runs("two")], [2, 2]);
    assert_eq!(world.cached(), 0);

    // A check's executable: one that can be run but not read. Linux runs an
    // execute-only binary; other kernels need not, so the case is Linux's.
    #[cfg(target_os = "linux")]
    {
        let world = World::new("unreadable-executable");
        let runner = world.path("runner");
        std::fs::copy("/bin/sh", &runner).unwrap();
        let (one, two) = (world.check("one", "exit 0"), world.check("two", "exit 0"));
        world.declare(&format!(
            "[[domains.priv.export.note]]\nname = 'one'\ncommand = ['{}', '{}']\ncacheable = true\n{}",
            runner.display(),
            one.display(),
            table("note", "two", &two, "cacheable = true"),
        ));
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&runner, std::fs::Permissions::from_mode(0o111)).unwrap();
        }
        assert!(
            std::fs::read(&runner).is_err(),
            "this journey cannot run as a superuser"
        );
        for _ in 0..2 {
            assert_eq!(world.export("note", &json!("fine"), &[]).0, 0);
        }
        assert_eq!([world.runs("one"), world.runs("two")], [2, 2]);
        assert_eq!(world.cached(), 0);
    }

    // The sealed content of a session `history_ids` names.
    let world = World::new("unreadable-session");
    let (one, two) = (world.check("one", "exit 0"), world.check("two", "exit 0"));
    world.declare(&format!(
        "{}{}",
        table("note", "one", &one, "cacheable = true"),
        table("note", "two", &two, "cacheable = true"),
    ));
    world.seal("named", "a session");
    world.seal("later", "another session");
    let sealed = |id: &str| world.root().join("history/history").join(id);
    unreadable(&sealed("named"));
    for _ in 0..2 {
        assert_eq!(world.export("note", &json!("fine"), &["named"]).0, 0);
    }
    assert_eq!([world.runs("one"), world.runs("two")], [2, 2]);
    assert_eq!(world.cached(), 0);

    // A pass cached while its session could be read is not reused once the
    // session cannot be.
    for _ in 0..2 {
        assert_eq!(world.export("note", &json!("fine"), &["later"]).0, 0);
    }
    assert_eq!([world.runs("one"), world.runs("two")], [3, 3]);
    assert_eq!(world.cached(), 1);
    unreadable(&sealed("later"));
    assert_eq!(world.export("note", &json!("fine"), &["later"]).0, 0);
    assert_eq!([world.runs("one"), world.runs("two")], [4, 4]);
    assert_eq!(world.cached(), 1);
}

#[test]
fn a_cached_pass_answers_only_its_own_content_and_kind() {
    let world = World::new("bound");
    let scan = world.check("scan", r#"case "$input" in *reject*) exit 1;; esac"#);
    let kind = world.check("kind", r#"[ "$ONEHARNESS_EXPORT_KIND" = accepted ]"#);
    world.declare(&format!(
        "{}{}{}",
        table("note", "scan", &scan, "cacheable = true"),
        table("accepted", "kind", &kind, "cacheable = true"),
        table("refused", "kind", &kind, "cacheable = true"),
    ));

    assert_eq!(world.export("note", &json!({"text": "fine"}), &[]).0, 0);
    assert_eq!(world.export("note", &json!({"text": "fine"}), &[]).0, 0);
    assert_eq!(world.runs("scan"), 1);
    // Other content is not the cached pass's: the unchanged check runs.
    assert_eq!(world.export("note", &json!({"text": "reject"}), &[]).0, 1);
    assert_eq!(world.runs("scan"), 2);

    // Two kinds declaring the same check are two policies.
    let content = json!({"text": "same"});
    assert_eq!(world.export("accepted", &content, &[]).0, 0);
    assert_eq!(world.export("accepted", &content, &[]).0, 0);
    assert_eq!(world.runs("kind"), 1);
    assert_eq!(world.export("refused", &content, &[]).0, 1);
    assert_eq!(world.runs("kind"), 2);
}

#[test]
fn a_cache_entry_holding_anything_but_a_pass_is_no_pass() {
    let world = World::new("entry");
    let scan = world.check("scan", "exit 0");
    world.declare(&table("note", "scan", &scan, "cacheable = true"));
    let content = json!({"text": "fine"});
    assert_eq!(world.export("note", &content, &[]).0, 0);
    assert_eq!(world.export("note", &content, &[]).0, 0);
    assert_eq!((world.runs("scan"), world.cached()), (1, 1));

    // The domain's own key writes more under that pass's key, as a cleared
    // library caller can: the entry reads back, and it is no longer a pass.
    let entry = std::fs::read_dir(world.root().join("history/export-cache"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .into_string()
        .unwrap();
    let store = world.domain().store().unwrap();
    store.put("export-cache", &entry, b"fail").unwrap();
    let reference = format!("priv:export-cache/{entry}").parse().unwrap();
    assert_eq!(
        store.get(&reference, "export-journey").unwrap(),
        b"passfail"
    );

    // So the check runs, on that export and on every repeat of it: an entry
    // that is not exactly a pass answers for nothing.
    assert_eq!(world.export("note", &content, &[]).0, 0);
    assert_eq!(world.runs("scan"), 2);
    assert_eq!(world.export("note", &content, &[]).0, 0);
    assert_eq!((world.runs("scan"), world.cached()), (3, 1));
}

#[test]
fn a_cached_pass_follows_every_kind_of_input_its_key_covers() {
    let world = World::new("inputs");
    for directory in ["bin", "terms/nested"] {
        std::fs::create_dir_all(world.path(directory)).unwrap();
    }
    std::fs::write(world.path("terms/nested/list"), "allowed\n").unwrap();
    std::fs::write(world.path("named-by-env"), "allowed\n").unwrap();
    oneharness_e2e::symlink("first-target", &world.path("terms/link"));
    // One check found on PATH, one by a path relative to the domain root.
    let _ = world.check("bin/path-check", "exit 0");
    // Named as written on disk: a Windows fixture is a `.cmd`, which a path
    // (unlike a bare name found on PATH) must spell out.
    let relative = world.check("root/relative-check", "exit 0");
    world.declare(&format!(
        "[[domains.priv.export.note]]\nname = 'on-path'\ncommand = ['path-check']\n\
         cacheable = true\ncache_inputs = ['terms', {{ path_from = 'TERMS_FILE' }}]\n\
         [[domains.priv.export.note]]\nname = 'relative'\ncommand = ['./{}']\n\
         cacheable = true\n",
        relative.file_name().unwrap().to_string_lossy()
    ));
    let path = std::env::join_paths(
        std::iter::once(world.path("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let export = |terms_file: Option<&str>| {
        let file = world.path("input.json");
        std::fs::write(&file, r#"{"content":"fine"}"#).unwrap();
        let mut command = world.cli();
        command
            .args([
                "domain", "export", "--domain", "priv", "--kind", "note", "--json",
            ])
            .arg("--input")
            .arg(&file)
            .arg("--config")
            .arg(world.config())
            .env("PATH", &path);
        if let Some(terms_file) = terms_file {
            command.env("TERMS_FILE", world.path(terms_file));
        }
        assert_eq!(command.output().unwrap().status.code(), Some(0));
        world.runs("bin/path-check")
    };
    let named = Some("named-by-env");
    assert_eq!(export(named), 1);
    assert_eq!(export(named), 1);
    assert_eq!(world.runs("root/relative-check"), 1);

    // Each change below is to one input the key covers, and the unchanged
    // repeat after it is answered from the pass that change cached.
    let mut runs = 1;
    let mut changed = |what: &str, change: &dyn Fn()| {
        change();
        runs += 1;
        assert_eq!(export(named), runs, "{what}");
        assert_eq!(export(named), runs, "{what}, repeated");
    };
    changed("a file nested in a directory input", &|| {
        std::fs::write(world.path("terms/nested/list"), "changed\n").unwrap();
    });
    changed("a new entry in a directory input", &|| {
        std::fs::write(world.path("terms/added"), "").unwrap();
    });
    changed("a link in a directory input", &|| {
        std::fs::remove_file(world.path("terms/link")).unwrap();
        oneharness_e2e::symlink("second-target", &world.path("terms/link"));
    });
    changed("the file an environment variable names", &|| {
        std::fs::write(world.path("named-by-env"), "changed\n").unwrap();
    });
    changed("the executable found on PATH", &|| {
        let _ = world.check("bin/path-check", "exit 0 # changed");
    });
    changed("the executable relative to the domain root", &|| {
        let _ = world.check("root/relative-check", "exit 0 # changed");
    });

    // A pass cached under another key is no pass. The domain is declared
    // with a new key file, one `domain init` wrote for a second domain: the
    // checks run on that export and on its repeat, since an entry the key
    // cannot read stays unread.
    let declared = std::fs::read_to_string(world.config()).unwrap();
    let key = world.path("key").display().to_string();
    let rotated = world.path("rotated-key").display().to_string();
    assert!(declared.contains(&format!("'{key}'")));
    std::fs::write(
        world.config(),
        format!(
            "{}\n[domains.spare]\nroot = '{}'\nkey = {{ file = '{rotated}' }}\n",
            declared.replace(&format!("'{key}'"), &format!("'{rotated}'")),
            world.path("spare-root").display()
        ),
    )
    .unwrap();
    let initialized = world
        .cli()
        .args(["domain", "init", "spare", "--json", "--config"])
        .arg(world.config())
        .output()
        .unwrap();
    assert!(initialized.status.success(), "{initialized:?}");
    runs += 2;
    assert_eq!(export(named), runs - 1);
    assert_eq!(export(named), runs);

    // An input variable that is unset names nothing to read: no pass is
    // cached, and none is reused.
    let cached = world.cached();
    assert_eq!(export(None), runs + 1);
    assert_eq!(export(None), runs + 2);
    assert_eq!(world.cached(), cached);
}
