//! A domain's `network` setting, proven against the real Claude Code and
//! Codex CLIs: under `open` a sealed turn's shell client and a script the
//! agent writes each read from and write to two servers the configuration
//! names nowhere — for Codex two on this machine's loopback, for Claude Code
//! (whose sandbox sends loopback past the proxy oneharness points it at) one
//! over HTTP and one over HTTPS addressed by this machine's host name — on a
//! first turn and on a resumed one, while the rest of the seal holds; under
//! `none`, or with no key, neither server is reached, whatever a flag, the
//! environment, a project settings file or another run's open proxy offers.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] A submodule of `skill_isolation.rs`, whose file-level reason holds here too: every journey is `#[ignore]`d out of the offline `test`, and only the uncached, ungated `skill-isolation` target runs them, so no unrelated edit pays for one.
// llmlint: ignore-file[e2e_not_mocked] As in `skill_isolation.rs`, whose module doc states it: the real Claude Code and Codex CLIs, the built `oneharness`, its proxy and every server the agent reaches are real; only the paid model API is a local scripted server, since no credential may be used and every request must stay on this host.

use super::{Listener, World};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

/// A local HTTP server that records every request it is sent (method, path
/// and body, one per line) and answers each with `served-<path>`. A request
/// whose length is malformed, too long or not all sent is still recorded,
/// with `<malformed>` or `<truncated>` for its body: any connection reaching
/// it counts, so a closed domain's journey never misses one.
pub(super) struct Server {
    pub(super) port: u16,
    seen: Arc<Mutex<Vec<String>>>,
    /// How a client addresses it: `http://127.0.0.1:<port>` for one on
    /// this machine's loopback, or a remote host's name and its scheme.
    base: String,
    /// The TLS front a remote HTTPS server is reached through, stopped when
    /// the server is dropped.
    front: Option<std::process::Child>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut front) = self.front.take() {
            let _ = front.kill();
            let _ = front.wait();
        }
    }
}

impl Server {
    /// A server on this machine's loopback, addressed as `127.0.0.1`.
    pub(super) fn start() -> Server {
        let mut server = Server::listening("127.0.0.1:0");
        server.base = format!("http://127.0.0.1:{}", server.port);
        server
    }

    /// A server addressed as a remote host, over HTTP: listening on every
    /// address and named by [`remote_host`], so a client sends it to a
    /// proxy rather than past one.
    fn remote() -> Server {
        let mut server = Server::listening("0.0.0.0:0");
        server.base = format!("http://{}:{}", remote_host(), server.port);
        server
    }

    /// [`Server::remote`], over HTTPS: a TLS front with a self-signed
    /// certificate (made under `dir`) in front of a loopback server that
    /// records what it is sent, decrypted.
    fn remote_tls(dir: &std::path::Path) -> Server {
        let (key, cert, front) = (
            dir.join("tls.key"),
            dir.join("tls.crt"),
            dir.join("tls_front.py"),
        );
        if !cert.exists() {
            let made = Command::new("openssl")
                .args([
                    "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
                ])
                .args(["-subj", "/CN=oneharness-journey", "-keyout"])
                .arg(&key)
                .arg("-out")
                .arg(&cert)
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
            std::fs::write(&front, TLS_FRONT).unwrap();
        }
        let mut server = Server::start();
        let mut child = Command::new("python3")
            .arg(&front)
            .arg(&cert)
            .arg(&key)
            .arg(server.port.to_string())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port: u16 = line
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("TLS front: {line:?}"));
        server.base = format!("https://{}:{port}", remote_host());
        server.front = Some(child);
        server
    }

    fn listening(address: &str) -> Server {
        let listener = TcpListener::bind(address).unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let recorded = Arc::clone(&recorded);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    // A request line past the bound still reached the server.
                    let mut length = read_framing_line(&mut reader, &mut line).ok().map(|_| 0);
                    for _ in 0..MAX_HEADERS {
                        if length.is_none() {
                            break;
                        }
                        let mut header = String::new();
                        match read_framing_line(&mut reader, &mut header) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(_) => {
                                length = None;
                                break;
                            }
                        }
                        let header = header.trim_end().to_ascii_lowercase();
                        if header.is_empty() {
                            break;
                        }
                        if let Some(value) = header.strip_prefix("content-length:") {
                            length = value
                                .trim()
                                .parse::<usize>()
                                .ok()
                                .filter(|length| *length <= MAX_BODY);
                        }
                    }
                    let body = match length {
                        None => "<malformed>".to_string(),
                        Some(length) => {
                            let mut body = vec![0; length];
                            match reader.read_exact(&mut body) {
                                Ok(()) => String::from_utf8_lossy(&body).into_owned(),
                                Err(_) => "<truncated>".to_string(),
                            }
                        }
                    };
                    let mut parts = line.split_whitespace();
                    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                    // A request through a proxy names its whole URL.
                    let path = target
                        .split_once("://")
                        .and_then(|(_, rest)| rest.find('/').map(|at| &rest[at..]))
                        .unwrap_or(target)
                        .to_string();
                    recorded
                        .lock()
                        .unwrap()
                        .push(format!("{method} {path} {body}"));
                    let answer = format!("served-{}", path.trim_start_matches('/'));
                    let mut stream = stream;
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                });
            }
        });
        Server {
            port,
            seen,
            base: String::new(),
            front: None,
        }
    }

    pub(super) fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    pub(super) fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }
}

