//! Local app-link ingress shared by the desktop and developer login.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::os::windows::io::AsRawSocket;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{header, HeaderMap, HeaderName, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::oneshot;
use zoom_auth::applink::{self, AppLink, RECEIVER_PORT};
use zoom_auth::attempt::{Accepted, Attempts, Generation, Mode, Rejected};
use zoom_auth::{AuthError, TokenSet, TokenStore};

use crate::{config::Config, open_browser};

pub fn bind_exclusive(port: u16) -> io::Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    use windows_sys::Win32::Networking::WinSock::{
        setsockopt, WSAGetLastError, SOL_SOCKET, SO_EXCLUSIVEADDRUSE,
    };

    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    let enabled = 1_i32;
    // SAFETY: the socket is live and the option reads one initialized WinSock BOOL.
    unsafe {
        if setsockopt(
            socket.as_raw_socket() as _,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&enabled as *const i32).cast(),
            std::mem::size_of_val(&enabled) as i32,
        ) != 0
        {
            return Err(io::Error::from_raw_os_error(WSAGetLastError()));
        }
    }
    socket.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)).into())?;
    socket.listen(128)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

#[derive(Deserialize)]
struct LinkRequest {
    url: String,
}

pub async fn read_link(request: Request, port: u16) -> Result<AppLink, StatusCode> {
    if port != RECEIVER_PORT {
        return Err(StatusCode::FORBIDDEN);
    }
    let headers = request.headers();
    if !matches_header(headers, header::HOST, &format!("127.0.0.1:{port}"))
        || !matches_header(headers, header::ORIGIN, &format!("http://127.0.0.1:{port}"))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if !matches_header(headers, header::CONTENT_TYPE, "application/json") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let body = to_bytes(request.into_body(), 8 * 1024)
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let payload: LinkRequest =
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    applink::parse(&payload.url).map_err(|_| StatusCode::BAD_REQUEST)
}

fn matches_header(headers: &HeaderMap, name: HeaderName, expected: &str) -> bool {
    let mut values = headers.get_all(name).iter();
    values.next().is_some_and(|value| value == expected) && values.next().is_none()
}

pub fn read_error(status: StatusCode) -> Response {
    if status == StatusCode::BAD_REQUEST {
        (status, Json(json!({"error":"bad_link"}))).into_response()
    } else {
        status.into_response()
    }
}

pub fn rejected(error: Rejected) -> Response {
    let reason = match error {
        Rejected::NoPendingSignIn => "no_pending_sign_in",
        Rejected::StateMismatch => "state_mismatch",
    };
    (StatusCode::CONFLICT, Json(json!({"error":reason}))).into_response()
}

pub fn success(action: &str) -> Response {
    Json(json!({"ok":true,"action":action})).into_response()
}

pub fn denied() -> AuthError {
    AuthError::Denied("Zoom sign-in was denied.".into())
}

fn link_registered() -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_READ,
    };
    let path: Vec<u16> = format!(
        "Software\\Classes\\{}\\shell\\open\\command",
        applink::SCHEME
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    let mut key = std::ptr::null_mut();
    // SAFETY: `path` is NUL-terminated and `key` receives an owned handle on success.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return false;
        }
        RegCloseKey(key);
    }
    true
}

struct LoginReceiver {
    attempts: Attempts,
    done: Option<oneshot::Sender<Accepted>>,
}

async fn receive_login_link(
    State(receiver): State<Arc<Mutex<LoginReceiver>>>,
    request: Request,
) -> Response {
    let callback = match read_link(request, RECEIVER_PORT).await {
        Ok(AppLink::OAuthCallback(callback)) => callback,
        Ok(AppLink::Connect) => return read_error(StatusCode::BAD_REQUEST),
        Err(status) => return read_error(status),
    };
    let mut receiver = receiver.lock().unwrap();
    match receiver.attempts.accept_web(callback) {
        Ok(accepted) => {
            if let Some(done) = receiver.done.take() {
                let _ = done.send(accepted);
            }
            success("oauth_callback")
        }
        Err(error) => rejected(error),
    }
}

fn login_router(receiver: Arc<Mutex<LoginReceiver>>) -> Router {
    Router::new()
        .route("/api/link", post(receive_login_link))
        .with_state(receiver)
}

async fn wait_for_web_callback(
    listener: TcpListener,
    receiver: Arc<Mutex<LoginReceiver>>,
    completed: oneshot::Receiver<Accepted>,
    generation: Generation,
    deadline: std::time::Instant,
    open: impl FnOnce() -> Result<(), AuthError>,
) -> Result<Accepted> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let app = login_router(receiver.clone());
    let (shutdown, stop) = oneshot::channel();
    let mut server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stop.await;
            })
            .await
    });
    let result = match open() {
        Ok(()) => match tokio::time::timeout_at(deadline.into(), completed).await {
            Ok(Ok(accepted)) => Ok(accepted),
            _ => Err(AuthError::SignInTimeout),
        },
        Err(error) => Err(error),
    };
    if result.is_err() {
        receiver.lock().unwrap().attempts.fail_waiting(generation);
    }
    let _ = shutdown.send(());
    if tokio::time::timeout(Duration::from_secs(1), &mut server)
        .await
        .is_err()
    {
        server.abort();
    }
    Ok(result?)
}

