use super::*;
use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request};
use tower::ServiceExt;
use zoom_auth::applink::WEB_REDIRECT_URI;
use zoom_auth::attempt::Mode;

const HOST: &str = "127.0.0.1:47812";
const ORIGIN: &str = "http://127.0.0.1:47812";

fn app(port: u16) -> App {
    App {
        proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Default::default(),
        session: Default::default(),
        shutdown: Default::default(),
        port,
        allowed: vec!["http://localhost:5173".into()],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: Arc::new(Store::open(":memory:").unwrap()),
        provider: Arc::new(StubRecordProvider),
        record_updates: Default::default(),
        link: Default::default(),
    }
}

fn router(app: App) -> Router {
    Router::new()
        .route("/api/zoom/sign-in", post(api_zoom_sign_in))
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            host_guard,
        ))
        .merge(link_routes())
        .with_state(app)
}

fn request(link: &str) -> Request<Body> {
    Request::post("/api/link")
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"url":link}).to_string()))
        .unwrap()
}

async fn assert_response(
    router: &Router,
    request: Request<Body>,
    status: StatusCode,
    body: Option<Value>,
) {
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), status);
    assert!(!response
        .headers()
        .keys()
        .any(|h| h.as_str().starts_with("access-control-")));
    if let Some(expected) = body {
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
    }
}

#[tokio::test]
async fn link_route_requires_exact_headers_and_post() {
    let app = app(RECEIVER_PORT);
    // Prevent a valid Connect request from touching the real token store or browser.
    app.link.auth.lock().unwrap().signing_out = true;
    let router = router(app);
    let connect = "org.attendflow.desktop:/connect";
    for (name, value) in [
        (header::HOST, None),
        (header::HOST, Some("localhost:47812")),
        (header::HOST, Some("localhost:5173")),
        (header::HOST, Some("127.0.0.1")),
        (header::HOST, Some("example.test:47812")),
        (header::HOST, Some("127.0.0.1:8310")),
        (header::ORIGIN, None),
        (header::ORIGIN, Some("null")),
        (header::ORIGIN, Some("http://localhost:5173")),
        (header::ORIGIN, Some("http://localhost:47812")),
        (header::ORIGIN, Some("http://127.0.0.1:47812/")),
        (header::ORIGIN, Some("https://127.0.0.1:47812")),
    ] {
        let mut req = request(connect);
        req.headers_mut().remove(&name);
        if let Some(value) = value {
            req.headers_mut().insert(name, value.parse().unwrap());
        }
        assert_response(&router, req, StatusCode::FORBIDDEN, None).await;
    }
    let mut duplicate = request(connect);
    duplicate
        .headers_mut()
        .append(header::ORIGIN, ORIGIN.parse().unwrap());
    assert_response(&router, duplicate, StatusCode::FORBIDDEN, None).await;
    for method in [Method::GET, Method::OPTIONS, Method::PUT] {
        let mut req = request(connect);
        *req.method_mut() = method;
        assert_response(&router, req, StatusCode::METHOD_NOT_ALLOWED, None).await;
    }
    assert_response(
        &router,
        request(connect),
        StatusCode::OK,
        Some(json!({"ok":true,"action":"connect"})),
    )
    .await;
}

#[tokio::test]
async fn link_route_rejects_bad_payloads_and_limits_body() {
    let app = app(RECEIVER_PORT);
    app.link.auth.lock().unwrap().signing_out = true;
    let router = router(app);
    for body in [
        "{",
        "{}",
        r#"{"url":3}"#,
        r#"{"url":"org.attendflow.desktop://connect"}"#,
    ] {
        let mut req = request("");
        *req.body_mut() = Body::from(body);
        assert_response(
            &router,
            req,
            StatusCode::BAD_REQUEST,
            Some(json!({"error":"bad_link"})),
        )
        .await;
    }
    let connect = "org.attendflow.desktop:/connect";
    for content_type in [None, Some("text/plain")] {
        let mut req = request(connect);
        req.headers_mut().remove(header::CONTENT_TYPE);
        if let Some(value) = content_type {
            req.headers_mut()
                .insert(header::CONTENT_TYPE, value.parse().unwrap());
        }
        assert_response(
            &router,
            req,
            StatusCode::BAD_REQUEST,
            Some(json!({"error":"bad_link"})),
        )
        .await;
    }
    for (length, status, body) in [
        (8192, StatusCode::OK, json!({"ok":true,"action":"connect"})),
        (8193, StatusCode::BAD_REQUEST, json!({"error":"bad_link"})),
    ] {
        let mut req = request(connect);
        let padded = format!("{:<length$}", json!({"url":connect}).to_string());
        *req.body_mut() = Body::from(padded);
        assert_response(&router, req, status, Some(body)).await;
    }
}

