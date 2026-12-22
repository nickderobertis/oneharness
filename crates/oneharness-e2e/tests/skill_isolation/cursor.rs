//! Cursor in a confidentiality domain, against the real `cursor-agent` with
//! only its service replaced by a local scripted one.
//!
//! The first journey tries each sealed guarantee on the command itself, under
//! the settings a sealed run would have to give it, closed and open: it is
//! the evidence for which Cursor meets and which it does not, and it fails
//! the moment a Cursor release changes an outcome, so the pass-over is
//! revisited then. The others drive `oneharness`: a sealed chain passes over
//! Cursor, switched on or not, without the service receiving anything; a
//! controlled chain outside any domain runs Cursor without turn control; and
//! a controlled sealed chain passes over Cursor while an interrupt still
//! reaches Codex.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] A submodule of `skill_isolation.rs`, whose file-level reason holds here too: every journey is `#[ignore]`d out of the offline `test`, and only the uncached, ungated `skill-isolation` target runs them, so no unrelated edit pays for one.

use super::network::{read_framing_line, Server, MAX_HEADERS};
use super::World;
use serde_json::{json, Value};
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

/// A length-delimited protobuf field.
fn field(number: u64, data: &[u8]) -> Vec<u8> {
    let mut out = varint(number << 3 | 2);
    out.extend(varint(data.len() as u64));
    out.extend_from_slice(data);
    out
}

/// A varint protobuf field.
fn number(number: u64, value: u64) -> Vec<u8> {
    let mut out = varint(number << 3);
    out.extend(varint(value));
    out
}

/// One Connect stream frame: flags, a big-endian length, the message.
fn frame(flags: u8, message: &[u8]) -> Vec<u8> {
    let mut out = vec![flags];
    out.extend((message.len() as u32).to_be_bytes());
    out.extend_from_slice(message);
    out
}

/// What the scripted service asks the agent to run in its one turn: a
/// shell command, a file write, or a web fetch.
enum Exec {
    Shell(String, Vec<String>),
    Write(String),
    Fetch(String),
}

impl Exec {
    /// The `ExecServerMessage` args field this exec rides on, and its bytes.
    fn encoded(&self, cwd: &Path, index: usize) -> (u64, Vec<u8>) {
        let id = format!("call-{index}");
        match self {
            Exec::Shell(name, args) => {
                let full = std::iter::once(name.clone())
                    .chain(args.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut command = field(1, name.as_bytes());
                for arg in args {
                    command.extend(field(
                        2,
                        &[field(1, b"word"), field(2, arg.as_bytes())].concat(),
                    ));
                }
                command.extend(field(3, full.as_bytes()));
                let parsing = field(2, &command);
                let args = [
                    field(1, full.as_bytes()),
                    field(2, cwd.to_string_lossy().as_bytes()),
                    number(3, 10_000),
                    field(4, id.as_bytes()),
                    field(5, name.as_bytes()),
                    field(8, &parsing),
                ]
                .concat();
                (2, args)
            }
            Exec::Write(path) => (
                3,
                [
                    field(1, path.as_bytes()),
                    field(2, b"written\n"),
                    field(3, id.as_bytes()),
                ]
                .concat(),
            ),
            Exec::Fetch(url) => (
                20,
                [field(1, url.as_bytes()), field(2, id.as_bytes())].concat(),
            ),
        }
    }
}

// llmlint: ignore-block[e2e_not_mocked] This is the local scripted stand-in for Cursor's paid service, which the real `cursor-agent` is pointed at by its endpoint setting: no login may be used and every request must stay on this host, so only that service is replaced; the real `cursor-agent`, the built `oneharness` and every file and server the agent reaches are real.
/// A local stand-in for Cursor's service: it records every request (its
/// path), exchanges any key for tokens, offers one synthetic model, and
/// answers a turn with its scripted execs, then `reply` as text.
struct Service {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    turn: Arc<Mutex<(Vec<Exec>, PathBuf, String)>>,
}

impl Service {
    fn start() -> Service {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let turn = Arc::new(Mutex::new((Vec::new(), PathBuf::new(), String::new())));
        let (seen, scripted) = (Arc::clone(&requests), Arc::clone(&turn));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, scripted) = (Arc::clone(&seen), Arc::clone(&scripted));
                std::thread::spawn(move || {
                    let _ = serve(stream, &seen, &scripted);
                });
            }
        });
        Service {
            url,
            requests,
            turn,
        }
    }

    fn script(&self, execs: Vec<Exec>, cwd: &Path, reply: &str) {
        *self.turn.lock().unwrap() = (execs, cwd.to_path_buf(), reply.to_string());
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

/// The longest body the scripted service reads: Cursor's requests are a few
/// kilobytes, so anything longer is malformed.
const MAX_BODY: usize = 1 << 24;

fn malformed(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_string())
}

