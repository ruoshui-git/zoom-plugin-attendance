//! Wire format shared by the Windows launcher and both OAuth receivers.

use crate::Secret;

pub const SCHEME: &str = "org.attendflow.desktop";
pub const RECEIVER_PORT: u16 = 47812;
pub const WEB_REDIRECT_URI: &str = "https://www.attendflow.org/desktop/oauth/callback/";
/// Sent by the launcher on a plain start so a second start focuses the running app.
pub const FOCUS_LINK: &str = "org.attendflow.desktop:/focus";

#[derive(Debug, PartialEq, Eq)]
pub enum AppLink {
    Connect,
    /// Bring the running app's window to the front; never starts sign-in.
    Focus,
    OAuthCallback(Callback),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Callback {
    pub state: Secret,
    pub outcome: CallbackOutcome,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CallbackOutcome {
    Code(Secret),
    Denied,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("bad_link")]
pub struct BadLink;

pub fn has_scheme(input: &str) -> bool {
    input
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(SCHEME))
}

pub fn parse(input: &str) -> Result<AppLink, BadLink> {
    if input.len() > 4096
        || input.bytes().any(|b| b.is_ascii_control() || b == b' ')
        || input.contains('#')
        || !has_scheme(input)
    {
        return Err(BadLink);
    }
    let (_, target) = input.split_once(':').ok_or(BadLink)?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    // Compare the raw path so URL normalization cannot accept an authority,
    // a different path, or an escaped spelling of one of the two actions.
    match path {
        "/connect" => Ok(AppLink::Connect),
        "/focus" => Ok(AppLink::Focus),
        "/oauth/callback" => {
            let params = CallbackParams::parse(query)?;
            Ok(AppLink::OAuthCallback(Callback {
                state: params.state().ok_or(BadLink)?.clone(),
                outcome: params.outcome()?,
            }))
        }
        _ => Err(BadLink),
    }
}

pub(crate) struct CallbackParams {
    state: Option<Secret>,
    code: Option<Secret>,
    error: Option<Secret>,
}

impl CallbackParams {
    pub(crate) fn parse(query: &str) -> Result<Self, BadLink> {
        let mut params = Self {
            state: None,
            code: None,
            error: None,
        };
        let mut description = None;
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            let slot = match key.as_ref() {
                "state" => &mut params.state,
                "code" => &mut params.code,
                "error" => &mut params.error,
                "error_description" => &mut description,
                _ => continue,
            };
            if slot.is_some() {
                return Err(BadLink);
            }
            *slot = Some(Secret::new(value.into_owned()));
        }
        Ok(params)
    }

    pub(crate) fn state(&self) -> Option<&Secret> {
        self.state.as_ref().filter(|state| !state.is_empty())
    }

    pub(crate) fn outcome(self) -> Result<CallbackOutcome, BadLink> {
        match (
            self.code.filter(|code| !code.is_empty()),
            self.error.filter(|error| !error.is_empty()),
        ) {
            (Some(code), None) => Ok(CallbackOutcome::Code(code)),
            (None, Some(_)) => Ok(CallbackOutcome::Denied),
            _ => Err(BadLink),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Fixture {
        url: String,
        #[serde(default)]
        suffix: String,
        #[serde(default = "once")]
        repeat: usize,
        result: String,
        state: Option<String>,
        code: Option<String>,
    }

    fn once() -> usize {
        1
    }

    #[test]
    fn shared_applink_fixtures() {
        let fixtures: Vec<Fixture> =
            serde_json::from_str(include_str!("../tests/applink-fixtures.json")).unwrap();
        for fixture in fixtures {
            let link = fixture.url + &fixture.suffix.repeat(fixture.repeat);
            let expected = match fixture.result.as_str() {
                "connect" => Ok(AppLink::Connect),
                "focus" => Ok(AppLink::Focus),
                "code" | "denied" => Ok(AppLink::OAuthCallback(Callback {
                    state: Secret::new(fixture.state.unwrap()),
                    outcome: match fixture.code {
                        Some(code) => CallbackOutcome::Code(Secret::new(code)),
                        None => CallbackOutcome::Denied,
                    },
                })),
                "bad_link" => Err(BadLink),
                result => panic!("unknown fixture outcome: {result}"),
            };
            assert_eq!(parse(&link), expected, "{link}");
        }
    }
}
