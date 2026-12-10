//! Single-current-attempt state machine. Callers use one lock for transitions
//! and for token-store writes so sign-out can invalidate an in-flight exchange.

use std::time::{Duration, Instant};

use crate::applink::{Callback, CallbackOutcome};
use crate::{authorize_url, loopback, pkce, token, AuthError, OAuthConfig, Secret, TokenSet};

pub const RECEIVE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Web,
    Loopback,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Loopback => "loopback",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Generation(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Waiting,
    Exchanging,
    Done,
    Failed,
}

struct Attempt {
    generation: Generation,
    mode: Mode,
    cfg: OAuthConfig,
    state: Secret,
    verifier: Secret,
    authorize_url: Secret,
    deadline: Instant,
    phase: Phase,
    loopback_cancellation: Option<loopback::Cancellation>,
}

#[derive(Default)]
pub struct Attempts {
    next_generation: u64,
    current: Option<Attempt>,
}

pub struct Started {
    pub generation: Generation,
    pub authorize_url: Secret,
    pub deadline: Instant,
    pub loopback: Option<LoopbackReceiver>,
}

pub struct LoopbackReceiver {
    server: loopback::LoopbackServer,
    state: Secret,
    deadline: Instant,
}

impl LoopbackReceiver {
    /// Respond to the browser only after the owner has consumed the callback.
    pub fn wait<T>(
        self,
        accept: impl FnOnce(CallbackOutcome) -> Option<T>,
    ) -> Result<Option<T>, AuthError> {
        self.server
            .wait_until(self.state.expose(), self.deadline, accept)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    NoPendingSignIn,
    StateMismatch,
}

pub enum Accepted {
    Exchange(Exchange),
    Denied,
}

pub struct Exchange {
    pub generation: Generation,
    cfg: OAuthConfig,
    code: Secret,
    verifier: Secret,
}

impl Exchange {
    pub fn run(self) -> Result<TokenSet, AuthError> {
        token::exchange_code(
            &self.cfg.client_id,
            &self.code,
            &self.cfg.redirect_uri,
            &self.verifier,
        )
    }
}

impl Attempts {
    pub fn is_active(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|attempt| matches!(attempt.phase, Phase::Waiting | Phase::Exchanging))
    }

    pub fn waiting_url(&self, now: Instant) -> Option<(Generation, Secret)> {
        let attempt = self.current.as_ref()?;
        (attempt.phase == Phase::Waiting && now < attempt.deadline)
            .then(|| (attempt.generation, attempt.authorize_url.clone()))
    }

    pub fn expire_waiting(&mut self, now: Instant) -> bool {
        let Some(attempt) = self
            .current
            .as_mut()
            .filter(|attempt| attempt.phase == Phase::Waiting && now >= attempt.deadline)
        else {
            return false;
        };
        attempt.fail();
        true
    }