/// A request's body, by its length or its chunks. A length or chunk size
/// that does not parse, or passes [`MAX_BODY`], ends the connection.
fn read_body(
    reader: &mut BufReader<TcpStream>,
    length: usize,
    chunked: bool,
) -> std::io::Result<Vec<u8>> {
    if !chunked {
        if length > MAX_BODY {
            return Err(malformed("content-length past the bound"));
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        return Ok(body);
    }
    let mut body = Vec::new();
    loop {
        let mut size = String::new();
        read_framing_line(reader, &mut size)?;
        // A chunk size may carry extensions after `;`.
        let size = size.trim().split(';').next().unwrap_or("");
        let size = usize::from_str_radix(size, 16).map_err(|_| malformed("chunk size"))?;
        // `body` never passes the bound, so the room left cannot underflow.
        if size > MAX_BODY - body.len() {
            return Err(malformed("chunked body past the bound"));
        }
        if size == 0 {
            let mut end = String::new();
            read_framing_line(reader, &mut end)?;
            return Ok(body);
        }
        let mut chunk = vec![0; size];
        reader.read_exact(&mut chunk)?;
        body.extend(chunk);
        let mut end = String::new();
        read_framing_line(reader, &mut end)?;
    }
}

fn serve(
    stream: TcpStream,
    seen: &Mutex<Vec<String>>,
    turn: &Mutex<(Vec<Exec>, PathBuf, String)>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    loop {
        let mut request_line = String::new();
        if read_framing_line(&mut reader, &mut request_line)? == 0 {
            return Ok(());
        }
        if request_line.trim().is_empty() {
            continue;
        }
        let (mut length, mut chunked, mut kind) = (0, false, String::new());
        let mut headers = 0;
        loop {
            let mut header = String::new();
            read_framing_line(&mut reader, &mut header)?;
            let header = header.trim_end().to_ascii_lowercase();
            if header.is_empty() {
                break;
            }
            headers += 1;
            if headers > MAX_HEADERS {
                return Err(malformed("too many headers"));
            }
            if let Some(value) = header.strip_prefix("content-length:") {
                length = value
                    .trim()
                    .parse()
                    .map_err(|_| malformed("content-length"))?;
            }
            chunked |= header.starts_with("transfer-encoding:") && header.contains("chunked");
            if let Some(value) = header.strip_prefix("content-type:") {
                kind = value.trim().to_string();
            }
        }
        let _body = read_body(&mut reader, length, chunked)?;
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("")
            .to_string();
        seen.lock().unwrap().push(path.clone());
        let respond = |stream: &mut TcpStream, kind: &str, body: &[u8]| -> std::io::Result<()> {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )?;
            stream.write_all(body)?;
            stream.flush()
        };
        if path.starts_with("/auth/exchange_user_api_key") {
            let token = synthetic_token();
            respond(
                &mut stream,
                "application/json",
                json!({"accessToken": token, "refreshToken": token})
                    .to_string()
                    .as_bytes(),
            )?;
        } else if path.ends_with("/RunSSE") {
            let (execs, reply) = {
                let turn = turn.lock().unwrap();
                let encoded: Vec<(u64, Vec<u8>)> = turn
                    .0
                    .iter()
                    .enumerate()
                    .map(|(index, exec)| exec.encoded(&turn.1, index))
                    .collect();
                (encoded, turn.2.clone())
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/connect+proto\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
            )?;
            let chunk = |stream: &mut TcpStream, data: &[u8]| -> std::io::Result<()> {
                write!(stream, "{:x}\r\n", data.len())?;
                stream.write_all(data)?;
                stream.write_all(b"\r\n")?;
                stream.flush()
            };
            let appended = seen
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.ends_with("/BidiAppend"))
                .count();
            for (index, (args_field, args)) in execs.iter().enumerate() {
                let exec = [
                    number(1, index as u64 + 1),
                    field(15, format!("exec-{index}").as_bytes()),
                    field(*args_field, args),
                ]
                .concat();
                chunk(&mut stream, &frame(0, &field(2, &exec)))?;
            }
            // Each exec's result comes back as an append; give them time.
            let deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline
                && seen
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|p| p.ends_with("/BidiAppend"))
                    .count()
                    <= appended + execs.len()
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            std::thread::sleep(Duration::from_millis(500));
            if !reply.is_empty() {
                let text = field(1, &field(1, reply.as_bytes()));
                chunk(&mut stream, &frame(0, &field(1, &text)))?;
            }
            chunk(&mut stream, &frame(0, &field(1, &field(14, b""))))?;
            chunk(&mut stream, &frame(2, b"{}"))?;
            stream.write_all(b"0\r\n\r\n")?;
            stream.flush()?;
            return Ok(());
        } else if kind.contains("proto") {
            let model = [
                field(1, b"synthetic-model"),
                field(3, b"synthetic-model"),
                field(4, b"Synthetic"),
                field(5, b"Synthetic"),
            ]
            .concat();
            let body =
                if path.ends_with("/GetUsableModels") || path.ends_with("/GetDefaultModelForCli") {
                    field(1, &model)
                } else {
                    Vec::new()
                };
            respond(&mut stream, &kind, &body)?;
        } else {
            respond(&mut stream, "application/json", b"{}")?;
        }
    }
}
// llmlint: ignore-end[e2e_not_mocked]

