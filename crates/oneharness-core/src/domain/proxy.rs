//! What the open-network proxy (`io::proxy`) makes of a request head: a
//! `CONNECT host:port` tunnel, or a plain HTTP request naming its whole URL,
//! whose head is rewritten for the origin server. Pure: no socket is touched
//! here, and nothing is filtered by host — every host and port is forwarded.
//! What is refused is a head that is not well-formed HTTP/1.x, or that a
//! forwarding proxy may not pass on as it stands (RFC 9112 §§3, 5, 6 and
//! RFC 9110 §7.6).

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
    /// A plain HTTP request, whose rewritten `head` (an origin-form request
    /// line, or asterisk-form for an `OPTIONS` of the server itself;
    /// [`DROPPED_HEADERS`] and every header `Connection` names left out;
    /// `Host` taken from the target's authority, a TRACE or OPTIONS
    /// request's `Max-Forwards` lowered by one, `Connection: close` added) is
    /// sent before the rest of the client's bytes.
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
/// its request line is not a token method, a target of visible ASCII
/// without a `#` fragment, and `HTTP/1.0` or `HTTP/1.1`; a header line is
/// not a token name, a colon and a value free of control characters; it
/// carries more than one `Host`, or one that is not a valid authority; it
/// is a plain HTTP/1.1 request without a `Host`; its `Content-Length`s
/// disagree, are not numbers, or come with a `Transfer-Encoding`; it is an
/// HTTP/1.0 request with a `Transfer-Encoding`; its codings do not end in
/// one `chunked`; its `Connection` names something that is not a token, a
/// framing header or `Host`; a TRACE or OPTIONS request's `Max-Forwards` is
/// not one number, or is zero; a `CONNECT` names no valid `host:port`; or a
/// plain request's target is not an absolute `http://` URL with a valid
/// authority. Field values are read without their padding of spaces and
/// tabs alone, a port is decimal digits, and methods match case-sensitively.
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
        // RFC 9112 §3.2: a request target is visible ASCII, and a fragment
        // (RFC 3986 §3.5) is never part of one.
        || !target.bytes().all(|b| b.is_ascii_graphic() && b != b'#')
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
            .map(|(_, value)| ows(value))
            .collect::<Vec<_>>()
    };
    // RFC 9112 §3.2: one `Host` at most, an authority; an HTTP/1.1 request
    // must carry one. A `CONNECT` without one is still placed, by its target
    // alone, which is all a tunnel reads: Python's `http.client` before 3.12
    // sends its tunnel request with no `Host`, and a script an agent writes
    // must reach HTTPS through it.
    let hosts = framing("Host");
    // RFC 9110 §9.1: a method is case-sensitive, so `connect` is not one
    // and is placed, and refused, as a plain request.
    let connect = method == "CONNECT";
    if hosts.len() > 1
        || hosts
            .iter()
            .any(|host| authority(host, NonZeroU16::new(80)).is_err())
        || (hosts.is_empty() && version == "HTTP/1.1" && !connect)
    {
        return Err(Unforwardable);
    }
    let lengths = framing("Content-Length");
    let codings: Vec<&str> = framing("Transfer-Encoding")
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(ows)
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
        // RFC 9112 §6.1: an HTTP/1.0 message's `Transfer-Encoding` leaves
        // its framing faulty.
        || (version == "HTTP/1.0" && !codings.is_empty())
        || !codings_valid
    {
        return Err(Unforwardable);
    }
    if connect {
        return Ok(Forward::Tunnel(authority(target, None)?));
    }
    let rest = target
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("http://"))
        .map(|_| &target[7..])
        .ok_or(Unforwardable)?;
    let at = rest.find(['/', '?']).unwrap_or(rest.len());
    let named = &rest[..at];
    let origin = authority(named, NonZeroU16::new(80))?;
    let path = match &rest[at..] {
        // RFC 9112 §3.2.4: the last proxy sends an `OPTIONS` for a URI
        // with no path, and no query, as asterisk-form: the server itself.
        "" if method == "OPTIONS" => "*".to_string(),
        "" => "/".to_string(),
        query if query.starts_with('?') => format!("/{query}"),
        path => path.to_string(),
    };
    // A header `Connection` names is for this hop too (RFC 9110 §7.6.1).
    let nominated: Vec<&str> = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("Connection"))
        .flat_map(|(_, value)| value.split(','))
        .map(ows)
        // RFC 9110 §5.6.1.2: an empty list element is accepted and ignored.
        .filter(|option| !option.is_empty())
        .collect();
    // RFC 9110 §7.6.1: every connection option is a token.
    if !nominated.iter().all(|option| is_token(option)) {
        return Err(Unforwardable);
    }
    // RFC 9110 §7.6.2: a TRACE or OPTIONS request is forwarded with its
    // `Max-Forwards` lowered by one, and never once it reaches zero.
    let hops = matches!(method, "TRACE" | "OPTIONS");
    let max_forwards = match framing("Max-Forwards").as_slice() {
        _ if !hops => None,
        [] => None,
        [value] if digits(value) => match value.parse::<u64>() {
            Ok(left @ 1..) => Some(left - 1),
            _ => return Err(Unforwardable),
        },
        _ => return Err(Unforwardable),
    };
    // Dropping one of these would leave the relayed body, or the origin,
    // framed differently from what was validated.
    if nominated.iter().any(|name| {
        ["Content-Length", "Transfer-Encoding", "Host"]
            .iter()
            .any(|kept| name.eq_ignore_ascii_case(kept))
    }) {
        return Err(Unforwardable);
    }
    // RFC 9112 §3.2.2: the origin is told the target's authority, whatever
    // `Host` the client sent.
    let mut rewritten = format!("{method} {path} {version}\r\nHost: {named}\r\n");
    for (name, value) in headers {
        let dropped = DROPPED_HEADERS
            .iter()
            .chain(&["Host"])
            .chain(&nominated)
            .any(|hop| name.eq_ignore_ascii_case(hop));
        if let (Some(left), true) = (max_forwards, name.eq_ignore_ascii_case("Max-Forwards")) {
            rewritten.push_str(&format!("{name}: {left}\r\n"));
        } else if !dropped {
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
/// request to one origin; with no `Connection: upgrade` beside it, an
/// `Upgrade` or `TE` would be addressed to no one (RFC 9110 §7.6.1).
const DROPPED_HEADERS: [&str; 6] = [
    "Connection",
    "Keep-Alive",
    "Proxy-Connection",
    "Proxy-Authorization",
    "TE",
    "Upgrade",
];

/// `text` without the optional whitespace that pads an HTTP field value or
/// list element (RFC 9110 §5.6.3): spaces and tabs, and nothing else, so a
/// value padded otherwise fails the validation that follows.
fn ows(text: &str) -> &str {
    text.trim_matches([' ', '\t'])
}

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
        // RFC 3986 §3.2.3: a port is decimal digits, which `parse` alone
        // would widen with a leading `+`.
        Some(port) if port.bytes().all(|b| b.is_ascii_digit()) => port.parse().ok(),
        Some(_) => None,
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
            "POST http://remote.test:8080/a/b?c=d HTTP/1.1\nHost: elsewhere.test\nProxy-Connection: keep-alive\nconnection: keep-alive, , X-Hop\nX-Hop: 1\nProxy-Authorization: Basic x\nTE: trailers\nUpgrade: websocket\nContent-Length: 2",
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
        assert!(forward(
            b"POST http://remote.test/ HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: gzip, chunked"
        )
        .is_ok());
        assert!(
            forward(b"POST http://remote.test/ HTTP/1.1\r\nHost:\tx \r\nContent-Length:\t2 ")
                .is_ok()
        );
        let request = forward(b"GET http://[::1]?q HTTP/1.0").unwrap();
        assert_eq!(origin(&request), ("::1", 80));
        let Forward::Request { head, .. } = request else {
            panic!("not a request");
        };
        assert_eq!(
            head,
            b"GET /?q HTTP/1.0\r\nHost: [::1]\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn a_trace_or_options_request_is_forwarded_one_hop_fewer() {
        let rewritten = |text: &str| match forward(text.as_bytes()).unwrap() {
            Forward::Request { head, .. } => String::from_utf8(head).unwrap(),
            Forward::Tunnel(_) => panic!("not a request"),
        };
        assert_eq!(
            rewritten("OPTIONS http://remote.test/ HTTP/1.1\r\nHost: x\r\nMax-Forwards: 3"),
            "OPTIONS / HTTP/1.1\r\nHost: remote.test\r\nMax-Forwards: 2\r\nConnection: close\r\n\r\n"
        );
        // RFC 9112 §3.2.4: an `OPTIONS` for the server itself is sent as
        // `*`; one with a query keeps its origin form.
        assert_eq!(
            rewritten("OPTIONS http://remote.test:8080 HTTP/1.1\r\nHost: x\r\nMax-Forwards:\t1 "),
            "OPTIONS * HTTP/1.1\r\nHost: remote.test:8080\r\nMax-Forwards: 0\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(
            rewritten("OPTIONS http://remote.test?q HTTP/1.1\r\nHost: x"),
            "OPTIONS /?q HTTP/1.1\r\nHost: remote.test\r\nConnection: close\r\n\r\n"
        );
        // RFC 9110 §9.1: methods are case-sensitive, so a lowercase
        // `options` is no OPTIONS, and its hop count passes on as sent.
        assert_eq!(
            rewritten("options http://remote.test HTTP/1.1\r\nHost: x\r\nMax-Forwards: 0"),
            "options / HTTP/1.1\r\nHost: remote.test\r\nMax-Forwards: 0\r\nConnection: close\r\n\r\n"
        );
        // Another method's `Max-Forwards` means nothing to a proxy, and is
        // passed on as sent.
        assert_eq!(
            rewritten("GET http://remote.test/ HTTP/1.1\r\nHost: x\r\nMax-Forwards: 0"),
            "GET / HTTP/1.1\r\nHost: remote.test\r\nMax-Forwards: 0\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn a_connect_needs_no_host_but_refuses_a_bad_or_second_one() {
        assert!(forward(b"CONNECT remote.test:443 HTTP/1.1").is_ok());
        assert!(forward(b"CONNECT remote.test:443 HTTP/1.1\r\nHost: remote.test:443").is_ok());
        for bad in [
            &b"CONNECT remote.test:443 HTTP/1.1\r\nHost: a\r\nHost: a"[..],
            b"CONNECT remote.test:443 HTTP/1.1\r\nHost: user@a",
        ] {
            assert_eq!(forward(bad), Err(Unforwardable), "{bad:?}");
        }
    }

    #[test]
    fn a_head_the_proxy_cannot_place_is_unforwardable() {
        let long = format!(
            "GET http://remote.test/ HTTP/1.1\r\nX: {}",
            "a".repeat(MAX_HEAD)
        );
        for bad in [
            &b"GET /relative HTTP/1.1\r\nHost: a"[..],
            b"GET https://remote.test/ HTTP/1.1\r\nHost: a",
            b"CONNECT remote.test HTTP/1.1",
            b"CONNECT remote.test:0 HTTP/1.1",
            b"CONNECT remote.test:99999 HTTP/1.1",
            b"CONNECT user@remote.test:443 HTTP/1.1",
            b"CONNECT [::1 HTTP/1.1",
            b"CONNECT [::1]junk HTTP/1.1",
            b"GET http://[::1]junk/ HTTP/1.1\r\nHost: a",
            b"GET http://:80/ HTTP/1.1\r\nHost: a",
            b"GET http://remote.test/ HTTP/1.1 extra\r\nHost: a",
            b"GET http://remote.test/ SPDY/3",
            b"GET http://remote.test/ HTTP/2.0",
            b"G(T http://remote.test/ HTTP/1.1\r\nHost: a",
            b" http://remote.test/ HTTP/1.1\r\nHost: a",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a\r\nno colon",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a\r\nBad Name: x",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a\r\nX: a\x01b",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 2",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nContent-Length: -1",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nContent-Length: +1",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked, ",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked, gzip",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nConnection: content-length",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
            b"CONNECT [not-v6]:443 HTTP/1.1",
            b"CONNECT a]b:443 HTTP/1.1",
            b"CONNECT ::1:443 HTTP/1.1",
            b"POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nTransfer-Encoding: chunked",
            b"\xff",
            long.as_bytes(),
            // RFC 9112 §3.2: one `Host`, an authority, required in HTTP/1.1.
            b"GET http://remote.test/ HTTP/1.1",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a\r\nhost: a",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a b",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a:0",
            // RFC 9112 §3.2: no fragment, nothing but visible ASCII.
            b"GET http://remote.test/a#b HTTP/1.1\r\nHost: a",
            b"GET http://remote.test/\x7f HTTP/1.1\r\nHost: a",
            "GET http://remote.test/\u{e9} HTTP/1.1\r\nHost: a".as_bytes(),
            // RFC 9112 §6.1: HTTP/1.0 framing by `Transfer-Encoding`.
            b"POST http://remote.test/ HTTP/1.0\r\nTransfer-Encoding: chunked",
            // RFC 9110 §7.6.1: connection options are tokens.
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a\r\nConnection: bad name",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a\r\nConnection: Host",
            // RFC 9110 §7.6.2: a TRACE or OPTIONS hop count left at zero, or
            // not one number.
            b"TRACE http://remote.test/ HTTP/1.1\r\nHost: a\r\nMax-Forwards: 0",
            b"OPTIONS http://remote.test/ HTTP/1.1\r\nHost: a\r\nMax-Forwards: x",
            b"OPTIONS http://remote.test/ HTTP/1.1\r\nHost: a\r\nMax-Forwards: 1\r\nMax-Forwards: 1",
            b"OPTIONS http://remote.test/ HTTP/1.1\r\nHost: a\r\nMax-Forwards: 99999999999999999999",
            // RFC 9110 §5.6.3: only spaces and tabs pad a field value, so a
            // framing field padded with other whitespace is not a number.
            "POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nContent-Length: 1\u{a0}".as_bytes(),
            "POST http://remote.test/ HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: \u{2003}chunked".as_bytes(),
            "OPTIONS http://remote.test/ HTTP/1.1\r\nHost: a\r\nMax-Forwards: \u{a0}1".as_bytes(),
            "GET http://remote.test/ HTTP/1.1\r\nHost: a\u{a0}".as_bytes(),
            // RFC 3986 §3.2.3: a port is decimal digits alone.
            b"CONNECT remote.test:+443 HTTP/1.1",
            b"CONNECT remote.test: 443 HTTP/1.1",
            // RFC 9110 §9.1: a lowercase `connect` is no tunnel request.
            b"connect remote.test:443 HTTP/1.1\r\nHost: remote.test:443",
            b"GET http://remote.test:+80/ HTTP/1.1\r\nHost: a",
            b"GET http://remote.test/ HTTP/1.1\r\nHost: a:+80",
        ] {
            assert_eq!(forward(bad), Err(Unforwardable), "{bad:?}");
        }
    }
}
