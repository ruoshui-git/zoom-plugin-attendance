//! One-shot HTTP receiver for the hidden numeric-loopback redirect setting.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::applink::{CallbackOutcome, CallbackParams};
use crate::{pkce, AuthError, Secret};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectTarget {
    pub ip: IpAddr,
    pub port: u16,
    pub path: String,
}

/// Validate the literal authority before URL parsing can normalize it.
pub fn parse_redirect(redirect_uri: &str) -> Result<RedirectTarget, AuthError> {
    let invalid = || {
        AuthError::Config("loopback_redirect_uri must use http://127.0.0.1:<port>/<path> or http://[::1]:<port>/<path>".into())
    };
    if redirect_uri
        .bytes()
        .any(|b| b.is_ascii_control() || b == b' ')
        || redirect_uri.contains(['?', '#', '\\'])
    {
        return Err(invalid());
    }
    let (authority, _) = redirect_uri
        .strip_prefix("http://")
        .and_then(|target| target.split_once('/'))
        .ok_or_else(invalid)?;
    let (ip, port) = if let Some(port) = authority.strip_prefix("127.0.0.1:") {
        (IpAddr::V4(Ipv4Addr::LOCALHOST), port)
    } else if let Some(port) = authority.strip_prefix("[::1]:") {
        (IpAddr::V6(Ipv6Addr::LOCALHOST), port)
    } else {
        return Err(invalid());
    };
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let port = port.parse().map_err(|_| invalid())?;
    let url = url::Url::parse(redirect_uri).map_err(|_| invalid())?;
    Ok(RedirectTarget {
        ip,
        port,
        path: url.path().into(),
    })
}

pub struct Callback {
    pub code: Secret,
}

pub struct LoopbackServer {
    listener: TcpListener,
    address: SocketAddr,
    path: String,
}

impl LoopbackServer {
    pub fn bind(target: RedirectTarget) -> Result<Self, AuthError> {
        let address = SocketAddr::new(target.ip, target.port);
        let listener = TcpListener::bind(address)
            .map_err(|e| AuthError::Loopback(format!("bind {address}: {e}")))?;
        let address = listener
            .local_addr()
            .map_err(|e| AuthError::Loopback(e.to_string()))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| AuthError::Loopback(e.to_string()))?;
        Ok(Self {
            listener,
            address,
            path: target.path,
        })
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn wait(&self, expected_state: &str, timeout: Duration) -> Result<Callback, AuthError> {
        match self.wait_until(expected_state, Instant::now() + timeout)? {
            CallbackOutcome::Code(code) => Ok(Callback { code }),
            CallbackOutcome::Denied => Err(AuthError::Denied("Zoom sign-in was denied.".into())),
        }
    }

    pub(crate) fn wait_until(
        &self,
        expected_state: &str,
        deadline: Instant,
    ) -> Result<CallbackOutcome, AuthError> {
        while Instant::now() < deadline {
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let request_deadline = deadline.min(Instant::now() + Duration::from_secs(5));
                    if let Some(outcome) =
                        self.handle(&mut stream, expected_state, request_deadline)
                    {
                        return Ok(outcome);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(
                        Duration::from_millis(20)
                            .min(deadline.saturating_duration_since(Instant::now())),
                    );
                }
                Err(e) => return Err(AuthError::Loopback(e.to_string())),
            }
        }
        Err(AuthError::SignInTimeout)
    }

    fn handle(
        &self,
        stream: &mut TcpStream,
        expected_state: &str,
        deadline: Instant,
    ) -> Option<CallbackOutcome> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
        let line = read_request_line(stream, deadline).unwrap_or_default();
        let mut parts = line.split(' ');
        let method = parts.next();
        let target = parts.next().unwrap_or_default();
        let version = parts.next();
        let valid_line = method == Some("GET")
            && matches!(version, Some("HTTP/1.1" | "HTTP/1.0"))
            && parts.next().is_none()
            && !target.bytes().any(|b| b.is_ascii_control() || b == b'#');
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if valid_line && path != self.path {
            respond(stream, "404 Not Found", "Not found.");
            return None;
        }
        let outcome = (valid_line && matching_state(query, expected_state))
            .then(|| CallbackParams::parse(query).ok())
            .flatten()
            .and_then(|params| params.outcome().ok())
            .filter(|_| Instant::now() < deadline);
        match &outcome {
            Some(CallbackOutcome::Code(_)) => respond(stream, "200 OK", "Return to AttendFlow Desktop to finish Zoom sign-in. / 请返回出勤助手桌面版完成 Zoom 登录。"),
            _ => respond(stream, "400 Bad Request", "Zoom sign-in failed. Return to AttendFlow Desktop for details. / Zoom 登录失败，请返回出勤助手桌面版查看详情。"),
        }
        outcome
    }
}