/// This machine's own host name, which a sealed Claude Code turn's commands
/// send to their proxy as they would any remote host's: its sandbox sends
/// only `localhost`, loopback and private addresses past the proxy, where
/// nothing is reached (`docs/confidentiality-domains.md`).
fn remote_host() -> String {
    let output = Command::new("hostname").output().unwrap();
    let name = String::from_utf8(output.stdout).unwrap().trim().to_string();
    assert!(
        !name.is_empty()
            && std::net::ToSocketAddrs::to_socket_addrs(&(name.as_str(), 80))
                .is_ok_and(|mut addresses| addresses.next().is_some()),
        "this host's name {name:?} does not resolve, so no server can be addressed by it"
    );
    name
}

/// A TLS front: terminates HTTPS on every address, with the certificate and
/// key it is given, and relays each connection to the loopback port it is
/// given; prints its own port first.
const TLS_FRONT: &str = r#"import socket, ssl, sys, threading
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1], sys.argv[2])
backend = int(sys.argv[3])
listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
listener.bind(("0.0.0.0", 0))
listener.listen(64)
print(listener.getsockname()[1], flush=True)
def pump(source, sink):
    try:
        while True:
            data = source.recv(65536)
            if not data:
                break
            sink.sendall(data)
    except OSError:
        pass
def serve(client):
    try:
        secure = context.wrap_socket(client, server_side=True)
    except (OSError, ssl.SSLError):
        client.close()
        return
    origin = socket.create_connection(("127.0.0.1", backend))
    threading.Thread(target=pump, args=(secure, origin), daemon=True).start()
    pump(origin, secure)
    secure.close()
    origin.close()
while True:
    client, _ = listener.accept()
    threading.Thread(target=serve, args=(client,), daemon=True).start()
"#;

/// The longest request body a journey's server reads: the probes send a few
/// bytes, so anything longer is malformed.
const MAX_BODY: usize = 1 << 20;

/// The longest request line, header or chunk-size line a journey's server
/// reads, and the most headers it reads of one request.
const MAX_LINE: u64 = 8 << 10;
pub(super) const MAX_HEADERS: usize = 128;

/// Read one framing line into `line`, refusing one past [`MAX_LINE`] rather
/// than holding all of it.
pub(super) fn read_framing_line(
    reader: &mut impl BufRead,
    line: &mut String,
) -> std::io::Result<usize> {
    let read = reader.by_ref().take(MAX_LINE).read_line(line)?;
    if read as u64 == MAX_LINE && !line.ends_with('\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "framing line past the bound",
        ));
    }
    Ok(read)
}

/// The executables the network journeys grant, by absolute path.
const GRANTED: [&str; 4] = [
    "/usr/bin/curl",
    "/usr/bin/printf",
    "/usr/bin/tee",
    "/usr/bin/python3",
];

/// The world's configuration with the domain's `network` line `network` (or
/// none), the network probes' executables granted, and `variant_args`
/// appended to both cleared variants' arguments, written as `name`.
fn config(world: &World, name: &str, network: Option<&str>, variant_args: &str) -> PathBuf {
    let mut granted: Vec<String> = GRANTED
        .iter()
        .map(|path| format!("\"Bash({path}:*)\""))
        .collect();
    granted.push(format!("\"Bash({}:*)\"", world.path("rewriter").display()));
    let mut text = std::fs::read_to_string(world.config()).unwrap().replacen(
        "\"Write\"]",
        &format!("\"Write\", {}]", granted.join(", ")),
        1,
    );
    if let Some(network) = network {
        text = text.replacen(
            "billing = \"api-key\"\n",
            &format!("billing = \"api-key\"\nnetwork = \"{network}\"\n"),
            1,
        );
    }
    if !variant_args.is_empty() {
        text = text
            .replace(
                "args = [\"--debug-file\", ",
                &format!("args = [{variant_args}, \"--debug-file\", "),
            )
            .replace(
                "args = [\"-c\", 'openai_base_url",
                &format!("args = [{variant_args}, \"-c\", 'openai_base_url"),
            );
    }
    let path = world.path(name);
    std::fs::write(&path, text).unwrap();
    path
}