pub fn login(config: &Config, store: &TokenStore, timeout: Duration) -> Result<TokenSet> {
    let listener = if config.mode() == Mode::Web {
        if !link_registered() {
            bail!("Run AttendFlowDesktop.exe once to register its link type, or use the loopback setting");
        }
        Some(
            bind_exclusive(RECEIVER_PORT)
                .context("AttendFlow Desktop is running: sign in from the app")?,
        )
    } else {
        None
    };
    let mut attempts = Attempts::default();
    let started = attempts
        .begin(&config.oauth(), config.mode(), timeout)?
        .expect("a new receiver has no active sign-in");
    let open = || {
        println!("Opening the browser for Zoom sign-in. Use the same account as Zoom Workplace.");
        open_browser(started.authorize_url.expose())
    };
    let (mut attempts, accepted) = if let Some(loopback) = started.loopback {
        open()?;
        let callback = loopback.wait()?;
        let accepted = attempts
            .accept_loopback(started.generation, callback)
            .map_err(|_| AuthError::SignInTimeout)?;
        (attempts, accepted)
    } else {
        let listener = listener.expect("web login has a listener");
        let (done, completed) = oneshot::channel();
        let receiver = Arc::new(Mutex::new(LoginReceiver {
            attempts,
            done: Some(done),
        }));
        let accepted = tokio::runtime::Runtime::new()?.block_on(wait_for_web_callback(
            listener,
            receiver.clone(),
            completed,
            started.generation,
            started.deadline,
            open,
        ))?;
        let attempts = std::mem::take(&mut receiver.lock().unwrap().attempts);
        (attempts, accepted)
    };
    match accepted {
        Accepted::Exchange(exchange) => {
            let generation = exchange.generation;
            let result = exchange
                .run()
                .map_err(|_| AuthError::Http("Zoom token exchange failed".into()));
            Ok(attempts
                .finish_exchange(generation, result, |tokens| store.save(tokens))
                .expect("the one-shot receiver owns the exchange")?)
        }
        Accepted::Denied => Err(denied().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;
    use zoom_auth::attempt::Started;

    fn receiver(
        timeout: Duration,
    ) -> (
        Arc<Mutex<LoginReceiver>>,
        oneshot::Receiver<Accepted>,
        Started,
    ) {
        let mut attempts = Attempts::default();
        let config = zoom_auth::OAuthConfig {
            client_id: "test-client".into(),
            redirect_uri: applink::WEB_REDIRECT_URI.into(),
        };
        let started = attempts
            .begin(&config, Mode::Web, timeout)
            .unwrap()
            .unwrap();
        let (done, completed) = oneshot::channel();
        (
            Arc::new(Mutex::new(LoginReceiver {
                attempts,
                done: Some(done),
            })),
            completed,
            started,
        )
    }

    #[test]
    fn loopback_bind_is_exclusive() {
        use socket2::{Domain, Protocol, Socket, Type};

        let owner = bind_exclusive(0).unwrap();
        let address = owner.local_addr().unwrap();
        assert_eq!(address.ip(), Ipv4Addr::LOCALHOST);
        assert!(bind_exclusive(address.port()).is_err());
        let second = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).unwrap();
        second.set_reuse_address(true).unwrap();
        assert!(second.bind(&address.into()).is_err());
    }

    #[tokio::test]
    async fn developer_login_only_hands_off_one_matching_callback() {
        let (receiver, mut completed, started) = receiver(Duration::from_secs(10));
        let url = url::Url::parse(started.authorize_url.expose()).unwrap();
        let state = url.query_pairs().find(|(key, _)| key == "state").unwrap().1;
        let api = login_router(receiver);
        for (link, status, body) in [
            (
                "org.attendflow.desktop:/connect".to_owned(),
                StatusCode::BAD_REQUEST,
                json!({"error":"bad_link"}),
            ),
            (
                "org.attendflow.desktop:/oauth/callback?state=unmatched&code=fixture".to_owned(),
                StatusCode::CONFLICT,
                json!({"error":"state_mismatch"}),
            ),
            (
                format!("org.attendflow.desktop:/oauth/callback?state={state}&code=fixture"),
                StatusCode::OK,
                json!({"ok":true,"action":"oauth_callback"}),
            ),
            (
                format!("org.attendflow.desktop:/oauth/callback?state={state}&code=fixture"),
                StatusCode::CONFLICT,
                json!({"error":"no_pending_sign_in"}),
            ),
        ] {
            let request = Request::post("/api/link")
                .header(header::HOST, format!("127.0.0.1:{RECEIVER_PORT}"))
                .header(header::ORIGIN, format!("http://127.0.0.1:{RECEIVER_PORT}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"url":link}).to_string()))
                .unwrap();
            let response = api.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status);
            let received = to_bytes(response.into_body(), 1024).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&received).unwrap(),
                body
            );
        }
        assert!(matches!(completed.try_recv(), Ok(Accepted::Exchange(_))));
    }

    #[tokio::test]
    async fn developer_login_stops_waiting_at_its_deadline() {
        let (receiver, completed, started) = receiver(Duration::from_millis(15));
        let listener = bind_exclusive(0).unwrap();
        let result = wait_for_web_callback(
            listener,
            receiver.clone(),
            completed,
            started.generation,
            started.deadline,
            || Ok(()),
        )
        .await;
        assert!(
            matches!(result, Err(error) if matches!(error.downcast_ref(), Some(AuthError::SignInTimeout)))
        );
        assert!(!receiver.lock().unwrap().attempts.is_active());
    }
}