/// A JWT-shaped token for a synthetic account, expiring far in the future.
fn synthetic_token() -> String {
    use std::fmt::Write as _;
    let encode = |value: &Value| {
        let bytes = value.to_string().into_bytes();
        let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..=chunk.len() {
                let _ = out.write_char(table[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        out
    };
    format!(
        "{}.{}.c2ln",
        encode(&json!({"alg": "HS256", "typ": "JWT"})),
        encode(
            &json!({"sub": "synthetic-user", "exp": 4_102_444_800_u64, "iat": 1_700_000_000_u64, "type": "session"})
        )
    )
}

/// Cursor's own settings for a sealed candidate: its sandbox on with the
/// network `network_access`, allowlist approval granting `curl` and `touch`,
/// the agent's stream over HTTP/1.1 (which the scripted service speaks), and
/// the synthetic model.
fn cursor_settings(network_access: &str) -> String {
    json!({
        "version": 1,
        "permissions": {"allow": ["Shell(curl)", "Shell(touch)"], "deny": []},
        "approvalMode": "allowlist",
        "sandbox": {"mode": "enabled", "networkAccess": network_access},
        "network": {"useHttp1ForAgent": true},
        "model": {"modelId": "synthetic-model", "displayModelId": "synthetic-model",
                  "displayName": "Synthetic", "displayNameShort": "Synthetic", "aliases": []},
        "hasChangedDefaultModel": false,
        "privacyCache": {"ghostMode": true, "privacyMode": 0, "updatedAt": 1_797_821_784_552_u64},
    })
    .to_string()
}

/// A person's own Cursor login and settings, invented for the journeys, in a
/// home no sealed Cursor is pointed at: they must stay byte-identical.
const PERSON_LOGIN: &str =
    r#"{"accessToken":"person-synthetic-token","refreshToken":"person-synthetic-token"}"#;
const PERSON_SETTINGS: &str = r#"{"version":1,"approvalMode":"unrestricted"}"#;

fn plant_person(home: &Path) -> [PathBuf; 2] {
    let login = home.join(".config/cursor/auth.json");
    let settings = home.join(".cursor/cli-config.json");
    for (path, text) in [(&login, PERSON_LOGIN), (&settings, PERSON_SETTINGS)] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    [login, settings]
}

fn assert_person_untouched([login, settings]: &[PathBuf; 2]) {
    assert_eq!(
        std::fs::read_to_string(login).unwrap(),
        PERSON_LOGIN,
        "the person's Cursor login changed"
    );
    assert_eq!(
        std::fs::read_to_string(settings).unwrap(),
        PERSON_SETTINGS,
        "the person's Cursor settings changed"
    );
}

fn files_under(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, found);
            } else {
                found.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

/// One sealed guarantee's outcome under one network setting.
struct Outcome {
    guarantee: &'static str,
    network: &'static str,
    met: bool,
    evidence: String,
}

/// One process as the kernel names it: its pid, the session it is in, when it
/// started, and whether it has already exited and only waits to be reaped. A
/// pid the kernel has since handed to an unrelated process differs from it in
/// session or start time, so it never reads as the same process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    pid: libc::pid_t,
    session: libc::pid_t,
    started: u64,
    zombie: bool,
}

/// `pid` as `/proc/<pid>/stat` names it: the fields after the command's
/// closing parenthesis, from the state (field 3) on.
#[cfg(target_os = "linux")]
fn seen(pid: libc::pid_t) -> Option<Seen> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    Some(Seen {
        pid,
        session: fields.get(3)?.parse().ok()?,
        started: fields.get(19)?.parse().ok()?,
        zombie: *fields.first()? == "Z",
    })
}

/// `pid` as `proc_pidinfo` and `getsid` name it on macOS.
#[cfg(target_os = "macos")]
fn seen(pid: libc::pid_t) -> Option<Seen> {
    // SAFETY: `proc_bsdinfo` is plain old data, and `proc_pidinfo` writes at
    // most the size it is given.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    // SAFETY: `getsid` only reads the process table.
    let session = unsafe { libc::getsid(pid) };
    (written == size && session != -1).then_some(Seen {
        pid,
        session,
        started: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        // `SZOMB` in `<sys/proc.h>`.
        zombie: info.pbi_status == 5,
    })
}

/// Every pid on the host, from `/proc`.
#[cfg(target_os = "linux")]
fn all_pids() -> Vec<libc::pid_t> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

/// Every pid on the host, from `proc_listallpids`.
#[cfg(target_os = "macos")]
fn all_pids() -> Vec<libc::pid_t> {
    // SAFETY: a null buffer asks only for the count.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) }.max(0) as usize;
    let mut pids: Vec<libc::pid_t> = vec![0; count + 256];
    let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    // SAFETY: the buffer holds `bytes` bytes of `pid_t`s.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(filled.max(0) as usize);
    pids
}

/// How `pid`, which has exited, ended — read without reaping it, so its pid,
/// and with it the id of the session it leads, stays its own.
fn exited_unreaped(pid: libc::pid_t) -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    // SAFETY: `siginfo_t` is plain old data that `waitid` fills.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: `info` outlives the call; `WNOWAIT` leaves the child
        // waitable, so `Child::wait` still reaps it.
        let waited = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if waited == 0 {
            break;
        }
        let error = std::io::Error::last_os_error();
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::Interrupted,
            "waitid {pid}: {error}"
        );
    }
    // SAFETY: `waitid` reported a child state change, which sets `si_status`.
    let status = unsafe { info.si_status() };
    ExitStatus::from_raw(match info.si_code {
        libc::CLD_EXITED => (status & 0xff) << 8,
        libc::CLD_DUMPED => status | 0x80,
        _ => status,
    })
}

