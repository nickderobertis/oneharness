//! What the open-network proxy (`io::proxy`) makes of a request head: a
//! `CONNECT host:port` tunnel, or a plain HTTP request naming its whole URL,
//! whose head is rewritten for the origin server. Pure: no socket is touched
//! here, and nothing is filtered by host — every host and port is forwarded.
//! What is refused is a head that is not well-formed HTTP/1.x.

use std::num::NonZeroU16;

/// The longest request head the proxy reads before giving up on a
/// connection: request line and headers together.
pub const MAX_HEAD: usize = 64 << 10;

/// A host and port a request names: a host name, an IPv4 address or an
/// IPv6 address, and a port that is not zero. Only [`forward`] builds one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    host: String,
    port: NonZeroU16,
}

impl Origin {
    /// The host as named: a name, an IPv4 address, or an IPv6 address
    /// without its brackets.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port.get()
    }
}

/// Where one proxied request goes, and what is sent there first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forward {
    /// A `CONNECT` tunnel: the proxy answers `200` and then relays bytes both
    /// ways, unread, so HTTPS passes through encrypted.
    Tunnel(Origin),
    /// A plain HTTP request, whose rewritten `head` (origin-form request line,
    /// [`DROPPED_HEADERS`] and every header `Connection` names left out,
    /// `Connection: close` added) is sent before the rest of the client's
    /// bytes.
    Request { origin: Origin, head: Vec<u8> },
}

impl Forward {
    #[must_use]
    pub fn origin(&self) -> &Origin {
        match self {
            Forward::Tunnel(origin) | Forward::Request { origin, .. } => origin,
        }
    }
}

/// Why a request head is not forwarded; the proxy answers `400`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unforwardable;

/// What a request head (everything before its blank line, without it) asks
/// the proxy to do.
///
/// # Errors
/// [`Unforwardable`] when the head is longer than [`MAX_HEAD`] or not UTF-8;
/// its request line is not a token method, a target and `HTTP/1.0` or
/// `HTTP/1.1`; a header line is not a token name, a colon and a value free
/// of control characters; its `Content-Length`s disagree, are not numbers,
/// or come with a `Transfer-Encoding`; its codings do not end in one
/// `chunked`; its `Connection` names a framing header or `Host`; a
/// `CONNECT` names no valid `host:port`; or a plain request's target is not
/// an absolute `http://` URL with a valid authority.
pub fn forward(head: &[u8]) -> Result<Forward, Unforwardable> {
    if head.len() > MAX_HEAD {
        return Err(Unforwardable);
    }
    let text = std::str::from_utf8(head).map_err(|_| Unforwardable)?;
    let mut lines = text.split("\r\n");
    let mut parts = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Unforwardable);
    };
    if !is_token(method)
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
        || target.is_empty()
        || target.chars().any(|c| c.is_control())
    {
        return Err(Unforwardable);
    }
    let headers = lines
        .map(|line| {
            let (name, value) = line.split_once(':').ok_or(Unforwardable)?;
            let valid = is_token(name) && value.chars().all(|c| c == '\t' || !c.is_control());
            valid.then_some((name, value)).ok_or(Unforwardable)
        })
        .collect::<Result<Vec<_>, _>>()?;
    // The body is relayed as the client framed it, so a head whose framing
    // two servers could read differently (RFC 9112 §6.3) is refused.
    let framing = |wanted: &str| {
        headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim())
            .collect::<Vec<_>>()
    };
    let lengths = framing("Content-Length");
    let codings: Vec<&str> = framing("Transfer-Encoding")
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .collect();
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    // A request's codings end in exactly one `chunked` (RFC 9112 §6.3).
    let chunked = |coding: &str| coding.eq_ignore_ascii_case("chunked");
    let codings_valid = codings.is_empty()
        || (codings.iter().all(|coding| is_token(coding))
            && codings.last().is_some_and(|coding| chunked(coding))
            && codings.iter().filter(|coding| chunked(coding)).count() == 1);
    if lengths
        .iter()
        .any(|length| *length != lengths[0] || !digits(length))
        || (!lengths.is_empty() && !codings.is_empty())
        || !codings_valid
    {
        return Err(Unforwardable);
    }
    if method.eq_ignore_ascii_case("CONNECT") {
        return Ok(Forward::Tunnel(authority(target, None)?));
    }
    let rest = target
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("http://"))
        .map(|_| &target[7..])
        .ok_or(Unforwardable)?;
    let at = rest.find(['/', '?']).unwrap_or(rest.len());
    let origin = authority(&rest[..at], NonZeroU16::new(80))?;
    let path = match &rest[at..] {
        "" => "/".to_string(),
        query if query.starts_with('?') => format!("/{query}"),
        path => path.to_string(),
    };
    // A header `Connection` names is for this hop too (RFC 9110 §7.6.1).
    let nominated: Vec<&str> = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("Connection"))
        .flat_map(|(_, value)| value.split(','))
        .map(str::trim)
        .collect();
    // Dropping one of these would leave the relayed body, or the origin,
    // framed differently from what was validated.
    if nominated.iter().any(|name| {
        ["Content-Length", "Transfer-Encoding", "Host"]
            .iter()
            .any(|kept| name.eq_ignore_ascii_case(kept))
    }) {
        return Err(Unforwardable);
    }
    let mut rewritten = format!("{method} {path} {version}\r\n");
    for (name, value) in headers {
        let dropped = DROPPED_HEADERS
            .iter()
            .chain(&nominated)
            .any(|hop| name.eq_ignore_ascii_case(hop));
        if !dropped {
            rewritten.push_str(&format!("{name}:{value}\r\n"));
        }
    }
    rewritten.push_str("Connection: close\r\n\r\n");
    Ok(Forward::Request {
        origin,
        head: rewritten.into_bytes(),
    })
}