fn config(mode: Mode) -> Config {
    Config {
        client_id: "test-client".into(),
        redirect_uri: WEB_REDIRECT_URI.into(),
        loopback_redirect_uri: if mode == Mode::Loopback {
            "http://127.0.0.1:8310/callback".into()
        } else {
            String::new()
        },
        ..Config::default()
    }
}

fn begin(a: &App, mode: Mode) -> zoom_auth::attempt::Started {
    a.link
        .auth
        .lock()
        .unwrap()
        .attempts
        .begin(&config(mode).oauth(), mode, RECEIVE_TIMEOUT)
        .unwrap()
        .unwrap()
}

fn state(url: &str) -> String {
    url::Url::parse(url)
        .unwrap()
        .query_pairs()
        .find(|(name, _)| name == "state")
        .unwrap()
        .1
        .into_owned()
}

#[tokio::test]
async fn link_callback_checks_mode_and_state_then_consumes_once() {
    let app = app(RECEIVER_PORT);
    let router = router(app.clone());
    let link = |state: &str| {
        format!("org.attendflow.desktop:/oauth/callback?error=access_denied&error_description=untrusted&state={state}")
    };
    let no_attempt = json!({"error":"no_pending_sign_in"});
    assert_response(
        &router,
        request(&link("other-state")),
        StatusCode::CONFLICT,
        Some(no_attempt.clone()),
    )
    .await;
    let loopback = begin(&app, Mode::Loopback);
    assert_response(
        &router,
        request(&link(&state(loopback.authorize_url.expose()))),
        StatusCode::CONFLICT,
        Some(no_attempt.clone()),
    )
    .await;
    app.link.auth.lock().unwrap().attempts.invalidate();
    let web = begin(&app, Mode::Web);
    assert_response(
        &router,
        request(&link("other-state")),
        StatusCode::CONFLICT,
        Some(json!({"error":"state_mismatch"})),
    )
    .await;
    let state = state(web.authorize_url.expose());
    assert_response(
        &router,
        request(&link(&state[..4])),
        StatusCode::CONFLICT,
        Some(json!({"error":"state_mismatch"})),
    )
    .await;
    assert_response(
        &router,
        request(&link(&state[..5])),
        StatusCode::OK,
        Some(json!({"ok":true,"action":"oauth_callback"})),
    )
    .await;
    let status = app.link.status.lock().unwrap().clone();
    assert_eq!(status.reason, "sign_in_denied");
    assert_eq!(status.detail, "Zoom sign-in was denied.");
    assert_response(
        &router,
        request(&link(&state)),
        StatusCode::CONFLICT,
        Some(no_attempt),
    )
    .await;
}

#[tokio::test]
async fn alternate_port_rejects_link_and_web_sign_in() {
    let app = app(8310);
    let router = router(app.clone());
    assert_response(
        &router,
        request("org.attendflow.desktop:/connect"),
        StatusCode::FORBIDDEN,
        None,
    )
    .await;
    let response = start_sign_in(
        &app,
        || Ok(config(Mode::Web)),
        |_| false,
        |_| panic!("browser opened"),
    );
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"error":"web_sign_in_needs_port_47812"})
    );
    // The hidden mode is allowed to reach browser opening on an alternate port.
    let response = start_sign_in(
        &app,
        || Ok(config(Mode::Loopback)),
        |_| false,
        |url| {
            assert_ne!(state(url), "");
            Err(AuthError::Config("fixture browser failure".into()))
        },
    );
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(app.link.status.lock().unwrap().reason, "sign_in_failed");
}