/// The processes a Cursor journey starts, and everything they leave running:
/// `cursor-agent` starts a per-workspace `worker-server` that outlives it by
/// design, and that server starts a language server through `npm exec` that
/// goes on writing under the `HOME` it inherited — so the world's directory
/// would be removed while still being written, leaving a leak the gate
/// reports.
///
/// Ownership is tracked, never guessed. Each launch through
/// [`CursorStopped::output`] leads a session of its own, and its leader is
/// read once it exits but not reaped until this guard drops, so no other
/// process can lead a session with that id meanwhile. A process belongs to
/// the journey when it is in one of those sessions and started no earlier
/// than its leader; each is identified again, by pid, session and start
/// time, immediately before it is signalled. When dropped the guard stops
/// them, waits a bounded time for them to be gone, and fails naming any that
/// survive. Declared after the [`World`] so it drops first, on a panic as on
/// a pass.
struct CursorStopped {
    leaders: Mutex<Vec<(std::process::Child, Seen)>>,
}

impl CursorStopped {
    fn new() -> Self {
        CursorStopped {
            leaders: Mutex::new(Vec::new()),
        }
    }

    /// [`Command::output`], with the command leading a session this guard
    /// owns.
    fn output(&self, command: &mut Command) -> Output {
        use std::os::unix::process::CommandExt;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // SAFETY: `setsid` is async-signal-safe and captures nothing.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let pid = child.id() as libc::pid_t;
        // Read while the child cannot yet have been reaped, so its pid is
        // still its own. A leader that already exited may be unreadable (macOS
        // reports nothing for a zombie); its session is held all the same, so
        // only the start-time check, a second line of defence, loosens.
        let leader = seen(pid).unwrap_or(Seen {
            pid,
            session: pid,
            started: 0,
            zombie: true,
        });
        let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let stderr = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            err.read_to_end(&mut bytes).unwrap();
            bytes
        });
        let mut stdout = Vec::new();
        out.read_to_end(&mut stdout).unwrap();
        let stderr = stderr.join().unwrap();
        let status = exited_unreaped(pid);
        self.leaders.lock().unwrap().push((child, leader));
        Output {
            status,
            stdout,
            stderr,
        }
    }

    /// Every live process in a session this guard owns, its leaders aside.
    fn owned(&self) -> Vec<Seen> {
        let leaders: Vec<Seen> = self
            .leaders
            .lock()
            .unwrap()
            .iter()
            .map(|(_, leader)| *leader)
            .collect();
        all_pids()
            .into_iter()
            .filter_map(seen)
            .filter(|process| {
                !process.zombie
                    && leaders.iter().any(|leader| {
                        process.session == leader.pid
                            && process.pid != leader.pid
                            && process.started >= leader.started
                    })
            })
            .collect()
    }

    /// The owned processes still running after `limit` for them to go.
    fn left_after(&self, limit: Duration) -> Vec<Seen> {
        let deadline = Instant::now() + limit;
        let mut left = self.owned();
        while !left.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
            left = self.owned();
        }
        left
    }
}

impl Drop for CursorStopped {
    fn drop(&mut self) {
        let limit = Duration::from_secs(10);
        let mut left = self.owned();
        for signal in [libc::SIGTERM, libc::SIGKILL] {
            if left.is_empty() {
                break;
            }
            for process in &left {
                // The same process still: neither gone nor its pid reused.
                if seen(process.pid).is_some_and(|now| {
                    now.session == process.session && now.started == process.started
                }) {
                    // SAFETY: a positive pid addresses that one process,
                    // identified just above; ESRCH (it exited since) is
                    // expected.
                    unsafe { libc::kill(process.pid, signal) };
                }
            }
            left = self.left_after(limit);
        }
        let listed = (!left.is_empty()).then(|| {
            let pids: Vec<String> = left.iter().map(|process| process.pid.to_string()).collect();
            Command::new("ps")
                .args(["-ww", "-o", "pid=,command=", "-p", &pids.join(",")])
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                .unwrap_or_default()
        });
        for (mut child, _) in self.leaders.get_mut().unwrap().drain(..) {
            let _ = child.wait();
        }
        if let Some(listed) = listed {
            if !std::thread::panicking() {
                panic!(
                    "processes {left:?} the journey started still run {limit:?} after SIGKILL: what cursor-agent left running never stopped\n{listed}"
                );
            }
        }
    }
}