    /// A running attempt always retains its original verifier and redirect.
    pub fn begin(
        &mut self,
        cfg: &OAuthConfig,
        mode: Mode,
        timeout: Duration,
    ) -> Result<Option<Started>, AuthError> {
        self.expire_waiting(Instant::now());
        if self.is_active() {
            return Ok(None);
        }
        if cfg.client_id.trim().is_empty() {
            return Err(AuthError::Config("client_id is empty".into()));
        }
        let mut cfg = cfg.clone();
        let server = match mode {
            Mode::Web => {
                validate_web_redirect(&cfg.redirect_uri)?;
                None
            }
            Mode::Loopback => {
                let mut target = loopback::parse_redirect(&cfg.redirect_uri)?;
                target.port = 0;
                let server = loopback::LoopbackServer::bind(target)?;
                cfg.redirect_uri = loopback::with_port(&cfg.redirect_uri, server.port())?;
                Some(server)
            }
        };
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| AuthError::Config("sign-in timeout is too large".into()))?;
        let pkce = pkce::Pkce::generate();
        let state = Secret::new(pkce::random_state());
        let url = Secret::new(authorize_url(&cfg, &pkce.challenge, state.expose()));
        self.next_generation += 1;
        let generation = Generation(self.next_generation);
        log::info!(
            "Zoom sign-in (client_id={}, mode={}, redirect={})",
            cfg.client_id,
            mode.as_str(),
            cfg.redirect_uri
        );
        self.current = Some(Attempt {
            generation,
            mode,
            cfg,
            state: state.clone(),
            verifier: pkce.verifier,
            authorize_url: url.clone(),
            deadline,
            phase: Phase::Waiting,
            loopback_cancellation: server.as_ref().map(loopback::LoopbackServer::cancellation),
        });
        Ok(Some(Started {
            generation,
            authorize_url: url,
            deadline,
            loopback: server.map(|server| LoopbackReceiver {
                server,
                state,
                deadline,
            }),
        }))
    }

    pub fn accept_web(&mut self, callback: Callback) -> Result<Accepted, Rejected> {
        let attempt = self.waiting(Mode::Web)?;
        if !pkce::state_matches(attempt.state.expose(), callback.state.expose()) {
            return Err(Rejected::StateMismatch);
        }
        Ok(attempt.accept(callback.outcome))
    }

    pub fn accept_loopback(
        &mut self,
        generation: Generation,
        outcome: CallbackOutcome,
    ) -> Result<Accepted, Rejected> {
        let attempt = self.waiting(Mode::Loopback)?;
        if attempt.generation != generation {
            return Err(Rejected::NoPendingSignIn);
        }
        Ok(attempt.accept(outcome))
    }

    fn waiting(&mut self, mode: Mode) -> Result<&mut Attempt, Rejected> {
        self.current
            .as_mut()
            .filter(|attempt| {
                attempt.mode == mode
                    && attempt.phase == Phase::Waiting
                    && Instant::now() < attempt.deadline
            })
            .ok_or(Rejected::NoPendingSignIn)
    }

    pub fn fail_waiting(&mut self, generation: Generation) -> bool {
        let Some(attempt) = self
            .current
            .as_mut()
            .filter(|attempt| attempt.generation == generation && attempt.phase == Phase::Waiting)
        else {
            return false;
        };
        attempt.fail();
        true
    }

    pub fn invalidate(&mut self) {
        self.current = None;
    }

    /// Run `save` while the same lock used to invalidate attempts is held.
    /// A caller may also update its connection state under that lock.
    pub fn finish_exchange(
        &mut self,
        generation: Generation,
        result: Result<TokenSet, AuthError>,
        save: impl FnOnce(&TokenSet) -> Result<(), AuthError>,
    ) -> Option<Result<TokenSet, AuthError>> {
        let attempt = self.current.as_mut().filter(|attempt| {
            attempt.generation == generation && attempt.phase == Phase::Exchanging
        })?;
        let result = result.and_then(|tokens| {
            save(&tokens)?;
            Ok(tokens)
        });
        attempt.phase = if result.is_ok() {
            Phase::Done
        } else {
            Phase::Failed
        };
        Some(result)
    }
}

impl Attempt {
    fn fail(&mut self) {
        self.phase = Phase::Failed;
        self.loopback_cancellation = None;
    }

    fn accept(&mut self, outcome: CallbackOutcome) -> Accepted {
        match outcome {
            CallbackOutcome::Code(code) => {
                self.phase = Phase::Exchanging;
                Accepted::Exchange(Exchange {
                    generation: self.generation,
                    cfg: self.cfg.clone(),
                    code,
                    verifier: self.verifier.clone(),
                })
            }
            CallbackOutcome::Denied => {
                self.fail();
                Accepted::Denied
            }
        }
    }
}