/// The headers a forwarded request leaves out beside those `Connection`
/// names: the ones addressed to the proxy hop. `Transfer-Encoding` is kept,
/// since the body is relayed as the client framed it. A forwarded request
/// carries `Connection: close` instead, so each client connection serves one
/// request to one origin.
const DROPPED_HEADERS: [&str; 4] = [
    "Connection",
    "Keep-Alive",
    "Proxy-Connection",
    "Proxy-Authorization",
];

/// An HTTP token (RFC 9110 §5.6.2): a method or a header name.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// `host[:port]`, or `[v6][:port]`, with `default` when no port is named
/// (`None`: a port is required). A host is a name or IPv4 address of
/// letters, digits, `-`, `.` and `_`, or a bracketed IPv6 address; user
/// information, and anything after a bracketed host but a port, is refused.
fn authority(text: &str, default: Option<NonZeroU16>) -> Result<Origin, Unforwardable> {
    if text.contains('@') {
        return Err(Unforwardable);
    }
    let (host, port) = if let Some(bracketed) = text.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']').ok_or(Unforwardable)?;
        let port = match after {
            "" => None,
            after => Some(after.strip_prefix(':').ok_or(Unforwardable)?),
        };
        (host, port)
    } else {
        match text.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        }
    };
    let port = match port {
        Some(port) => port.parse::<NonZeroU16>().ok(),
        None => default,
    }
    .ok_or(Unforwardable)?;
    let bracketed = text.starts_with('[');
    let valid = if bracketed {
        host.parse::<std::net::Ipv6Addr>().is_ok()
    } else {
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    };
    if !valid {
        return Err(Unforwardable);
    }
    Ok(Origin {
        host: host.to_string(),
        port,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Vec<u8> {
        text.replace('\n', "\r\n").trim_end().as_bytes().to_vec()
    }

    fn origin(forward: &Forward) -> (&str, u16) {
        (forward.origin().host(), forward.origin().port())
    }

    #[test]
    fn a_connect_names_a_tunnel_to_any_host_and_port() {
        let tunnel = forward(&head(
            "CONNECT example.test:8443 HTTP/1.1\nHost: example.test:8443",
        ))
        .unwrap();
        assert!(matches!(tunnel, Forward::Tunnel(_)));
        assert_eq!(origin(&tunnel), ("example.test", 8443));
        assert_eq!(
            origin(&forward(b"CONNECT [::1]:443 HTTP/1.1").unwrap()),
            ("::1", 443)
        );
    }

    #[test]
    fn a_plain_request_is_rewritten_to_origin_form_without_hop_headers() {
        let request = forward(&head(
            "POST http://remote.test:8080/a/b?c=d HTTP/1.1\nHost: remote.test:8080\nProxy-Connection: keep-alive\nconnection: keep-alive, X-Hop\nX-Hop: 1\nProxy-Authorization: Basic x\nContent-Length: 2",
        ))
        .unwrap();
        assert_eq!(origin(&request), ("remote.test", 8080));
        let Forward::Request { head, .. } = request else {
            panic!("not a request");
        };
        assert_eq!(
            String::from_utf8(head).unwrap(),
            "POST /a/b?c=d HTTP/1.1\r\nHost: remote.test:8080\r\nContent-Length: 2\r\nConnection: close\r\n\r\n"
        );
        assert!(
            forward(b"POST http://remote.test/ HTTP/1.1\r\nTransfer-Encoding: gzip, chunked")
                .is_ok()
        );
        let request = forward(b"GET http://[::1]?q HTTP/1.0").unwrap();
        assert_eq!(origin(&request), ("::1", 80));
        let Forward::Request { head, .. } = request else {
            panic!("not a request");
        };
        assert!(head.starts_with(b"GET /?q HTTP/1.0\r\n"));
    }

    #[test]
    fn a_head_the_proxy_cannot_place_is_unforwardable() {
        let long = format!(
            "GET http://remote.test/ HTTP/1.1\r\nX: {}",
            "a".repeat(MAX_HEAD)
        );
        for bad in [
            &b"GET /relative HTTP/1.1"[..],
            b"GET https://remote.test/ HTTP/1.1",
            b"CONNECT remote.test HTTP/1.1",
            b"CONNECT remote.test:0 HTTP/1.1",
            b"CONNECT remote.test:99999 HTTP/1.1",
            b"CONNECT user@remote.test:443 HTTP/1.1",
            b"CONNECT [::1 HTTP/1.1",
            b"CONNECT [::1]junk HTTP/1.1",
            b"GET http://[::1]junk/ HTTP/1.1",
            b"GET http://:80/ HTTP/1.1",
            b"GET http://remote.test/ HTTP/1.1 extra",
            b"GET http://remote.test/ SPDY/3",
            b"GET http://remote.test/ HTTP/2.0",
            b"G(T http://remote.test/ HTTP/1.1",
            b" http://remote.test/ HTTP/1.1",
            b"GET http://remote.test/ HTTP/1.1\r\nno colon",
            b"GET http://remote.test/ HTTP/1.1\r\nBad Name: x",
            b"GET http://remote.test/ HTTP/1.1\r\nX: a\x01b",
            b"POST http://remote.test/ HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2",
            b"POST http://remote.test/ HTTP/1.1\r\nContent-Length: -1",
            b"POST http://remote.test/ HTTP/1.1\r\nContent-Length: +1",
            b"POST http://remote.test/ HTTP/1.1\r\nTransfer-Encoding: chunked, ",
            b"POST http://remote.test/ HTTP/1.1\r\nTransfer-Encoding: chunked, gzip",
            b"POST http://remote.test/ HTTP/1.1\r\nContent-Length: 1\r\nConnection: content-length",
            b"POST http://remote.test/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
            b"CONNECT [not-v6]:443 HTTP/1.1",
            b"CONNECT a]b:443 HTTP/1.1",
            b"CONNECT ::1:443 HTTP/1.1",
            b"POST http://remote.test/ HTTP/1.1\r\nContent-Length: 1\r\nTransfer-Encoding: chunked",
            b"\xff",
            long.as_bytes(),
        ] {
            assert_eq!(forward(bad), Err(Unforwardable), "{bad:?}");
        }
    }
}