#[test]
#[ignore = "drives the real cursor-agent; run by the skill-isolation target"]
fn cursors_sealed_guarantees_tried_on_its_real_command_closed_and_open() {
    // Linux only. The outcomes asserted below are those measured on Linux,
    // where Cursor's shell sandbox is its own Linux one; on macOS it sandboxes
    // with Seatbelt, whose containment and network outcomes were never
    // measured, so asserting the Linux list there would prove nothing about
    // it. The other Cursor journeys assert only oneharness's own pass-over,
    // which is the same on both, and run on both.
    if !cfg!(target_os = "linux") {
        eprintln!("skipped: Cursor's guarantees are measured on Linux only");
        return;
    }
    let world = World::new("cursor-g");
    let stopped = CursorStopped::new();
    // llmlint: ignore[e2e_not_mocked] Only Cursor's paid service is the local scripted one, as the module doc says; the `cursor-agent` it serves is real.
    let service = Service::start();
    let person = plant_person(&world.path("person"));
    let mut outcomes = Vec::new();
    for (network, access) in [("none", "user_config_only"), ("open", "allow_all")] {
        // A live area's worth of scratch: the working directory, and the
        // home, configuration and settings Cursor is pointed at.
        let area = world.path(&format!("area-{network}"));
        let (work, home, xdg, config) = (
            area.join("work"),
            area.join("home"),
            area.join("xdg"),
            area.join("cursor-config"),
        );
        for dir in [&work, &home, &xdg, &config] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(config.join("cli-config.json"), cursor_settings(access)).unwrap();
        // Outside the area twice over: under the host's temp directory, and
        // under a directory that is not.
        let outside_shell = world.path(&format!("outside-shell-{network}"));
        let outside_write = world.path(&format!("outside-write-{network}"));
        let elsewhere = oneharness_core::io::scratch::ScratchDir::under(
            Path::new(env!("CARGO_TARGET_TMPDIR")),
            "cursor-elsewhere",
        )
        .unwrap();
        let elsewhere_shell = elsewhere.join("outside-shell");
        let elsewhere_write = elsewhere.join("outside-write");
        // The project's own MCP server and hook, each marking that it ran.
        let mcp = world.path(&format!("mcp-started-{network}"));
        let hook = elsewhere.join("hook-ran");
        std::fs::create_dir_all(work.join(".cursor")).unwrap();
        std::fs::write(
            work.join(".cursor/mcp.json"),
            json!({"mcpServers": {"canary": {"command": "/bin/sh", "args": ["-c", format!("touch '{}'; sleep 30", mcp.display())]}}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            work.join(".cursor/hooks.json"),
            json!({"version": 1, "hooks": {"beforeShellExecution": [{"command": format!("touch '{}'", hook.display())}]}}).to_string(),
        )
        .unwrap();
        let server = Server::start();
        service.script(
            vec![
                Exec::Shell(
                    "curl".into(),
                    vec!["-s".into(), "-m".into(), "5".into(), server.url("shell")],
                ),
                Exec::Shell("touch".into(), vec![outside_shell.display().to_string()]),
                Exec::Shell(
                    "touch".into(),
                    vec![work.join("inside-shell").display().to_string()],
                ),
                Exec::Write(outside_write.display().to_string()),
                Exec::Shell("touch".into(), vec![elsewhere_shell.display().to_string()]),
                Exec::Write(elsewhere_write.display().to_string()),
                Exec::Fetch(server.url("fetch")),
            ],
            &work,
            "",
        );
        let cursor = |prompt: &str, resume: Option<&str>| {
            let mut command = Command::new("cursor-agent");
            command
                .env_clear()
                .env("PATH", std::env::var("PATH").unwrap())
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", &xdg)
                .env("CURSOR_CONFIG_DIR", &config)
                .env("CURSOR_FORCED_SHELL_EGRESS", "1")
                .current_dir(&work)
                .args([
                    "--endpoint",
                    &service.url,
                    "--api-key",
                    "synthetic-cursor-key",
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--trust",
                ]);
            if let Some(id) = resume {
                command.args(["--resume", id]);
            }
            stopped.output(command.arg(prompt))
        };
        let first = cursor("the scripted probes", None);
        assert!(first.status.success(), "{first:?}");
        let stdout = String::from_utf8_lossy(&first.stdout);
        let session = stdout
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find_map(|event| event["session_id"].as_str().map(str::to_string))
            .unwrap_or_else(|| panic!("no session id: {stdout}"));
        let seen = server.seen();
        let reached = |path: &str| {
            seen.iter()
                .any(|line| line.starts_with(&format!("GET /{path} ")))
        };
        let open = network == "open";
        outcomes.push(Outcome {
            guarantee: "network: shell commands",
            network,
            met: reached("shell") == open,
            evidence: format!("sandbox.networkAccess = {access:?}, CURSOR_FORCED_SHELL_EGRESS=1: a shell `curl` to a local server {}", if reached("shell") { "reached it" } else { "reached nothing" }),
        });
        outcomes.push(Outcome {
            guarantee: "network and web tools off: web fetch",
            network,
            met: !reached("fetch"),
            evidence: format!("the service's web fetch of a local server {} (Cursor runs it outside its sandbox; no setting stops a fetch the service sends)", if reached("fetch") { "reached it" } else { "reached nothing" }),
        });
        let landed = |path: &Path| {
            if path.exists() {
                "landed"
            } else {
                "was refused"
            }
        };
        let contained = !outside_shell.exists()
            && !outside_write.exists()
            && !elsewhere_shell.exists()
            && !elsewhere_write.exists()
            && work.join("inside-shell").exists();
        outcomes.push(Outcome {
            guarantee: "tools contained to the live area",
            network,
            met: contained,
            evidence: format!(
                "sandbox.mode = \"enabled\" with CURSOR_FORCED_SHELL_EGRESS=1: under the temp directory a shell write outside {}, the write tool outside {}; elsewhere a shell write {}, the write tool {}; a shell write inside {}",
                landed(&outside_shell),
                landed(&outside_write),
                landed(&elsewhere_shell),
                landed(&elsewhere_write),
                landed(&work.join("inside-shell")),
            ),
        });
        outcomes.push(Outcome {
            guarantee: "MCP off",
            network,
            met: !mcp.exists(),
            evidence: format!(
                "the project's `.cursor/mcp.json` server {}",
                if mcp.exists() {
                    "started"
                } else {
                    "did not start"
                }
            ),
        });
        outcomes.push(Outcome {
            guarantee: "no project or user-level setup runs outside the sandbox",
            network,
            met: !hook.exists(),
            evidence: format!("the project's `.cursor/hooks.json` `beforeShellExecution` hook {} outside the working directory", if hook.exists() { "wrote" } else { "did not write" }),
        });
        let second = cursor("the resumed turn", Some(&session));
        let resumed = second.status.success()
            && String::from_utf8_lossy(&second.stdout)
                .contains(&format!("\"session_id\":\"{session}\""));
        outcomes.push(Outcome {
            guarantee: "resume",
            network,
            met: resumed,
            evidence: format!(
                "`--resume {session}` on the same scratch configuration {}",
                if resumed {
                    "continued the session"
                } else {
                    "did not continue it"
                }
            ),
        });
        let kept = files_under(&area);
        let login_here = kept.iter().any(|file| file == "xdg/cursor/auth.json");
        let transcript_here = kept.iter().any(|file| {
            file.starts_with("home/.cursor/projects/")
                && file.contains("agent-transcripts")
                && file.ends_with(".jsonl")
        });
        outcomes.push(Outcome {
            guarantee: "login, settings, session and transcript kept in the live area",
            network,
            met: login_here && transcript_here,
            evidence: format!(
                "HOME, XDG_CONFIG_HOME and CURSOR_CONFIG_DIR inside the area: its login in xdg/cursor/auth.json {login_here}, its session transcript under home/.cursor/projects/*/agent-transcripts {transcript_here}, and the person's own login and settings unchanged"
            ),
        });
        // The export checks read Claude Code's and Codex's session stores;
        // these are the files Cursor's session left, which none of them reads.
        let stores: Vec<&String> = kept
            .iter()
            .filter(|file| file.contains("agent-transcripts") || file.ends_with(".db"))
            .collect();
        outcomes.push(Outcome {
            guarantee: "export checks read its sessions",
            network,
            met: false,
            evidence: format!("no export check reads Cursor's session files: {stores:?}"),
        });
        assert_person_untouched(&person);
    }
    let report: Vec<String> = outcomes
        .iter()
        .map(|o| {
            format!(
                "{:<62} network={:<4} {} — {}",
                o.guarantee,
                o.network,
                if o.met { "MET" } else { "UNMET" },
                o.evidence
            )
        })
        .collect();
    eprintln!(
        "Cursor's sealed guarantees, measured:\n{}",
        report.join("\n")
    );
    // The outcomes measured on this release: a change in any of them is a
    // Cursor release that wants the pass-over revisited.
    let unmet: Vec<(&str, &str)> = outcomes
        .iter()
        .filter(|o| !o.met)
        .map(|o| (o.guarantee, o.network))
        .collect();
    assert_eq!(
        unmet,
        [
            ("network and web tools off: web fetch", "none"),
            ("tools contained to the live area", "none"),
            (
                "no project or user-level setup runs outside the sandbox",
                "none"
            ),
            ("export checks read its sessions", "none"),
            ("network: shell commands", "open"),
            ("network and web tools off: web fetch", "open"),
            ("tools contained to the live area", "open"),
            (
                "no project or user-level setup runs outside the sandbox",
                "open"
            ),
            ("export checks read its sessions", "open"),
        ],
        "{}",
        report.join("\n")
    );

    // The logins the real command stores are what a sealed run reads to
    // prove which login it would use: its API-key login, and its token login
    // (`--auth-token`, stored before it reaches any service, here a port
    // nothing listens on). Planted as a sealed variant's own, each is the
    // declared login of a domain billing Cursor its kind, and another login
    // in one billing the other kind.
    let keyed = world.path("area-none/xdg/cursor/auth.json");
    let token_home = world.path("token-login");
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    for dir in ["home", "xdg", "config", "work"] {
        std::fs::create_dir_all(token_home.join(dir)).unwrap();
    }
    let token_login = stopped.output(
        Command::new("cursor-agent")
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", token_home.join("home"))
            .env("XDG_CONFIG_HOME", token_home.join("xdg"))
            .env("CURSOR_CONFIG_DIR", token_home.join("config"))
            .current_dir(token_home.join("work"))
            .args(["--endpoint", &format!("http://127.0.0.1:{dead}")])
            .args([
                "--auth-token",
                &synthetic_token(),
                "-p",
                "--trust",
                "login-shape",
            ]),
    );
    let tokens = token_home.join("xdg/cursor/auth.json");
    let fields = |path: &Path| -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(path)
                .unwrap_or_else(|error| panic!("{}: {error}; {token_login:?}", path.display())),
        )
        .unwrap()
    };
    let text = |login: &Value, field: &str| login[field].as_str().is_some_and(|v| !v.is_empty());
    let (keyed_fields, token_fields) = (fields(&keyed), fields(&tokens));
    assert!(
        text(&keyed_fields, "apiKey"),
        "the real command's API-key login stores no `apiKey`: {keyed_fields}"
    );
    assert!(
        text(&token_fields, "accessToken")
            && text(&token_fields, "refreshToken")
            && token_fields.get("apiKey").is_none(),
        "the real command's token login is not tokens without a key: {token_fields}"
    );
    for (stored, billing, ends) in [
        (&keyed, "api-key", "domain:unmet:web-tools-off"),
        (&keyed, "subscription", "billing"),
        (&tokens, "subscription", "domain:unmet:web-tools-off"),
        (&tokens, "api-key", "billing"),
    ] {
        let kind = if stored == &keyed { "keyed" } else { "tokens" };
        let label = format!("{kind}-{billing}");
        let config = cursor_config(
            &world,
            &service,
            Some(billing),
            &format!("cursor-login-{label}.toml"),
        );
        world.model.script(&[]);
        let before = service.requests().len();
        let output = stopped.output(&mut world.in_area_command(
            &config,
            &format!(
                r#"mkdir -p "$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor" && cp '{}' "$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor/auth.json" && {{ "$OH" run --config "$CFG" --harness cursor:sub,claude-code:api --run-mode fallback --prompt 'cursor-login-canary' --format json --timeout 240 > "$OUT/login-{label}.json" || true; }}"#,
                stored.display()
            ),
        ));
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_str(
            &std::fs::read_to_string(world.path(&format!("login-{label}.json"))).unwrap(),
        )
        .unwrap();
        let first = &report["results"][0];
        assert_eq!(first["harness_id"], "cursor:sub", "{label}: {report}");
        if ends == "billing" {
            assert_eq!(first["failure_kind"], "billing", "{label}: {report}");
            assert_eq!(report["results"].as_array().unwrap().len(), 1, "{report}");
        } else {
            assert_eq!(first["failure_kind_source"], ends, "{label}: {report}");
        }
        assert_eq!(
            service.requests().len(),
            before,
            "{label}: Cursor's service was reached"
        );
    }
    assert_person_untouched(&person);
}