#[test]
fn connect_reopens_waiting_and_does_not_open_signed_in_or_exchanging() {
    let app = app(RECEIVER_PORT);
    let response = start_sign_in(
        &app,
        || Ok(config(Mode::Web)),
        |_| true,
        |_| panic!("browser opened"),
    );
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert!(!app.link.auth.lock().unwrap().attempts.is_active());
    let started = begin(&app, Mode::Web);
    let response = start_sign_in(
        &app,
        || panic!("config reloaded"),
        |_| false,
        |url| {
            assert_eq!(url, started.authorize_url.expose());
            Ok(())
        },
    );
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let callback = zoom_auth::applink::parse(&format!(
        "org.attendflow.desktop:/oauth/callback?code=fixture&state={}",
        state(started.authorize_url.expose()),
    ))
    .unwrap();
    let AppLink::OAuthCallback(callback) = callback else {
        panic!("expected callback")
    };
    assert!(matches!(
        app.link.auth.lock().unwrap().attempts.accept_web(callback),
        Ok(Accepted::Exchange(_))
    ));
    let response = start_sign_in(
        &app,
        || panic!("config reloaded"),
        |_| false,
        |_| panic!("browser opened"),
    );
    assert_eq!(response.status(), StatusCode::ACCEPTED);
}

#[test]
fn connect_starts_a_web_sign_in_when_signed_out() {
    let app = app(RECEIVER_PORT);
    let mut opened = String::new();
    let response = start_sign_in(
        &app,
        || Ok(config(Mode::Web)),
        |_| false,
        |url| {
            opened = url.into();
            Ok(())
        },
    );
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(app.link.status.lock().unwrap().state, ZoomState::SigningIn);
    let auth = app.link.auth.lock().unwrap();
    assert_eq!(
        auth.attempts
            .waiting_url(Instant::now())
            .unwrap()
            .1
            .expose(),
        opened
    );
    let url = url::Url::parse(&opened).unwrap();
    assert!(url
        .query_pairs()
        .any(|(name, value)| name == "redirect_uri" && value == WEB_REDIRECT_URI));
}

#[test]
fn browser_open_leaves_auth_unlocked_and_late_failure_preserves_callback() {
    for reopen in [false, true] {
        let app = app(RECEIVER_PORT);
        if reopen {
            begin(&app, Mode::Web);
        }
        let response = start_sign_in(
            &app,
            || Ok(config(Mode::Web)),
            |_| false,
            |url| {
                let AppLink::OAuthCallback(callback) = zoom_auth::applink::parse(&format!(
                    "org.attendflow.desktop:/oauth/callback?error=access_denied&state={}",
                    state(url),
                ))
                .unwrap() else {
                    panic!("expected callback")
                };
                let mut auth = app.link.auth.try_lock().expect("browser held auth lock");
                handle_callback(&app, auth.attempts.accept_web(callback).unwrap());
                Err(AuthError::Config("fixture browser failure".into()))
            },
        );
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(app.link.status.lock().unwrap().reason, "sign_in_denied");
    }
}

fn matching_callback(url: &str) -> zoom_auth::applink::Callback {
    let AppLink::OAuthCallback(callback) = zoom_auth::applink::parse(&format!(
        "org.attendflow.desktop:/oauth/callback?code=fixture&state={}",
        state(url),
    ))
    .unwrap() else {
        panic!("expected callback")
    };
    callback
}

#[test]
fn failed_reopen_keeps_the_waiting_attempt_for_the_first_tab() {
    let app = app(RECEIVER_PORT);
    let started = begin(&app, Mode::Web);
    let response = start_sign_in(
        &app,
        || panic!("config reloaded"),
        |_| false,
        |_| Err(AuthError::Config("fixture browser failure".into())),
    );
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let mut auth = app.link.auth.lock().unwrap();
    assert!(auth.attempts.waiting_url(Instant::now()).is_some());
    assert!(matches!(
        auth.attempts
            .accept_web(matching_callback(started.authorize_url.expose())),
        Ok(Accepted::Exchange(_))
    ));
}

