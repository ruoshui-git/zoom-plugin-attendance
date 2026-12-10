//! Token set model and Zoom token endpoint calls.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{AuthError, Secret};

pub const ZOOM_AUTHORIZE_URL: &str = "https://zoom.us/oauth/authorize";
pub const ZOOM_TOKEN_URL: &str = "https://zoom.us/oauth/token";
pub const ZOOM_REVOKE_URL: &str = "https://zoom.us/oauth/revoke";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: Secret,
    pub refresh_token: Option<Secret>,
    /// Unix seconds.
    pub expires_at: u64,
    pub scope: String,
    /// The client id the tokens were issued to (not secret).
    pub client_id: String,
}

impl TokenSet {
    pub fn is_expired(&self, skew: Duration) -> bool {
        now_secs() + skew.as_secs() >= self.expires_at
    }
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scope.split([' ', ',']).any(|s| s == scope)
    }
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
}

/// POSTs a form to a Zoom OAuth endpoint with the public client ID in the body.
fn post_oauth_form(url: &str, client_id: &str, form: &[(&str, &str)]) -> Result<String, AuthError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();

    let mut fields: Vec<(&str, &str)> = form.to_vec();
    fields.push(("client_id", client_id));
    let mut resp = agent.post(url).send_form(fields).map_err(|e| match e {
        ureq::Error::Timeout(_) => AuthError::Http("Zoom OAuth request timed out".into()),
        _ => AuthError::Http("could not reach the Zoom OAuth endpoint".into()),
    })?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(AuthError::TokenEndpoint {
            status,
            detail: "Zoom rejected the OAuth request".into(),
        });
    }
    resp.body_mut()
        .read_to_string()
        .map_err(|_| AuthError::Http("could not read the Zoom OAuth response".into()))
}

/// Revokes a token (`POST /oauth/revoke`). Revoking either token ends the grant,
/// which also removes the app from the user's Zoom "Added apps".
pub fn revoke(client_id: &str, token: &Secret) -> Result<(), AuthError> {
    post_oauth_form(ZOOM_REVOKE_URL, client_id, &[("token", token.expose())]).map(|_| ())
}

pub(crate) fn post_token(client_id: &str, form: &[(&str, &str)]) -> Result<TokenSet, AuthError> {
    let body = post_oauth_form(ZOOM_TOKEN_URL, client_id, form)?;
    let t: TokenResponse = serde_json::from_str(&body)
        .map_err(|_| AuthError::Http("invalid Zoom token response".into()))?;
    Ok(TokenSet {
        access_token: Secret::new(t.access_token),
        refresh_token: t.refresh_token.map(Secret::new),
        expires_at: now_secs().saturating_add(t.expires_in.unwrap_or(3600)),
        scope: t.scope.unwrap_or_default(),
        client_id: client_id.to_string(),
    })
}

/// Authorization-code exchange (RFC 6749 §4.1.3 + RFC 7636 §4.5).
pub fn exchange_code(
    client_id: &str,
    code: &Secret,
    redirect_uri: &str,
    verifier: &Secret,
) -> Result<TokenSet, AuthError> {
    post_token(
        client_id,
        &[
            ("grant_type", "authorization_code"),
            ("code", code.expose()),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier.expose()),
        ],
    )
}

/// Refresh-token grant. Zoom rotates refresh tokens: persist the result.
pub fn refresh(client_id: &str, refresh_token: &Secret) -> Result<TokenSet, AuthError> {
    post_token(
        client_id,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.expose()),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn public_oauth_form_and_sanitized_failure() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/oauth/revoke", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert_eq!(request_line, "POST /oauth/revoke HTTP/1.1\r\n");
            let mut length = None;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                let (key, value) = line.trim_end().split_once(':').unwrap();
                assert!(!key.eq_ignore_ascii_case("authorization"));
                if key.eq_ignore_ascii_case("content-length") {
                    length = Some(value.trim().parse().unwrap());
                }
            }
            let mut body = vec![0; length.unwrap()];
            reader.read_exact(&mut body).unwrap();
            let form: Vec<_> = url::form_urlencoded::parse(&body).collect();
            assert_eq!(
                form,
                [
                    ("token".into(), "sample + private".into()),
                    ("client_id".into(), "test-public".into())
                ]
            );
            let error_body =
                r#"{"error":"sample + private","error_description":"sensitive details"}"#;
            write!(
                stream,
                "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{error_body}",
                error_body.len()
            ).unwrap();
        });
        let error =
            post_oauth_form(&url, "test-public", &[("token", "sample + private")]).unwrap_err();
        assert!(matches!(
            error,
            AuthError::TokenEndpoint { status: 400, .. }
        ));
        assert!(!error.to_string().contains("sample + private"));
        assert!(!error.to_string().contains("sensitive details"));
        server.join().unwrap();
    }

    #[test]
    fn scope_and_expiry() {
        let t = TokenSet {
            access_token: Secret::new("a"),
            refresh_token: None,
            expires_at: now_secs() + 100,
            scope: "plugin_sdk:read:connection_meta user:read:user".into(),
            client_id: "cid".into(),
        };
        assert!(t.has_scope("plugin_sdk:read:connection_meta"));
        assert!(!t.has_scope("plugin_sdk"));
        assert!(!t.is_expired(Duration::from_secs(10)));
        assert!(t.is_expired(Duration::from_secs(200)));
        let dbg = format!("{t:?}");
        assert!(!dbg.contains("access_token: Secret(\"a\")"));
    }
}