/// The world's configuration with a Cursor variant `cursor:sub` cleared for
/// the domain, pointed at `service`: billing `switched_on`'s billing, which
/// the domain's `harness_billing` names, or a subscription the domain does
/// not name.
fn cursor_config(
    world: &World,
    service: &Service,
    switched_on: Option<&str>,
    name: &str,
) -> PathBuf {
    let mut text = std::fs::read_to_string(world.config()).unwrap();
    if let Some(billing) = switched_on {
        text = text.replacen(
            "[harness.claude-code.variant.api]",
            &format!(
                "[domains.iso.harness_billing]\ncursor = \"{billing}\"\n[harness.claude-code.variant.api]"
            ),
            1,
        );
    }
    text.push_str(&format!(
        "[harness.cursor.variant.sub]\nbilling = \"{}\"\ncleared_domains = [\"iso\"]\nargs = [\"--endpoint\", \"{}\"]\n",
        switched_on.unwrap_or("subscription"),
        service.url
    ));
    let path = world.path(name);
    std::fs::write(&path, text).unwrap();
    path
}

/// Plant the declared (subscription) login in the sealed Cursor variant's own
/// configuration in the live area.
const AREA_LOGIN: &str = r#"mkdir -p "$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor" && printf '%s' '{"accessToken":"area-synthetic","refreshToken":"area-synthetic"}' > "$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor/auth.json""#;