/// Keep the configured spelling for the OAuth request, but allow only an
/// unambiguous HTTPS redirect with no user info or fragment.
pub fn validate_web_redirect(uri: &str) -> Result<(), AuthError> {
    let invalid = || AuthError::Config("redirect_uri must be an https:// URL".into());
    if !uri.starts_with("https://") || uri.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return Err(invalid());
    }
    let url = url::Url::parse(uri).map_err(|_| invalid())?;
    if url.host().is_none()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::applink::WEB_REDIRECT_URI;

    fn web() -> OAuthConfig {
        OAuthConfig {
            client_id: "test-client".into(),
            redirect_uri: WEB_REDIRECT_URI.into(),
        }
    }

    fn state(started: &Started) -> Secret {
        let url = url::Url::parse(started.authorize_url.expose()).unwrap();
        let state = url.query_pairs().find(|(key, _)| key == "state").unwrap().1;
        Secret::new(state.into_owned())
    }

    fn code(state: Secret) -> Callback {
        Callback {
            state,
            outcome: CallbackOutcome::Code(Secret::new("example-code")),
        }
    }

    fn tokens() -> TokenSet {
        TokenSet {
            access_token: Secret::new("example-token"),
            refresh_token: None,
            expires_at: 0,
            scope: String::new(),
            client_id: web().client_id,
        }
    }

    #[test]
    fn waiting_attempt_reopens_then_consumes_only_matching_state_once() {
        let mut attempts = Attempts::default();
        assert!(matches!(
            attempts.accept_web(code(Secret::new("none"))),
            Err(Rejected::NoPendingSignIn)
        ));
        let started = attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        let state = state(&started);
        assert_eq!(
            attempts.waiting_url(Instant::now()).unwrap(),
            (started.generation, started.authorize_url.clone())
        );
        assert!(attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .is_none());
        assert!(matches!(
            attempts.accept_web(Callback {
                state: Secret::new("wrong"),
                outcome: CallbackOutcome::Denied
            }),
            Err(Rejected::StateMismatch)
        ));
        assert_eq!(
            attempts.waiting_url(Instant::now()).unwrap(),
            (started.generation, started.authorize_url.clone())
        );
        let Ok(Accepted::Exchange(exchange)) = attempts.accept_web(code(state.clone())) else {
            panic!("matching callback should start an exchange");
        };
        assert_eq!(exchange.generation, started.generation);
        assert_eq!(exchange.cfg.redirect_uri, WEB_REDIRECT_URI);
        let url = url::Url::parse(started.authorize_url.expose()).unwrap();
        let challenge = url
            .query_pairs()
            .find(|(key, _)| key == "code_challenge")
            .unwrap()
            .1;
        assert_eq!(pkce::challenge_for(exchange.verifier.expose()), challenge);
        assert!(attempts.waiting_url(Instant::now()).is_none());
        assert!(attempts.is_active());
        assert!(!attempts.fail_waiting(started.generation));
        assert!(attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .is_none());
        assert!(matches!(
            attempts.accept_web(code(state)),
            Err(Rejected::NoPendingSignIn)
        ));
        let mut writes = 0;
        let result = attempts.finish_exchange(exchange.generation, Ok(tokens()), |_| {
            writes += 1;
            Ok(())
        });
        assert!(matches!(result, Some(Ok(_))));
        assert_eq!(writes, 1);
        assert!(attempts
            .finish_exchange(exchange.generation, Ok(tokens()), |_| panic!(
                "duplicate write"
            ))
            .is_none());
        assert!(!attempts.is_active());
        assert!(attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .is_some());
    }

    #[test]
    fn accepts_zoom_state_prefix_and_rejects_too_short_wrong_or_long_states() {
        let mut attempts = Attempts::default();
        let started = attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        let full = state(&started);
        assert_eq!(full.expose().len(), 32);
        let prefix = &full.expose()[..5];
        let wrong_head = if prefix.starts_with('A') { 'B' } else { 'A' };
        for invalid in [
            prefix[..4].to_owned(),
            format!("{wrong_head}{}", &prefix[1..]),
            format!("{}A", full.expose()),
        ] {
            assert!(matches!(
                attempts.accept_web(code(Secret::new(invalid))),
                Err(Rejected::StateMismatch)
            ));
            assert!(attempts.waiting_url(Instant::now()).is_some());
        }
        assert!(matches!(
            attempts.accept_web(code(Secret::new(prefix))),
            Ok(Accepted::Exchange(_))
        ));
    }

    #[test]
    fn sign_out_and_replacement_both_prevent_a_late_token_write() {
        let mut attempts = Attempts::default();
        let old = attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        assert!(matches!(
            attempts.accept_web(code(state(&old))),
            Ok(Accepted::Exchange(_))
        ));
        attempts.invalidate();
        assert!(attempts
            .finish_exchange(old.generation, Ok(tokens()), |_| panic!(
                "signed-out attempt saved tokens"
            ))
            .is_none());
        let new = attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        assert!(matches!(
            attempts.accept_web(code(state(&new))),
            Ok(Accepted::Exchange(_))
        ));
        assert!(attempts
            .finish_exchange(old.generation, Ok(tokens()), |_| panic!(
                "replaced attempt saved tokens"
            ))
            .is_none());
        let failed = attempts.finish_exchange(new.generation, Ok(tokens()), |_| {
            Err(AuthError::Store("test write failure".into()))
        });
        assert!(matches!(failed, Some(Err(AuthError::Store(_)))));
        assert!(!attempts.is_active());
    }

    #[test]
    fn matching_denial_ends_waiting_and_expired_callback_is_rejected() {
        let mut attempts = Attempts::default();
        let expired = attempts
            .begin(&web(), Mode::Web, Duration::ZERO)
            .unwrap()
            .unwrap();
        assert!(attempts.waiting_url(Instant::now()).is_none());
        assert!(matches!(
            attempts.accept_web(code(state(&expired))),
            Err(Rejected::NoPendingSignIn)
        ));
        let current = attempts
            .begin(&web(), Mode::Web, RECEIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        assert!(!attempts.fail_waiting(expired.generation));
        let denied = Callback {
            state: state(&current),
            outcome: CallbackOutcome::Denied,
        };
        assert!(matches!(attempts.accept_web(denied), Ok(Accepted::Denied)));
        assert!(!attempts.is_active());
        assert!(matches!(
            attempts.accept_web(code(state(&current))),
            Err(Rejected::NoPendingSignIn)
        ));
    }

    #[test]
    fn loopback_attempt_declines_web_callbacks_and_accepts_its_own_delivery() {
        let mut attempts = Attempts::default();
        let cfg = OAuthConfig {
            redirect_uri: "http://127.0.0.1:47811/callback".into(),
            ..web()
        };
        let started = attempts
            .begin(&cfg, Mode::Loopback, RECEIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        assert!(started.loopback.is_some());
        assert!(matches!(
            attempts.accept_web(code(state(&started))),
            Err(Rejected::NoPendingSignIn)
        ));
        assert!(matches!(
            attempts.accept_loopback(Generation(0), CallbackOutcome::Denied),
            Err(Rejected::NoPendingSignIn)
        ));
        assert!(matches!(
            attempts.accept_loopback(started.generation, CallbackOutcome::Denied),
            Ok(Accepted::Denied)
        ));
    }

    #[test]
    fn invalidated_loopback_attempt_cannot_complete_a_queued_callback() {
        use std::io::Write;
        use std::net::TcpStream;

        let mut attempts = Attempts::default();
        let cfg = OAuthConfig {
            redirect_uri: "http://127.0.0.1:0/callback".into(),
            ..web()
        };
        let started = attempts
            .begin(&cfg, Mode::Loopback, RECEIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        let url = url::Url::parse(started.authorize_url.expose()).unwrap();
        let redirect = url
            .query_pairs()
            .find(|(key, _)| key == "redirect_uri")
            .unwrap()
            .1;
        let redirect = url::Url::parse(&redirect).unwrap();
        let mut browser = TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).unwrap();
        write!(
            browser,
            "GET /callback?code=fixture&state={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            state(&started).expose()
        )
        .unwrap();

        attempts.invalidate();
        assert!(started
            .loopback
            .unwrap()
            .wait::<()>(|_| panic!("invalidated callback was delivered"))
            .unwrap()
            .is_none());
        assert!(TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).is_err());
    }

    #[test]
    fn each_loopback_attempt_gets_its_own_ephemeral_port() {
        let cfg = OAuthConfig {
            redirect_uri: "http://127.0.0.1:47811/callback".into(),
            ..web()
        };
        let start =
            |cfg: &OAuthConfig| Attempts::default().begin(cfg, Mode::Loopback, RECEIVE_TIMEOUT);
        let first = start(&cfg).unwrap().unwrap();
        let second = start(&cfg).unwrap().unwrap();
        let redirect = |started: &Started| {
            let url = url::Url::parse(started.authorize_url.expose()).unwrap();
            let (_, redirect) = url
                .query_pairs()
                .find(|(key, _)| key == "redirect_uri")
                .unwrap();
            url::Url::parse(&redirect).unwrap()
        };
        let first_redirect = redirect(&first);
        assert_eq!(
            (first_redirect.host_str(), first_redirect.path()),
            (Some("127.0.0.1"), "/callback")
        );
        assert_ne!(first_redirect.port(), redirect(&second).port());
        assert!(matches!(
            start(&OAuthConfig {
                client_id: " ".into(),
                ..cfg
            }),
            Err(AuthError::Config(_))
        ));
    }
}
