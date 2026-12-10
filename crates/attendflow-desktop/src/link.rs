use std::ffi::OsString;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::windows::io::AsRawSocket;
use std::ptr::null_mut;
use std::time::Duration;

use http_body_util::{BodyExt, Full, Limited};
use hyper::{body::Bytes, client::conn::http1, header, Request};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use tokio::{
    net::{TcpSocket, TcpStream},
    runtime::Builder,
    time::timeout,
};
use windows_sys::Win32::Networking::WinSock::{
    WSAIoctl, SIO_TCP_INITIAL_RTO, SOCKET, TCP_INITIAL_RTO_DEFAULT_RTT,
    TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS, TCP_INITIAL_RTO_PARAMETERS,
};
use zoom_auth::applink::{AppLink, RECEIVER_PORT, SCHEME};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ERROR_BODY: usize = 8192;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Delivered,
    Show(Message),
    StartApp,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Message {
    BadLink,
    NoPendingSignIn,
    StateMismatch,
    #[serde(skip)]
    Unavailable,
}

impl Message {
    pub(crate) fn text(&self) -> &'static str {
        match self {
            Self::BadLink => {
                "This AttendFlow Desktop link isn't valid.\n这个出勤助手桌面版链接无效。"
            }
            Self::NoPendingSignIn | Self::StateMismatch => concat!(
                "AttendFlow Desktop isn't waiting for this Zoom sign-in. ",
                "Click Sign in with Zoom in the app and try again.\n",
                "出勤助手桌面版没有在等待这次 Zoom 登录。请在应用中点击“使用 Zoom 登录”后重试。"
            ),
            Self::Unavailable => concat!(
                "AttendFlow Desktop didn't respond. Wait a moment and try again.\n",
                "出勤助手桌面版没有响应。请稍候再试。"
            ),
        }
    }
}

pub(crate) fn from_args(mut args: impl Iterator<Item = OsString>) -> Option<OsString> {
    let arg = args.next()?;
    let bytes = arg.as_encoded_bytes();
    // Recognize the ASCII prefix even if the rest of the Windows argument
    // contains an unpaired surrogate. The parser will reject that argument.
    (args.next().is_none()
        && bytes.get(SCHEME.len()) == Some(&b':')
        && bytes[..SCHEME.len()].eq_ignore_ascii_case(SCHEME.as_bytes()))
    .then_some(arg)
}

pub(crate) fn forward(url: &str, action: &AppLink) -> Outcome {
    let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, RECEIVER_PORT);
    forward_to(addr, url, action, RESPONSE_TIMEOUT)
}

fn forward_to(
    addr: SocketAddrV4,
    url: &str,
    action: &AppLink,
    response_timeout: Duration,
) -> Outcome {
    let unavailable = Outcome::Show(Message::Unavailable);
    let Ok(runtime) = Builder::new_current_thread().enable_all().build() else {
        return unavailable;
    };
    runtime.block_on(async {
        match timeout(CONNECT_TIMEOUT, connect_loopback(addr)).await {
            Ok(Ok(stream)) => timeout(response_timeout, post_link(stream, addr, url))
                .await
                .ok()
                .flatten()
                .unwrap_or(unavailable),
            Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => match action {
                AppLink::Connect | AppLink::Focus => Outcome::StartApp,
                AppLink::OAuthCallback(_) => Outcome::Show(Message::NoPendingSignIn),
            },
            _ => unavailable,
        }
    })
}

async fn connect_loopback(addr: SocketAddrV4) -> io::Result<TcpStream> {
    let socket = TcpSocket::new_v4()?;
    // Winsock can retry a rejected SYN past the two-second deadline. For this
    // loopback socket, ask it to report refusal without retransmitting.
    let settings = TCP_INITIAL_RTO_PARAMETERS {
        Rtt: TCP_INITIAL_RTO_DEFAULT_RTT as u16,
        // mstcpip.h defines this sentinel as (UCHAR)-2.
        MaxSynRetransmissions: TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS as u8,
    };
    let mut returned = 0;
    // SAFETY: The unconnected socket stays open, and the input and byte count
    // live through this synchronous control call. It has no output buffer.
    unsafe {
        WSAIoctl(
            socket.as_raw_socket() as SOCKET,
            SIO_TCP_INITIAL_RTO,
            (&raw const settings).cast(),
            size_of_val(&settings) as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
            None,
        );
    }
    socket.connect(addr.into()).await
}