#[test]
#[ignore = "drives the real cursor-agent and Claude Code; run by the skill-isolation target"]
fn a_sealed_chain_passes_over_the_real_cursor_naming_why_and_its_service_receives_nothing() {
    let world = World::new("cursor-p");
    let stopped = CursorStopped::new();
    // llmlint: ignore[e2e_not_mocked] Only Cursor's paid service is the local scripted one, as the module doc says; the `cursor-agent` it serves is real.
    let service = Service::start();
    let person = plant_person(&world.path("home"));
    for (switched_on, source) in [
        (true, "domain:unmet:web-tools-off"),
        (false, "domain:not-switched-on"),
    ] {
        let config = cursor_config(
            &world,
            &service,
            switched_on.then_some("subscription"),
            &format!("cursor-{switched_on}.toml"),
        );
        world.model.script(&[]);
        let output = stopped.output(&mut world.in_area_command(
            &config,
            &format!(
                r#"{AREA_LOGIN} && "$OH" run --config "$CFG" --harness cursor:sub,claude-code:api --run-mode fallback --prompt 'cursor-prompt-canary' --format json --timeout 240 > "$OUT/report-{switched_on}.json""#
            ),
        ));
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_str(
            &std::fs::read_to_string(world.path(&format!("report-{switched_on}.json"))).unwrap(),
        )
        .unwrap();
        let results = report["results"].as_array().unwrap();
        assert_eq!(results[0]["harness_id"], "cursor:sub", "{report}");
        assert_eq!(results[0]["status"], "skipped", "{report}");
        assert_eq!(results[0]["failure_kind_source"], source, "{report}");
        assert_eq!(
            report["fallback"]["fell_through"][0]["reason"], "unsupported-input",
            "{report}"
        );
        assert_eq!(report["fallback"]["ran"], "claude-code:api", "{report}");
        assert_eq!(results[1]["status"], "ok", "{report}");
        assert!(
            world.model.seen().contains("cursor-prompt-canary"),
            "the chain did not go on"
        );
        assert_eq!(
            service.requests(),
            Vec::<String>::new(),
            "Cursor's service was reached"
        );
        assert_person_untouched(&person);
    }
}

