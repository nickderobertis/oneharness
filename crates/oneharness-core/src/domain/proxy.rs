//! What the open-network proxy (`io::proxy`) makes of a request head: a
//! `CONNECT host:port` tunnel, or a plain HTTP request naming its whole URL,
//! whose head is rewritten for the origin server. Pure: no socket is touched
//! here, and nothing is filtered — every host and port is forwarded.

/// The longest request head the proxy reads before giving up on a
/// connection: request line and headers together.
pub const MAX_HEAD: usize = 64 << 10;

/// Where one proxied request goes, and what is sent there first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forward {
    /// A `CONNECT` tunnel to `host:port`: the proxy answers `200` and then
    /// relays bytes both ways, unread, so HTTPS passes through encrypted.
    Tunnel { host: String, port: u16 },
    /// A plain HTTP request to `host:port`, whose rewritten `head` (origin-form
    /// request line, hop-by-hop headers dropped, `Connection: close`) is sent
    /// before the rest of the client's bytes.
    Request {
        host: String,
        port: u16,
        head: Vec<u8>,
    },
}

/// Why a request head is not forwarded; the proxy answers `400`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unforwardable;

/// What a request head (everything before its blank line, without it) asks
/// the proxy to do.
///
/// # Errors
/// [`Unforwardable`] when the head is not UTF-8, has no three-part request
/// line, names a `CONNECT` authority with no valid port, or names a plain
/// request target that is not an absolute `http://` URL.
pub fn forward(head: &[u8]) -> Result<Forward, Unforwardable> {
    let text = std::str::from_utf8(head).map_err(|_| Unforwardable)?;
    let mut lines = text.split("\r\n");
    let mut parts = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Unforwardable);
    };
    if method.is_empty() || !version.starts_with("HTTP/") {
        return Err(Unforwardable);
    }
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = authority(target, None)?;
        return Ok(Forward::Tunnel { host, port });
    }
    let rest = target
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("http://"))
        .map(|_| &target[7..])
        .ok_or(Unforwardable)?;
    let at = rest.find(['/', '?']).unwrap_or(rest.len());
    let (host, port) = authority(&rest[..at], Some(80))?;
    let path = match &rest[at..] {
        "" => "/".to_string(),
        query if query.starts_with('?') => format!("/{query}"),
        path => path.to_string(),
    };
    let mut rewritten = format!("{method} {path} {version}\r\n");
    for line in lines {
        let name = line.split(':').next().unwrap_or("").trim();
        if HOP_BY_HOP.iter().any(|hop| name.eq_ignore_ascii_case(hop)) {
            continue;
        }
        rewritten.push_str(line);
        rewritten.push_str("\r\n");
    }
    rewritten.push_str("Connection: close\r\n\r\n");
    Ok(Forward::Request {
        host,
        port,
        head: rewritten.into_bytes(),
    })
}

/// The headers meant for the proxy hop alone, never forwarded. A forwarded
/// request carries `Connection: close` instead, so each client connection
/// serves one request to one origin.
const HOP_BY_HOP: [&str; 4] = [
    "Connection",
    "Keep-Alive",
    "Proxy-Connection",
    "Proxy-Authorization",
];

/// `host[:port]`, or `[v6][:port]`, with `default` when no port is named
/// (`None`: a port is required). User information is refused.
fn authority(text: &str, default: Option<u16>) -> Result<(String, u16), Unforwardable> {
    if text.contains('@') {
        return Err(Unforwardable);
    }
    let (host, port) = if let Some(bracketed) = text.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']').ok_or(Unforwardable)?;
        (host, after.strip_prefix(':'))
    } else {
        match text.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        }
    };
    let port = match port {
        Some(port) => port.parse::<u16>().ok().filter(|port| *port != 0),
        None => default,
    }
    .ok_or(Unforwardable)?;
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '/') {
        return Err(Unforwardable);
    }
    Ok((host.to_string(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Vec<u8> {
        text.replace('\n', "\r\n").trim_end().as_bytes().to_vec()
    }

    #[test]
    fn a_connect_names_a_tunnel_to_any_host_and_port() {
        assert_eq!(
            forward(&head(
                "CONNECT example.test:8443 HTTP/1.1\nHost: example.test:8443"
            )),
            Ok(Forward::Tunnel {
                host: "example.test".into(),
                port: 8443
            })
        );
        assert_eq!(
            forward(b"CONNECT [::1]:443 HTTP/1.1"),
            Ok(Forward::Tunnel {
                host: "::1".into(),
                port: 443
            })
        );
    }

    #[test]
    fn a_plain_request_is_rewritten_to_origin_form_without_hop_headers() {
        let Ok(Forward::Request { host, port, head }) = forward(&head(
            "POST http://remote.test:8080/a/b?c=d HTTP/1.1\nHost: remote.test:8080\nProxy-Connection: keep-alive\nconnection: keep-alive\nProxy-Authorization: Basic x\nContent-Length: 2",
        )) else {
            panic!("not a request");
        };
        assert_eq!((host.as_str(), port), ("remote.test", 8080));
        assert_eq!(
            String::from_utf8(head).unwrap(),
            "POST /a/b?c=d HTTP/1.1\r\nHost: remote.test:8080\r\nContent-Length: 2\r\nConnection: close\r\n\r\n"
        );
        let Ok(Forward::Request { port, head, .. }) = forward(b"GET http://remote.test?q HTTP/1.0")
        else {
            panic!("not a request");
        };
        assert_eq!(port, 80);
        assert!(head.starts_with(b"GET /?q HTTP/1.0\r\n"));
    }

    #[test]
    fn a_head_the_proxy_cannot_place_is_unforwardable() {
        for bad in [
            &b"GET /relative HTTP/1.1"[..],
            b"GET https://remote.test/ HTTP/1.1",
            b"CONNECT remote.test HTTP/1.1",
            b"CONNECT remote.test:0 HTTP/1.1",
            b"CONNECT remote.test:99999 HTTP/1.1",
            b"CONNECT user@remote.test:443 HTTP/1.1",
            b"CONNECT [::1 HTTP/1.1",
            b"GET http://:80/ HTTP/1.1",
            b"GET http://remote.test/ HTTP/1.1 extra",
            b"GET http://remote.test/ SPDY/3",
            b" http://remote.test/ HTTP/1.1",
            b"\xff",
        ] {
            assert_eq!(forward(bad), Err(Unforwardable), "{bad:?}");
        }
    }
}