async fn post_link(stream: TcpStream, addr: SocketAddrV4, url: &str) -> Option<Outcome> {
    let request = Request::post("/api/link")
        .header(header::HOST, addr.to_string())
        .header(header::ORIGIN, format!("http://{addr}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(
            serde_json::json!({ "url": url }).to_string(),
        )))
        .ok()?;
    // One HTTP exchange on the connected socket. No redirects or proxies.
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await.ok()?;
    tokio::spawn(connection);
    let response = sender.send_request(request).await.ok()?;
    let status = response.status();
    if status.is_success() {
        return Some(Outcome::Delivered);
    }
    if status.is_client_error() {
        #[derive(Deserialize)]
        struct ErrorResponse {
            error: Message,
        }
        let body = Limited::new(response.into_body(), MAX_ERROR_BODY)
            .collect()
            .await
            .ok()?
            .to_bytes();
        let error = serde_json::from_slice::<ErrorResponse>(&body).ok()?.error;
        return Some(Outcome::Show(error));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::os::windows::ffi::OsStringExt;
    use std::sync::mpsc;
    use std::thread;
    use zoom_auth::applink;

    const CONNECT: &str = "org.attendflow.desktop:/connect";
    const CALLBACK: &str = "org.attendflow.desktop:/oauth/callback?code=fixture&state=fixture";

    fn local_listener() -> (TcpListener, SocketAddrV4) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let SocketAddr::V4(addr) = listener.local_addr().unwrap() else {
            unreachable!();
        };
        (listener, addr)
    }

    fn read_request(stream: &mut std::net::TcpStream, addr: SocketAddrV4, url: &str) {
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "POST /api/link HTTP/1.1\r\n");
        let mut headers = std::collections::HashMap::new();
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.trim_end().split_once(':').unwrap();
            assert!(headers
                .insert(name.to_ascii_lowercase(), value.trim().to_owned())
                .is_none());
        }
        assert_eq!(headers["host"], addr.to_string());
        assert_eq!(headers["origin"], format!("http://{addr}"));
        assert_eq!(headers["content-type"], "application/json");
        let mut body = vec![0; headers["content-length"].parse().unwrap()];
        reader.read_exact(&mut body).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({ "url": url })
        );
    }

    #[test]
    fn recognizes_only_one_argument_with_the_app_scheme() {
        for args in [
            vec![],
            vec!["--help"],
            vec!["org.attendflow.desktop"],
            vec![CONNECT, "--help"],
        ] {
            assert_eq!(from_args(args.into_iter().map(OsString::from)), None);
        }
        for arg in [CONNECT, "ORG.ATTENDFLOW.DESKTOP:/invalid"] {
            assert_eq!(from_args([arg.into()].into_iter()), Some(arg.into()));
        }
        let invalid =
            OsString::from_wide(&CONNECT.encode_utf16().chain([0xd800]).collect::<Vec<_>>());
        assert_eq!(from_args([invalid.clone()].into_iter()), Some(invalid));
    }

    #[test]
    fn refused_connection_starts_the_app_only_for_connect_and_focus() {
        let (listener, addr) = local_listener();
        drop(listener);
        // A plain start probes with the focus link, so refusal must be quick:
        // default Winsock SYN retries would add about two seconds.
        let started = std::time::Instant::now();
        assert_eq!(
            forward_to(
                addr,
                CONNECT,
                &applink::parse(CONNECT).unwrap(),
                RESPONSE_TIMEOUT
            ),
            Outcome::StartApp
        );
        assert_eq!(
            forward_to(
                addr,
                CALLBACK,
                &applink::parse(CALLBACK).unwrap(),
                RESPONSE_TIMEOUT
            ),
            Outcome::Show(Message::NoPendingSignIn)
        );
        assert_eq!(
            forward_to(
                addr,
                applink::FOCUS_LINK,
                &applink::parse(applink::FOCUS_LINK).unwrap(),
                RESPONSE_TIMEOUT
            ),
            Outcome::StartApp
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn forwards_exact_request_and_maps_http_outcomes() {
        let cases = [
            (
                "200 OK",
                r#"{"ok":true,"action":"oauth_callback"}"#,
                Outcome::Delivered,
            ),
            ("204 No Content", "", Outcome::Delivered),
            (
                "400 Bad Request",
                r#"{"error":"bad_link"}"#,
                Outcome::Show(Message::BadLink),
            ),
            (
                "409 Conflict",
                r#"{"error":"no_pending_sign_in"}"#,
                Outcome::Show(Message::NoPendingSignIn),
            ),
            (
                "409 Conflict",
                r#"{"error":"state_mismatch"}"#,
                Outcome::Show(Message::StateMismatch),
            ),
            (
                "403 Forbidden",
                r#"{"error":"other"}"#,
                Outcome::Show(Message::Unavailable),
            ),
            (
                "400 Bad Request",
                "<html>",
                Outcome::Show(Message::Unavailable),
            ),
            (
                "500 Server Error",
                r#"{"error":"bad_link"}"#,
                Outcome::Show(Message::Unavailable),
            ),
        ];
        for (status, body, expected) in cases {
            let (listener, addr) = local_listener();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                read_request(&mut stream, addr, CALLBACK);
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            });
            let outcome = forward_to(
                addr,
                CALLBACK,
                &applink::parse(CALLBACK).unwrap(),
                RESPONSE_TIMEOUT,
            );
            assert_eq!(outcome, expected, "{status} {body}");
            server.join().unwrap();
        }
    }

    #[test]
    fn response_timeout_covers_stalled_headers_and_error_body() {
        for partial_response in ["", "HTTP/1.1 409 Conflict\r\nContent-Length: 32\r\n\r\n{"] {
            let (listener, addr) = local_listener();
            let (done, keep_open) = mpsc::channel();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                read_request(&mut stream, addr, CONNECT);
                stream.write_all(partial_response.as_bytes()).unwrap();
                keep_open.recv().unwrap();
            });
            let outcome = forward_to(addr, CONNECT, &AppLink::Connect, Duration::from_millis(250));
            done.send(()).unwrap();
            server.join().unwrap();
            assert_eq!(outcome, Outcome::Show(Message::Unavailable));
        }
    }
}