fn matching_state(query: &str, expected_state: &str) -> bool {
    let mut states =
        url::form_urlencoded::parse(query.as_bytes()).filter(|(key, _)| key == "state");
    states
        .next()
        .is_some_and(|(_, state)| pkce::state_matches(expected_state, &state))
        && states.next().is_none()
}

fn read_request_line(stream: &mut TcpStream, deadline: Instant) -> Option<String> {
    let mut buf = [0; 8192];
    let mut length = 0;
    while length < buf.len() {
        let timeout = deadline.checked_duration_since(Instant::now())?;
        stream.set_read_timeout(Some(timeout)).ok()?;
        let read = stream.read(&mut buf[length..]).ok()?;
        if read == 0 {
            return None;
        }
        let end = length + read;
        if let Some(newline) = buf[length..end].iter().position(|b| *b == b'\n') {
            let line = std::str::from_utf8(&buf[..length + newline]).ok()?;
            return Some(line.strip_suffix('\r')?.to_owned());
        }
        length = end;
    }
    None
}

fn respond(stream: &mut TcpStream, status: &str, msg: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>AttendFlow Desktop</title><p style=\"font:16px system-ui;margin:2em\">{msg}</p>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

pub fn with_port(redirect_uri: &str, port: u16) -> Result<String, AuthError> {
    let mut url = url::Url::parse(redirect_uri)
        .map_err(|_| AuthError::Config("invalid loopback redirect URI".into()))?;
    url.set_port(Some(port))
        .map_err(|_| AuthError::Config("cannot set loopback redirect port".into()))?;
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_validation() {
        assert_eq!(
            parse_redirect("http://127.0.0.1:47811/callback").unwrap(),
            RedirectTarget {
                ip: Ipv4Addr::LOCALHOST.into(),
                port: 47811,
                path: "/callback".into()
            }
        );
        assert_eq!(
            parse_redirect("http://[::1]:80/cb").unwrap().ip,
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        );
        for uri in [
            "https://127.0.0.1:80/cb",
            "http://127.0.0.1/cb",
            "http://192.168.1.2:80/cb",
            "http://localhost:80/cb",
            "http://127.1:80/cb",
            "http://127.0.0.1:80",
            "http://127.0.0.1:+80/cb",
            "http://127.0.0.1:80/cb?q=x",
        ] {
            assert!(parse_redirect(uri).is_err(), "{uri}");
        }
    }

    fn request(port: u16, path: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    fn listener() -> LoopbackServer {
        LoopbackServer::bind(parse_redirect("http://127.0.0.1:0/callback").unwrap()).unwrap()
    }

    #[test]
    fn malformed_redirects_keep_waiting_for_valid_code() {
        let server = listener();
        let port = server.port();
        let browser = std::thread::spawn(move || {
            assert!(request(port, "/favicon.ico").starts_with("HTTP/1.1 404"));
            for path in [
                "/callback?error=do-not-display&state=wrong",
                "/callback?error=do-not-display",
                "/callback?code=x&state=correct&state=correct",
                "/callback?code=x&state=wrong",
                "/callback?code=x&state=corr",
                "/callback?code=x&state=correX",
                "/callback?code=x&state=correctX",
                "/callback?code=&state=correct",
                "/callback?code=x&error=do-not-display&state=correct",
            ] {
                let response = request(port, path);
                assert!(response.starts_with("HTTP/1.1 400"), "{path}");
                assert!(!response.contains("do-not-display"));
            }
            assert!(
                request(port, "/callback?code=abc%20123&state=corre").starts_with("HTTP/1.1 200")
            );
        });
        let result = server.wait("correct", Duration::from_secs(5)).unwrap();
        assert_eq!(result.code.expose(), "abc 123");
        browser.join().unwrap();
    }

    #[test]
    fn matching_denial_is_consumed_and_sanitized() {
        let server = listener();
        let port = server.port();
        let browser = std::thread::spawn(move || {
            let response = request(port, "/callback?error=do-not-display&state=correct");
            assert!(response.starts_with("HTTP/1.1 400"));
            assert!(!response.contains("do-not-display"));
        });
        let Err(error) = server.wait("correct", Duration::from_secs(5)) else {
            panic!("denial must fail");
        };
        assert!(matches!(error, AuthError::Denied(_)));
        assert!(!error.to_string().contains("do-not-display"));
        browser.join().unwrap();
    }

    #[test]
    fn redirect_deadline() {
        assert!(matches!(
            listener().wait("state", Duration::ZERO),
            Err(AuthError::SignInTimeout)
        ));
    }

    #[test]
    fn with_port_rewrites_only_port() {
        assert_eq!(
            with_port("http://127.0.0.1:47811/callback", 50123).unwrap(),
            "http://127.0.0.1:50123/callback"
        );
        assert_eq!(
            with_port("http://[::1]:80/callback", 50123).unwrap(),
            "http://[::1]:50123/callback"
        );
    }
}
