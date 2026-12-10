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
    pub fn wait(self) -> Result<CallbackOutcome, AuthError> {
        self.server.wait_until(self.state.expose(), self.deadline)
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

    pub fn waiting_url(&self) -> Option<Secret> {
        let attempt = self.current.as_ref()?;
        (attempt.phase == Phase::Waiting && Instant::now() < attempt.deadline)
            .then(|| attempt.authorize_url.clone())
    }

    /// A running attempt always retains its original verifier and redirect.
    pub fn begin(
        &mut self,
        cfg: &OAuthConfig,
        mode: Mode,
        timeout: Duration,
    ) -> Result<Option<Started>, AuthError> {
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
        if attempt.state != callback.state {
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
        attempt.phase = Phase::Failed;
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
                self.phase = Phase::Failed;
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
