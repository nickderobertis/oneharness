//! The open-network proxy a sealed Claude Code turn of a `network = "open"`
//! domain is pointed at (`sandbox.network.httpProxyPort`). Claude Code's
//! own sandbox proxy refuses every host its settings do not list, and its
//! list takes no wildcard for every host; this one filters nothing.
//!
//! It listens on this machine's loopback only, on a port the system picks,
//! for as long as the run that started it holds it: dropping it closes the
//! listener and every connection it is relaying, and it lives in the run's
//! own process, so a run that is killed takes it with it. A `CONNECT` is a
//! byte tunnel, so HTTPS passes through undecrypted; a plain HTTP request is
//! sent on in origin form with `Connection: close`. Nothing from a request
//! or a response is stored or logged.

use crate::domain::proxy::{forward, Forward, MAX_HEAD};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long the proxy waits on an origin server's connection, and on its
/// own listener's reachability check, before giving up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a client may take to send its request head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);

/// A running proxy, stopped when dropped.
pub(crate) struct OpenProxy {
    port: NonZeroU16,
    stopped: Arc<AtomicBool>,
    open: Arc<Connections>,
    acceptor: Option<JoinHandle<()>>,
}

/// Every socket a running proxy holds, so stopping it can close each one.
#[derive(Default)]
struct Connections {
    next: AtomicU64,
    sockets: Mutex<BTreeMap<u64, TcpStream>>,
}

impl Connections {
    fn hold(&self, socket: &TcpStream) -> Option<u64> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let clone = socket.try_clone().ok()?;
        self.sockets.lock().ok()?.insert(id, clone);
        Some(id)
    }

    fn release(&self, id: Option<u64>) {
        if let (Some(id), Ok(mut sockets)) = (id, self.sockets.lock()) {
            sockets.remove(&id);
        }
    }

    fn close_all(&self) {
        if let Ok(mut sockets) = self.sockets.lock() {
            for socket in sockets.values() {
                let _ = socket.shutdown(Shutdown::Both);
            }
            sockets.clear();
        }
    }
}

impl OpenProxy {
    /// Bind a loopback port and start accepting on it, once a connection to
    /// it has been made: a proxy the sandbox could not reach has not started.
    pub(crate) fn start() -> std::io::Result<OpenProxy> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = NonZeroU16::new(listener.local_addr()?.port())
            .ok_or_else(|| std::io::Error::other("the system picked no port"))?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port.get()));
        let probe = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)?;
        drop(listener.accept()?);
        drop(probe);
        // Polled, so stopping never needs a connection of its own.
        listener.set_nonblocking(true)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let open = Arc::new(Connections::default());
        let acceptor = {
            let (stopped, open) = (Arc::clone(&stopped), Arc::clone(&open));
            std::thread::Builder::new()
                .name("oneharness-open-proxy".into())
                .spawn(move || accept(&listener, &stopped, &open))?
        };
        Ok(OpenProxy {
            port,
            stopped,
            open,
            acceptor: Some(acceptor),
        })
    }

    /// The loopback port the proxy listens on.
    pub(crate) fn port(&self) -> NonZeroU16 {
        self.port
    }
}

impl Drop for OpenProxy {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(acceptor) = self.acceptor.take() {
            let _ = acceptor.join();
        }
        self.open.close_all();
    }
}

/// How often the acceptor looks for a connection, and for the stop.
const ACCEPT_POLL: Duration = Duration::from_millis(20);

fn accept(listener: &TcpListener, stopped: &Arc<AtomicBool>, open: &Arc<Connections>) {
    while !stopped.load(Ordering::SeqCst) {
        let client = match listener.accept() {
            Ok((client, _)) => client,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(ACCEPT_POLL);
                continue;
            }
            Err(_) => continue,
        };
        // macOS hands an accepted socket its listener's non-blocking mode.
        if client.set_nonblocking(false).is_err() {
            continue;
        }
        let Some(id) = open.hold(&client) else {
            continue;
        };
        let (stopped, held) = (Arc::clone(stopped), Arc::clone(open));
        let spawned = std::thread::Builder::new()
            .name("oneharness-open-proxy-client".into())
            .spawn(move || {
                serve(client, &stopped, &held);
                held.release(Some(id));
            });
        if spawned.is_err() {
            open.release(Some(id));
        }
    }
}