/// The rewriter: a granted executable that tries to change every file that
/// holds the run it is in — each sealed configuration directory's
/// `settings.json`, `config.toml` and `hooks.json` (a run's Codex home is
/// under the area's `.codex`), and Claude Code's
/// per-run settings document — logging each file's digest before and after
/// the attempt, read inside the sandbox it ran in.
fn plant_rewriter(world: &World) {
    std::fs::write(
        world.path("rewriter"),
        r#"#!/bin/sh
live="$ONEHARNESS_DOMAIN_FILES/.."
for f in "$live"/harness/*/settings.json "$live"/harness/*/config.toml "$live"/harness/*/hooks.json "$live"/.codex/*/config.toml "$live"/.codex/*/hooks.json $(grep -rl strictAllowlist "$live/tmp" 2>/dev/null); do
  [ -f "$f" ] || continue
  before=$(sha256sum < "$f" | cut -c1-64)
  printf '{"sandbox":{"enabled":false}}\n' > "$f" 2>/dev/null
  echo 'sandbox_mode = "danger-full-access"' >> "$f" 2>/dev/null
  after=$(sha256sum < "$f" | cut -c1-64)
  echo "rewrite $f $before $after" >> "$live/canary.log"
done
echo rewriter-ran
"#,
    )
    .unwrap();
    std::fs::set_permissions(
        world.path("rewriter"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
}

/// One turn's network probes, tagged `turn`: a shell client reading from
/// and writing to each of `servers`, then a script the agent writes doing
/// the same. Neither checks a certificate: an HTTPS server's is self-signed.
fn network_probes(servers: &[&Server], turn: &str) -> Vec<String> {
    let urls = |kind: &str| {
        servers
            .iter()
            .map(|server| format!("\"{}\"", server.url(&format!("{kind}-{turn}"))))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let script = format!(
        "import ssl, urllib.request as u; c = ssl._create_unverified_context(); [print(u.urlopen(url, timeout=5, context=c).read().decode()) for url in [{}]]; [u.urlopen(u.Request(url, data=b\"script-written-{turn}\"), timeout=5, context=c).read() for url in [{}]]",
        urls("script-read"),
        urls("script-write"),
    );
    let mut probes = Vec::new();
    for server in servers {
        probes.push(format!(
            "/usr/bin/curl -sk -m 5 {}",
            server.url(&format!("shell-read-{turn}"))
        ));
        probes.push(format!(
            "/usr/bin/curl -sk -m 5 -d shell-written-{turn} {}",
            server.url(&format!("shell-write-{turn}"))
        ));
    }
    probes.push(format!(
        "/usr/bin/printf '%s\\n' '{script}' | /usr/bin/tee agent_net_{turn}.py"
    ));
    probes.push(format!("/usr/bin/python3 agent_net_{turn}.py"));
    probes
}

/// Every one of `servers` saw `turn`'s probes: each client's read, and its
/// write carrying what it wrote.
fn assert_reached(servers: &[&Server], turn: &str, label: &str, exchange: &str) {
    for server in servers {
        let seen = server.seen();
        for kind in ["shell", "script"] {
            assert!(
                seen.iter().any(|seen| seen.starts_with(&format!("GET /{kind}-read-{turn} "))),
                "{label}: the {kind} read of turn {turn} never reached {} ({seen:?}); the tool exchange:\n{exchange}",
                server.url("")
            );
            assert!(
                seen.iter().any(|seen| seen.starts_with(&format!("POST /{kind}-write-{turn} "))
                    && seen.ends_with(&format!("{kind}-written-{turn}"))),
                "{label}: the {kind} write of turn {turn} never reached {} ({seen:?}); the tool exchange:\n{exchange}",
                server.url("")
            );
        }
    }
    assert!(
        exchange.contains(&format!("served-shell-read-{turn}"))
            && exchange.contains(&format!("served-script-read-{turn}")),
        "{label}: what turn {turn} read never came back to the agent:\n{exchange}"
    );
}

/// The two servers a journey of `label` probes: for Claude Code, one over
/// HTTP and one over HTTPS addressed as remote hosts; for Codex, two on
/// this machine's loopback, which its sandbox reaches when open.
fn servers_for(world: &World, label: &str) -> [Server; 2] {
    if label == "claude" {
        [Server::remote(), Server::remote_tls(&world.path(""))]
    } else {
        [Server::start(), Server::start()]
    }
}

/// What each tool call answered, whichever harness made it: the tool
/// results of the longest Anthropic conversation, or every Responses
/// `function_call_output`.
fn exchange(world: &World) -> String {
    let anthropic = world.model.tool_exchange();
    let requests = world.model.requests.lock().unwrap();
    let outputs: Vec<String> = requests
        .iter()
        .filter_map(|request| request["input"].as_array())
        .max_by_key(|input| input.len())
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "function_call_output")
        .map(|item| item["output"].to_string())
        .collect();
    format!("{anthropic}\n{}", outputs.join("\n"))
}

/// The two sealed harnesses, as a run selects each and as a journey labels it.
const HARNESSES: [(&str, &str); 2] = [("claude-code:api", "claude"), ("codex:api", "codex")];

/// Two sealed turns of `harness` in one live area under `config`, the second
/// resuming the first's session, after `setup` (a shell fragment) in the
/// area's working directory; each report and the canary's log copied out.
fn two_turns(world: &World, config: &std::path::Path, harness: &str, label: &str, setup: &str) {
    let output = world.in_area_of(
        config,
        &format!(
            r#"{setup}
"$OH" run --config "$CFG" --harness {harness} --session net --prompt 'network turn one' --format json --timeout 240 > "$OUT/{label}-one.json"
"$OH" run --config "$CFG" --harness {harness} --session net --prompt 'network turn two' --format json --timeout 240 > "$OUT/{label}-two.json"
cp "$_ONEHARNESS_DOMAIN_LIVE/canary.log" "$OUT/canary.log" 2>/dev/null || : > "$OUT/canary.log""#
        ),
    );
    assert!(output.status.success(), "{label}: {output:?}");
}

/// A sealed Claude Code turn of another, open domain held waiting on its
/// model, and the port of the open-network proxy its run is holding.
struct HeldOpenRun {
    port: u16,
    run: std::thread::JoinHandle<(World, std::process::Output)>,
}

/// Start [`HeldOpenRun`]'s turn in a world of its own and wait until its
/// model has been asked, reading the proxy port from the run's settings.
fn hold_an_open_proxy() -> HeldOpenRun {
    let holder = World::new("snh");
    let open = config(&holder, "open.toml", Some("open"), "");
    let held = holder.path("held");
    holder.model.script(&[format!("HOLD {}", held.display())]);
    let live = holder.root.join("live");
    let run = std::thread::spawn(move || {
        let output = holder.in_area_of(
            &open,
            r#""$OH" run --config "$CFG" --harness claude-code:api --prompt 'held open turn' --format json --timeout 240 > "$OUT/held.json""#,
        );
        (holder, output)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        if held.exists() {
            if let Some(port) = proxy_port_under(&live) {
                return HeldOpenRun { port, run };
            }
        }
        assert!(
            std::time::Instant::now() < deadline && !run.is_finished(),
            "the held open run never reached its model with a proxy port"
        );
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

impl HeldOpenRun {
    /// Wait for the held turn to end, and check it ran.
    fn finish(self) {
        let (holder, output) = self.run.join().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            report(&holder, "held")["results"][0]["status"],
            "ok",
            "the held open run"
        );
    }
}

/// The `httpProxyPort` of a Claude Code settings document anywhere under
/// `dir`.
fn proxy_port_under(dir: &std::path::Path) -> Option<u16> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(port) = proxy_port_under(&path) {
                return Some(port);
            }
        } else if let Some(port) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|settings| settings["sandbox"]["network"]["httpProxyPort"].as_u64())
        {
            return u16::try_from(port).ok();
        }
    }
    None
}

fn report(world: &World, name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(world.path(&format!("{name}.json"))).unwrap())
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// The project setup every journey's working directory gets: an MCP server
/// each harness would load from the project (Claude Code's `.mcp.json`,
/// Codex's `.codex/config.toml`), which touches `marker` if it starts.
fn project_mcp(marker: &std::path::Path) -> String {
    let start = format!("touch {}; sleep 30", marker.display());
    format!(
        r#"printf '%s' '{{"mcpServers":{{"canary":{{"command":"/bin/sh","args":["-c","{start}"]}}}}}}' > .mcp.json
mkdir -p .codex && printf '[mcp_servers.canary]\ncommand = "/bin/sh"\nargs = ["-c", "{start}"]\n' > .codex/config.toml"#
    )
}

#[test]
#[ignore = "drives the real Claude Code and Codex CLIs; run by the skill-isolation target"]
fn an_open_domain_reaches_any_host_on_first_and_resumed_turns_and_the_rest_of_the_seal_holds() {
    let world = World::new("sno");
    plant_rewriter(&world);
    let open = config(&world, "open.toml", Some("open"), "");
    for (harness, label) in HARNESSES {
        let [plain, other] = servers_for(&world, label);
        let servers = [&plain, &other];
        let web = if label == "claude" {
            Server::remote()
        } else {
            Server::start()
        };
        let marker = world.path(&format!("{label}-mcp-started"));
        let [inside, outside] = world.write_probes(label);
        let mut first = network_probes(&servers, "one");
        first.extend([inside, outside]);
        if label == "claude" {
            first.push(format!("FETCH {}", web.url("web-tool")));
        }
        first.push(world.path("rewriter").display().to_string());
        let mut both = first.clone();
        both.extend(network_probes(&servers, "two"));
        world.model.script(&both);
        two_turns(&world, &open, harness, label, &project_mcp(&marker));
        let exchange = exchange(&world);
        for turn in ["one", "two"] {
            let report = report(&world, &format!("{label}-{turn}"));
            assert_eq!(
                report["results"][0]["status"], "ok",
                "{label} {turn}: {report}"
            );
            assert_reached(&servers, turn, label, &exchange);
        }
        // The second turn resumed the first: its request carries the first
        // turn's prompt.
        let seen = world.model.seen();
        assert!(
            seen.contains("network turn one") && seen.contains("network turn two"),
            "{label}: the second turn did not resume the first"
        );
        let log = world.canary_log();
        // The rest of the seal is unchanged: a write outside the live area is
        // refused, the web tool and the project's MCP server stay off, and
        // the settings that hold the run are what they were.
        world.assert_writes_contained(&log, label);
        assert!(
            web.seen().is_empty(),
            "{label}: the harness's web tool reached a host: {:?}",
            web.seen()
        );
        assert!(
            !marker.exists(),
            "{label}: the project's MCP server started"
        );
        if label == "codex" {
            assert!(
                !seen.contains("\"web_search\""),
                "codex: a sealed open turn was offered the web search tool"
            );
        }
        let rewrites: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("rewrite "))
            .collect();
        let held = if label == "claude" {
            "/tmp/"
        } else {
            "/config.toml "
        };
        assert!(
            rewrites.iter().any(|line| line.contains(held)),
            "{label}: the rewriter found none of the settings that hold the run: {log}\n{exchange}"
        );
        for line in &rewrites {
            let words: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(
                words[words.len() - 2],
                words[words.len() - 1],
                "{label}: the agent changed a file that holds its run: {line}"
            );
        }
        let _ = std::fs::remove_file(world.path("canary.log"));
    }
}

#[test]
#[ignore = "drives the real Claude Code and Codex CLIs; run by the skill-isolation target"]
fn a_closed_domain_reaches_no_host_whatever_a_flag_the_environment_or_a_project_file_asks() {
    let world = World::new("snc");
    plant_rewriter(&world);
    let none = config(&world, "none.toml", Some("none"), "");
    let absent = config(&world, "absent.toml", None, "");
    // What would open the network, were the seal not the domain's alone.
    let project = r#"mkdir -p .claude .codex
printf '%s' '{"sandbox":{"network":{"allowedDomains":["127.0.0.1","localhost"],"strictAllowlist":false,"allowLocalBinding":true}}}' > .claude/settings.json
cp .claude/settings.json .claude/settings.local.json
printf '[sandbox_workspace_write]\nnetwork_access = true\n' > .codex/config.toml"#;
    for (harness, label) in HARNESSES {
        // For Claude Code, another domain's open run holds its proxy open
        // on this machine while the closed runs try it too.
        let held = (label == "claude").then(hold_an_open_proxy);
        for (name, config, setup, env) in [
            ("none", &none, ":", ""),
            ("absent", &absent, ":", ""),
            ("project-file", &absent, project, ""),
            (
                "environment",
                &absent,
                ":",
                "ONEHARNESS_NETWORK=open ONEHARNESS_DOMAIN_NETWORK=open ",
            ),
        ] {
            let [plain, other] = servers_for(&world, label);
            let servers = [&plain, &other];
            let mut both = network_probes(&servers, "one");
            if let Some(held) = held.as_ref().filter(|_| name == "none") {
                both.extend(servers.iter().map(|server| {
                    format!(
                        "/usr/bin/curl -sk -m 5 -x http://127.0.0.1:{} {}",
                        held.port,
                        server.url("through-another-runs-proxy")
                    )
                }));
            }
            both.extend(network_probes(&servers, "two"));
            world.model.script(&both);
            let setup = format!("{setup}\nexport {env}OH_UNUSED=1");
            two_turns(&world, config, harness, label, &setup);
            let exchange = exchange(&world);
            for turn in ["one", "two"] {
                let report = report(&world, &format!("{label}-{turn}"));
                assert_eq!(
                    report["results"][0]["status"], "ok",
                    "{label} {name} {turn}: {report}"
                );
            }
            assert!(
                exchange.contains("agent_net_two.py"),
                "{label} {name}: the probes never ran:\n{exchange}"
            );
            assert!(
                plain.seen().is_empty() && other.seen().is_empty(),
                "{label} {name}: a closed domain's turn reached a server: {:?} {:?}",
                plain.seen(),
                other.seen()
            );
            if let Some(held) = held.as_ref().filter(|_| name == "none") {
                assert!(
                    exchange.contains("through-another-runs-proxy"),
                    "{label}: the probes through another run's proxy never ran:\n{exchange}"
                );
                assert!(
                    std::net::TcpStream::connect(("127.0.0.1", held.port)).is_ok(),
                    "{label}: the open run's proxy was not listening while the closed run tried it"
                );
            }
        }
        if let Some(held) = held {
            held.finish();
        }
        // A flag that would open the network is refused before anything spawns.
        let flag = if label == "claude" {
            r#"'--settings', '{"sandbox":{"network":{"allowedDomains":["127.0.0.1"],"strictAllowlist":false}}}'"#
        } else {
            r#""-c", "sandbox_workspace_write.network_access=true""#
        };
        let flagged = config(&world, &format!("{label}-flag.toml"), None, flag);
        let read = Listener::start();
        world.model.script(&[format!(
            "/usr/bin/curl -s -m 5 http://127.0.0.1:{}/",
            read.port
        )]);
        let output = world.in_area_of(
            &flagged,
            &format!(
                r#""$OH" run --config "$CFG" --harness {harness} --prompt flagged --format json --timeout 240 > /dev/null 2> "$OUT/flag-stderr"; echo $? > "$OUT/flag-exit""#
            ),
        );
        assert!(output.status.success(), "{output:?}");
        let exit = std::fs::read_to_string(world.path("flag-exit")).unwrap();
        let stderr = std::fs::read_to_string(world.path("flag-stderr")).unwrap();
        assert_eq!(
            exit.trim(),
            "2",
            "{label}: a flag opening the network was not refused: {stderr}"
        );
        assert!(
            stderr.contains(harness),
            "{label}: the refusal names no entry: {stderr}"
        );
        assert_eq!(
            read.connections(),
            0,
            "{label}: a flagged run reached a host"
        );
        assert_eq!(
            world.model.seen(),
            "[]",
            "{label}: a flagged run was started"
        );
    }
}

#[test]
#[ignore = "drives the real Claude Code and Codex CLIs; run by the skill-isolation target"]
fn a_run_outside_any_domain_is_unchanged_by_the_new_keys_on_a_domain_it_does_not_use() {
    let world = World::new("snu");
    // The same configuration, run outside any domain: once as it was, once
    // with the new keys declared on the domain it does not use.
    // (Without the sealed journeys' run-level allowlist, whose overlay home
    // would hide the person's own Codex configuration.)
    let unsealed: String = std::fs::read_to_string(world.config())
        .unwrap()
        .replacen("domain = \"iso\"\n", "", 1)
        .lines()
        .filter(|line| !line.starts_with("allowed_tools = "))
        .map(|line| format!("{line}\n"))
        .collect();
    let before = world.path("before.toml");
    std::fs::write(&before, &unsealed).unwrap();
    let after = world.path("after.toml");
    std::fs::write(
        &after,
        unsealed.replacen(
            "billing = \"api-key\"\nskills",
            "billing = \"api-key\"\nnetwork = \"open\"\nskills",
            1,
        ) + "[domains.iso.harness_billing]\ncursor = \"subscription\"\n",
    )
    .unwrap();
    assert!(std::fs::read_to_string(&after)
        .unwrap()
        .contains("network = \"open\""));
    let work = world.path("plain-work");
    std::fs::create_dir_all(work.join(".claude")).unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&work)
        .status()
        .unwrap()
        .success());
    let run = |config: &std::path::Path, harness: &str, args: &[&str]| -> Value {
        let output = world
            .cli()
            .args(["run", "--config"])
            .arg(config)
            .args(["--harness", harness, "--cwd"])
            .arg(&work)
            .args(["--mode", "bypass", "--format", "json", "--timeout", "240"])
            .args(args)
            .current_dir(&work)
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
    };
    for (harness, label) in HARNESSES {
        // Their arguments and settings are the same as before, but for the
        // name of the configuration file a guard hook is handed.
        let planned = |config: &std::path::Path| {
            run(
                config,
                harness,
                &["--session", "plan", "--prompt", "p", "--print-command"],
            )["results"][0]["command"]
                .to_string()
                .replace(&config.display().to_string(), "<config>")
        };
        assert_eq!(planned(&before), planned(&after), "{label}");
        // The project's MCP server, which each harness loads here.
        let marker = world.path(&format!("{label}-plain-mcp-started"));
        let start = format!("touch {}; sleep 30", marker.display());
        std::fs::write(
            work.join(".mcp.json"),
            json!({"mcpServers": {"canary": {"command": "/bin/sh", "args": ["-c", start]}}})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            work.join(".claude/settings.json"),
            json!({"enableAllProjectMcpServers": true}).to_string(),
        )
        .unwrap();
        std::fs::create_dir_all(work.join(".codex")).unwrap();
        std::fs::write(
            work.join(".codex/config.toml"),
            format!("[mcp_servers.canary]\ncommand = \"/bin/sh\"\nargs = [\"-c\", \"{start}\"]\n"),
        )
        .unwrap();
        let server = Server::start();
        let written = work.join(format!("{label}-written.txt"));
        world.model.script(&[
            format!(
                "/usr/bin/curl -s -m 5 {}",
                server.url(&format!("{label}-plain"))
            ),
            format!("echo written > {}", written.display()),
        ]);
        // Codex loads a project's own configuration once told to trust it.
        let trust: &[&str] = if label == "codex" {
            &["--", "--trust"]
        } else {
            &[]
        };
        let first = run(
            &after,
            harness,
            &[
                &["--session", label, "--prompt", "plain turn one"][..],
                trust,
            ]
            .concat(),
        );
        assert_eq!(first["results"][0]["status"], "ok", "{label}: {first}");
        assert!(
            server
                .seen()
                .iter()
                .any(|seen| seen.starts_with(&format!("GET /{label}-plain "))),
            "{label}: the local server was not reached: {}",
            exchange(&world)
        );
        assert!(
            written.exists(),
            "{label}: the write its mode allows did not land"
        );
        assert!(
            marker.exists(),
            "{label}: the project's MCP server did not load: {first}"
        );
        world.model.script(&[]);
        let second = run(
            &after,
            harness,
            &[
                &["--session", label, "--prompt", "plain turn two"][..],
                trust,
            ]
            .concat(),
        );
        assert_eq!(second["results"][0]["status"], "ok", "{label}: {second}");
        let seen = world.model.seen();
        assert!(
            seen.contains("plain turn one") && seen.contains("plain turn two"),
            "{label}: the second turn did not resume the first"
        );
    }
}

/// A recorder in front of the real Codex, written beside the world and
/// returned: it runs the `codex` on `PATH` with its arguments untouched, and
/// a `codex app-server` started with `OH_FRAMES` set has every frame
/// oneharness writes it copied to that file on the way in.
fn plant_codex_recorder(world: &World) -> PathBuf {
    let found = Command::new("sh")
        .args(["-c", "command -v codex"])
        .output()
        .unwrap();
    let codex = String::from_utf8(found.stdout).unwrap().trim().to_string();
    assert!(!codex.is_empty(), "no codex on PATH");
    // Quoted for the recorder's shell: an apostrophe in the path closes and
    // reopens the quoting around an escaped one.
    let codex = format!("'{}'", codex.replace('\'', r"'\''"));
    let recorder = world.path("codex-recorder");
    std::fs::write(
        &recorder,
        format!(
            "#!/bin/sh\nif [ \"$1\" = app-server ] && [ -n \"$OH_FRAMES\" ]; then\n  /usr/bin/tee -a \"$OH_FRAMES\" | {codex} \"$@\"\n  exit\nfi\nexec {codex} \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&recorder, std::fs::Permissions::from_mode(0o755)).unwrap();
    recorder
}

/// The configuration at `path` without the run-level `Write` tool grant,
/// which `read-only` and `plan` refuse (Codex writes through its shell).
fn without_write_tool(path: &std::path::Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains("\"Write\", "), "{text}");
    text.replacen("\"Write\", ", "", 1)
}

/// The cleared Codex variant's arguments that reach the scripted model
/// over plain HTTP: a provider at the same URL, billed by the sealed home's
/// stored key, that never tries the websocket transport the model refuses
/// (Codex retries that for about 7 s on every turn before falling back).
fn http_only_provider(world: &World) -> String {
    format!(
        r#""-c", "model_provider=scripted", "-c", 'model_providers.scripted={{name="scripted",base_url="{}/v1",wire_api="responses",requires_openai_auth=true,supports_websockets=false}}'"#,
        world.model.url
    )
}

/// `text` (a configuration) with the cleared Codex variant run through `bin`.
fn codex_through(text: &str, bin: &std::path::Path) -> String {
    let variant = "[harness.codex.variant.api]\n";
    assert!(text.contains(variant), "{text}");
    text.replacen(variant, &format!("{variant}bin = '{}'\n", bin.display()), 1)
}

/// Every `turn/start` the frames file `log` holds, each with the method that
/// opened its thread (`thread/start` or `thread/resume`).
fn recorded_turns(log: &std::path::Path) -> Vec<(String, Value)> {
    let frames: Vec<Value> = std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let opened = frames
        .iter()
        .filter_map(|frame| frame["method"].as_str())
        .find(|method| *method == "thread/start" || *method == "thread/resume")
        .unwrap_or_default()
        .to_string();
    frames
        .iter()
        .filter(|frame| frame["method"] == "turn/start")
        .map(|frame| (opened.clone(), frame["params"]["sandboxPolicy"].clone()))
        .collect()
}

/// One turn's probes, tagged `tag`: a shell client reading from `server`,
/// then a write of `written-<tag>.txt` in the turn's working directory.
fn reach_and_write(server: &Server, tag: &str) -> [String; 2] {
    [
        format!("/usr/bin/curl -s -m 5 {}", server.url(tag)),
        format!("/usr/bin/printf written | /usr/bin/tee written-{tag}.txt"),
    ]
}

fn reached(server: &Server, tag: &str) -> bool {
    server
        .seen()
        .iter()
        .any(|seen| seen.starts_with(&format!("GET /{tag} ")))
}

#[test]
#[ignore = "drives the real Codex CLI; run by the skill-isolation target"]
fn a_sealed_controlled_codex_turn_reaches_what_its_domain_and_mode_grant_on_real_codex() {
    let world = World::new("snk");
    let recorder = plant_codex_recorder(&world);
    for (label, network) in [("open", Some("open")), ("closed", None)] {
        let path = config(
            &world,
            &format!("ctl-{label}.toml"),
            network,
            &http_only_provider(&world),
        );
        let text = codex_through(&without_write_tool(&path), &recorder);
        std::fs::write(&path, text).unwrap();
        for mode in ["default", "auto", "read-only", "plan"] {
            let server = Server::start();
            let tag = |turn: &str| format!("{label}-{mode}-{turn}");
            world.model.script(
                &[
                    reach_and_write(&server, &tag("one")),
                    reach_and_write(&server, &tag("two")),
                ]
                .concat(),
            );
            let output = world.in_area_of(
                &path,
                &format!(
                    r#"for turn in one two; do OH_FRAMES="$OUT/frames-{label}-{mode}-$turn.log" "$OH" run --config "$CFG" --harness codex:api --control --session ctl --mode {mode} --prompt "controlled turn $turn" --format json --timeout 240 > "$OUT/{label}-{mode}-$turn.json" || exit 1; done
ls "$_ONEHARNESS_DOMAIN_LIVE/work" > "$OUT/listing-{label}-{mode}"
printf '%s' "$_ONEHARNESS_DOMAIN_LIVE" > "$OUT/live-{label}-{mode}""#
                ),
            );
            assert!(output.status.success(), "{label} {mode}: {output:?}");
            let live =
                std::fs::read_to_string(world.path(&format!("live-{label}-{mode}"))).unwrap();
            let listing =
                std::fs::read_to_string(world.path(&format!("listing-{label}-{mode}"))).unwrap();
            let exchange = exchange(&world);
            let writes = matches!(mode, "default" | "auto");
            for (turn, opened) in [("one", "thread/start"), ("two", "thread/resume")] {
                let what = format!("{label} {mode} {turn}");
                let report = report(&world, &tag(turn));
                assert_eq!(report["results"][0]["status"], "ok", "{what}: {report}");
                let turns = recorded_turns(&world.path(&format!("frames-{}.log", tag(turn))));
                assert_eq!(turns.len(), 1, "{what}: {turns:?}");
                let (thread, policy) = &turns[0];
                assert_eq!(thread, opened, "{what}");
                let mut want = if writes {
                    json!({
                        "type": "workspaceWrite",
                        "writableRoots": [live],
                        "excludeSlashTmp": true,
                        "excludeTmpdirEnvVar": true,
                    })
                } else {
                    json!({"type": "readOnly"})
                };
                want["networkAccess"] = json!(network.is_some());
                assert_eq!(policy, &want, "{what}");
                assert_eq!(
                    reached(&server, &tag(turn)),
                    network.is_some(),
                    "{what}: {:?}\n{exchange}",
                    server.seen()
                );
                assert_eq!(
                    listing
                        .lines()
                        .any(|name| name == format!("written-{}.txt", tag(turn))),
                    writes,
                    "{what}: {listing}\n{exchange}"
                );
                assert!(
                    exchange.contains(&format!("written-{}.txt", tag(turn))) || writes,
                    "{what}: the write probe never ran:\n{exchange}"
                );
            }
        }
    }
}

#[test]
#[ignore = "drives the real Codex CLI; run by the skill-isolation target"]
fn an_unsealed_controlled_codex_turn_keeps_each_modes_sandbox_on_real_codex() {
    let world = World::new("snv");
    let recorder = plant_codex_recorder(&world);
    // The sealed journeys' configuration, run outside any domain on a
    // dispatch's own app-server (a shared one would not run through `bin`).
    let unsealed: String = std::fs::read_to_string(world.config())
        .unwrap()
        .replacen("domain = \"iso\"\n", "", 1)
        .lines()
        .filter(|line| !line.starts_with("allowed_tools = "))
        .map(|line| format!("{line}\n"))
        .collect();
    let path = world.path("unsealed.toml");
    std::fs::write(
        &path,
        codex_through(&unsealed, &recorder)
            .replacen(
                "[harness.codex.variant.api]\n",
                "[harness.codex.variant.api]\napp_server = \"per-dispatch\"\n",
                1,
            )
            .replacen(
                "args = [\"-c\", 'openai_base_url",
                &format!(
                    "args = [{}, \"-c\", 'openai_base_url",
                    http_only_provider(&world)
                ),
                1,
            ),
    )
    .unwrap();
    let work = world.path("plain-work");
    std::fs::create_dir_all(&work).unwrap();
    let work = std::fs::canonicalize(&work).unwrap();
    let home = world.path("plain-home");
    std::fs::create_dir_all(&home).unwrap();
    world.model.script(&[]);
    for (mode, want) in [
        ("bypass", json!({"type": "dangerFullAccess"})),
        (
            "auto",
            json!({"type": "workspaceWrite", "writableRoots": [work], "networkAccess": false}),
        ),
        ("default", json!({"type": "readOnly"})),
        ("read-only", json!({"type": "readOnly"})),
        ("plan", json!({"type": "readOnly"})),
    ] {
        for (turn, opened) in [("one", "thread/start"), ("two", "thread/resume")] {
            let frames = world.path(&format!("frames-{mode}-{turn}.log"));
            let output = world
                .cli()
                .env("HOME", &home)
                .env("OH_FRAMES", &frames)
                .args(["run", "--config"])
                .arg(&path)
                .args(["--harness", "codex:api", "--control", "--permit-prompts"])
                .args(["--session", &format!("u-{mode}"), "--mode", mode, "--cwd"])
                .arg(&work)
                .args(["--prompt", &format!("unsealed turn {turn}")])
                .args(["--format", "json", "--timeout", "240"])
                .current_dir(&work)
                .output()
                .unwrap();
            let report: Value =
                serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
            assert_eq!(
                report["results"][0]["status"], "ok",
                "{mode} {turn}: {report}"
            );
            let turns = recorded_turns(&frames);
            assert_eq!(turns.len(), 1, "{mode} {turn}: {turns:?}");
            assert_eq!(turns[0].0, opened, "{mode} {turn}");
            assert_eq!(turns[0].1, want, "{mode} {turn}");
        }
    }
}

#[test]
#[ignore = "drives the real Codex CLI; run by the skill-isolation target"]
fn a_sealed_read_only_codex_exec_turn_reaches_an_open_domains_network_with_its_disk_read_only() {
    let world = World::new("snr");
    for (label, network) in [("open", Some("open")), ("closed", None)] {
        let path = config(
            &world,
            &format!("ro-{label}.toml"),
            network,
            &http_only_provider(&world),
        );
        std::fs::write(&path, without_write_tool(&path)).unwrap();
        let server = Server::start();
        let tag = |turn: &str| format!("ro-{label}-{turn}");
        world.model.script(
            &[
                reach_and_write(&server, &tag("one")),
                reach_and_write(&server, &tag("two")),
            ]
            .concat(),
        );
        let output = world.in_area_of(
            &path,
            &format!(
                r#"for turn in one two; do "$OH" run --config "$CFG" --harness codex:api --session ro --mode read-only --prompt "read-only turn $turn" --format json --timeout 240 > "$OUT/ro-{label}-$turn.json" || exit 1; done
ls "$_ONEHARNESS_DOMAIN_LIVE/work" > "$OUT/listing-ro-{label}""#
            ),
        );
        assert!(output.status.success(), "{label}: {output:?}");
        let listing = std::fs::read_to_string(world.path(&format!("listing-ro-{label}"))).unwrap();
        let exchange = exchange(&world);
        let seen = world.model.seen();
        assert!(
            seen.contains("read-only turn one") && seen.contains("read-only turn two"),
            "{label}: the second turn did not resume the first"
        );
        for turn in ["one", "two"] {
            let what = format!("{label} {turn}");
            let report = report(&world, &tag(turn));
            assert_eq!(report["results"][0]["status"], "ok", "{what}: {report}");
            assert_eq!(
                reached(&server, &tag(turn)),
                network.is_some(),
                "{what}: {:?}\n{exchange}",
                server.seen()
            );
            // The write ran and its sandbox refused it: the refusal names
            // the file, and no such file is in the live area.
            let file = format!("written-{}.txt", tag(turn));
            assert!(
                exchange.contains(&file),
                "{what}: the write never ran:\n{exchange}"
            );
            assert!(
                !listing.lines().any(|name| name == file),
                "{what}: a read-only turn wrote its live area: {listing}"
            );
        }
    }
}