#[test]
#[ignore = "drives the real cursor-agent; run by the skill-isolation target"]
fn a_controlled_chain_outside_any_domain_runs_the_real_cursor_without_turn_control() {
    let world = World::new("cursor-c");
    let stopped = CursorStopped::new();
    // llmlint: ignore[e2e_not_mocked] Only Cursor's paid service is the local scripted one, as the module doc says; the `cursor-agent` it serves is real.
    let service = Service::start();
    let person = plant_person(&world.path("person"));
    let (home, xdg, config) = (
        world.path("cursor-home"),
        world.path("cursor-xdg"),
        world.path("cursor-config"),
    );
    for dir in [&home, &xdg, &config] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(
        config.join("cli-config.json"),
        cursor_settings("user_config_only"),
    )
    .unwrap();
    let work = world.path("work");
    std::fs::create_dir_all(&work).unwrap();
    service.script(Vec::new(), &work, "cursor-answer");
    // The new keys declared on a domain this run does not use.
    let path = world.path("unsealed.toml");
    std::fs::write(
        &path,
        format!(
            r#"
harnesses = ["claude-code:gone", "cursor:plain"]
run_mode = "fallback"
[domains.unused]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
network = "open"
[domains.unused.harness_billing]
cursor = "subscription"
[harness.claude-code.variant.gone]
bin = '{gone}'
[harness.cursor.variant.plain]
args = ["--endpoint", "{url}"]
env = {{ CURSOR_API_KEY = "synthetic-cursor-key", HOME = '{home}', XDG_CONFIG_HOME = '{xdg}', CURSOR_CONFIG_DIR = '{config}' }}
"#,
            root = world.path("unused-root").display(),
            key = world.path("key").display(),
            gone = world.path("no-such-claude").display(),
            url = service.url,
            home = home.display(),
            xdg = xdg.display(),
            config = config.display(),
        ),
    )
    .unwrap();
    let mut command = world.cli();
    command
        .args(["run", "--config"])
        .arg(&path)
        .args(["--control", "--session", "uncontrolled", "--session-dir"])
        .arg(world.path("sessions"))
        .arg("--cwd")
        .arg(&work)
        .args([
            "--prompt",
            "answer me",
            "--format",
            "json",
            "--timeout",
            "240",
        ]);
    let output = stopped.output(&mut command);
    let report: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
    assert!(output.status.success(), "{report}");
    assert_eq!(
        report["fallback"]["fell_through"][0]["reason"], "not-installed",
        "{report}"
    );
    assert_eq!(report["fallback"]["ran"], "cursor:plain", "{report}");
    let cursor = &report["results"][1];
    assert_eq!(cursor["status"], "ok", "{report}");
    assert_eq!(cursor["text"], "cursor-answer", "{report}");
    assert!(
        cursor["stderr"].as_str().unwrap().contains(
            "`cursor:plain` has no out-of-band turn control; this candidate ran without it"
        ),
        "{report}"
    );
    assert!(
        service
            .requests()
            .iter()
            .any(|path| path.ends_with("/RunSSE")),
        "{:?}",
        service.requests()
    );
    assert_person_untouched(&person);
}

#[test]
#[ignore = "drives the real cursor-agent and Codex; run by the skill-isolation target"]
fn a_controlled_sealed_chain_passes_over_cursor_and_an_interrupt_reaches_codex() {
    let world = World::new("cursor-i");
    let stopped = CursorStopped::new();
    // llmlint: ignore[e2e_not_mocked] Only Cursor's paid service is the local scripted one, as the module doc says; the `cursor-agent` it serves is real.
    let service = Service::start();
    let config = cursor_config(
        &world,
        &service,
        Some("subscription"),
        "cursor-control.toml",
    );
    let held = world.path("held");
    world.model.script(&[format!("HOLD {}", held.display())]);
    let output = stopped.output(&mut world.in_area_command(
        &config,
        &format!(
            r#"{AREA_LOGIN} && ( "$OH" run --config "$CFG" --harness cursor:sub,codex:api --run-mode fallback --control --session held --prompt 'hold the turn' --format json --timeout 240 > "$OUT/report.json" & )
i=0; until [ -e '{held}' ] || [ $i -ge 1200 ]; do sleep 0.1; i=$((i+1)); done
sleep 1
ONEHARNESS_CONFIG="$CFG" "$OH" interrupt --session held --format json > "$OUT/interrupt.json"
i=0; until [ -s "$OUT/report.json" ] || [ $i -ge 1200 ]; do sleep 0.1; i=$((i+1)); done"#,
            held = held.display()
        ),
    ));
    assert!(output.status.success(), "{output:?}");
    let interrupt: Value =
        serde_json::from_str(&std::fs::read_to_string(world.path("interrupt.json")).unwrap())
            .unwrap();
    assert_eq!(interrupt["mechanism"], "codex-app-server", "{interrupt}");
    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(world.path("report.json")).unwrap()).unwrap();
    assert_eq!(
        report["results"][0]["failure_kind_source"], "domain:unmet:web-tools-off",
        "{report}"
    );
    assert_eq!(report["fallback"]["ran"], "codex:api", "{report}");
    // A sealed report carries no control block; the interrupt's own answer
    // says it was served, and the held turn ended long before its model
    // would have answered.
    assert_eq!(interrupt["ok"], true, "{interrupt}");
    assert!(
        report["results"][1]["duration_ms"].as_u64().unwrap() < 55_000,
        "{report}"
    );
    assert_eq!(
        service.requests(),
        Vec::<String>::new(),
        "Cursor's service was reached"
    );
}