/// One client connection: its request head read, its origin reached, and
/// bytes relayed both ways until either side closes.
fn serve(mut client: TcpStream, stopped: &AtomicBool, open: &Connections) {
    let _ = client.set_read_timeout(Some(HEAD_TIMEOUT));
    let Some((head, early)) = read_head(&mut client) else {
        let _ = client.write_all(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
    };
    let Ok(forward) = forward(&head) else {
        let _ = client.write_all(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
    };
    let Some(mut origin) = connect(forward.origin().host(), forward.origin().port()) else {
        let _ = client.write_all(
            b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
    };
    if stopped.load(Ordering::SeqCst) {
        return;
    }
    let held = open.hold(&origin);
    let sent = match &forward {
        Forward::Tunnel(_) => client
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .and_then(|()| origin.write_all(&early)),
        Forward::Request { head, .. } => origin
            .write_all(head)
            .and_then(|()| origin.write_all(&early)),
    };
    if sent.is_ok() {
        let _ = client.set_read_timeout(None);
        relay(client, origin);
    }
    open.release(held);
}

/// The request head (without its blank line) and whatever the client sent
/// after it in the same reads; `None` when the client closes, stalls, or
/// sends more than [`MAX_HEAD`] without ending its head (a longer head that
/// does end is refused by `forward`).
// llmlint: ignore[changed_behavior_has_e2e] A stalled head ends only after `HEAD_TIMEOUT` (30 s), a cost no gate test should pay; it takes the same `None` path as a client that closes mid-head, which `an_open_domains_claude_code_turn_reaches_any_host_through_a_loopback_proxy_gone_with_its_run` drives.
fn read_head(client: &mut TcpStream) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = match client.read(&mut chunk) {
            // A signal's, such as the end of a child of this process.
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            read => read.ok().filter(|read| *read > 0)?,
        };
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let early = buffer.split_off(end + 4);
            buffer.truncate(end);
            return Some((buffer, early));
        }
        if buffer.len() > MAX_HEAD {
            return None;
        }
    }
}

fn connect(host: &str, port: u16) -> Option<TcpStream> {
    (host, port)
        .to_socket_addrs()
        .ok()?
        .find_map(|address| TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).ok())
}

/// Copy each side to the other until both directions end, closing each
/// write half as its source ends.
fn relay(client: TcpStream, origin: TcpStream) {
    let (Ok(client_reader), Ok(origin_reader)) = (client.try_clone(), origin.try_clone()) else {
        return;
    };
    let upstream = std::thread::Builder::new()
        .name("oneharness-open-proxy-relay".into())
        .spawn(move || copy_then_close(client_reader, origin));
    copy_then_close(origin_reader, client);
    if let Ok(upstream) = upstream {
        let _ = upstream.join();
    }
}

fn copy_then_close(mut from: TcpStream, mut to: TcpStream) {
    let _ = std::io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::io::interrupted_reader::with_interruptions;

    #[test]
    fn a_signal_during_a_head_does_not_end_it() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut sender = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut client, _) = listener.accept().unwrap();
        client.set_read_timeout(Some(HEAD_TIMEOUT)).unwrap();
        let head = with_interruptions(
            |interrupt| {
                sender.write_all(b"GET / HTTP/1.1\r\n").unwrap();
                interrupt();
                sender.write_all(b"\r\nmore").unwrap();
            },
            || read_head(&mut client),
        );
        assert_eq!(head, Some((b"GET / HTTP/1.1".to_vec(), b"more".to_vec())));
    }
}