#[test]
fn failed_first_launch_ends_the_attempt_unless_a_reopen_showed_the_page() {
    let failing = app(RECEIVER_PORT);
    let response = start_sign_in(
        &failing,
        || Ok(config(Mode::Web)),
        |_| false,
        |_| Err(AuthError::Config("fixture browser failure".into())),
    );
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(!failing.link.auth.lock().unwrap().attempts.is_active());
    assert_eq!(failing.link.status.lock().unwrap().reason, "sign_in_failed");

    let app = app(RECEIVER_PORT);
    let mut first_url = String::new();
    let response = start_sign_in(
        &app,
        || Ok(config(Mode::Web)),
        |_| false,
        |url| {
            first_url = url.into();
            // A second Connect arrives while the first launch is still failing.
            let reopened = start_sign_in(&app, || panic!("config reloaded"), |_| false, |_| Ok(()));
            assert_eq!(reopened.status(), StatusCode::ACCEPTED);
            Err(AuthError::Config("fixture browser failure".into()))
        },
    );
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let mut auth = app.link.auth.lock().unwrap();
    assert!(matches!(
        auth.attempts.accept_web(matching_callback(&first_url)),
        Ok(Accepted::Exchange(_))
    ));
}

#[test]
fn sign_in_retries_after_deadline_without_waiting_for_timeout_worker() {
    let app = app(RECEIVER_PORT);
    let expired = app
        .link
        .auth
        .lock()
        .unwrap()
        .attempts
        .begin(&config(Mode::Web).oauth(), Mode::Web, Duration::ZERO)
        .unwrap()
        .unwrap();
    let response = start_sign_in(
        &app,
        || Ok(config(Mode::Web)),
        |_| false,
        |url| {
            assert_ne!(url, expired.authorize_url.expose());
            Ok(())
        },
    );
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    fail_waiting(&app, expired.generation, &AuthError::SignInTimeout);
    assert_eq!(app.link.status.lock().unwrap().state, ZoomState::SigningIn);
}

#[test]
fn old_timeout_and_sdk_status_cannot_overwrite_a_replacement() {
    let app = app(RECEIVER_PORT);
    let old = begin(&app, Mode::Web);
    let old_revision = app.link.auth.lock().unwrap().revision;
    {
        let mut auth = app.link.auth.lock().unwrap();
        auth.revision += 1;
        auth.attempts.invalidate();
    }
    let new = begin(&app, Mode::Web);
    set_zoom(&app, ZoomStatus::new(ZoomState::SigningIn, ""));
    fail_waiting(&app, old.generation, &AuthError::SignInTimeout);
    set_sdk_zoom(
        &app,
        old_revision,
        ZoomStatus::new(ZoomState::Connected, ""),
    );
    assert_eq!(app.link.status.lock().unwrap().state, ZoomState::SigningIn);
    fail_waiting(&app, new.generation, &AuthError::SignInTimeout);
    assert_eq!(app.link.status.lock().unwrap().reason, "sign_in_timeout");
    set_sdk_zoom(
        &app,
        old_revision,
        ZoomStatus::new(ZoomState::Connected, ""),
    );
    assert_eq!(app.link.status.lock().unwrap().reason, "sign_in_timeout");
}

#[test]
fn sdk_refresh_saves_only_if_the_auth_revision_is_still_current() {
    let app = app(RECEIVER_PORT);
    let store = TokenStore::new(std::env::temp_dir().join(format!(
        "attendflow-refresh-test-{}-{}.dpapi",
        std::process::id(),
        now()
    )));
    let tokens = |access: &str| TokenSet {
        client_id: "test-client".into(),
        access_token: zoom_auth::Secret::new(access),
        refresh_token: Some(zoom_auth::Secret::new("fixture-refresh")),
        scope: String::new(),
        expires_at: 0,
    };
    store.save(&tokens("original")).unwrap();
    let current = sdk_tokens(&app, 0, &store, "test-client", true, |client, token| {
        assert_eq!(client, "test-client");
        assert_eq!(token.expose(), "fixture-refresh");
        Ok(tokens("fresh"))
    });
    assert!(current.is_ok());
    assert_eq!(
        store.load().unwrap().unwrap().access_token.expose(),
        "fresh"
    );
    let stale = sdk_tokens(&app, 0, &store, "test-client", true, |_, _| {
        let mut auth = app.link.auth.lock().unwrap();
        auth.attempts.invalidate();
        auth.revision += 1;
        store.clear().unwrap();
        Ok(tokens("obsolete"))
    });
    assert!(matches!(stale, Err(AuthError::NotSignedIn)));
    assert!(store.load().unwrap().is_none());
}
