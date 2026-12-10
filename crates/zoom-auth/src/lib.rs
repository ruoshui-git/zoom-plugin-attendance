//! Native OAuth for Zoom with Authorization Code + PKCE and Windows DPAPI.
//! Each attempt receives its callback through the app link or a local
//! loopback listener, then exchanges the code as a public OAuth client.

pub mod applink;
pub mod attempt;
pub mod loopback;
pub mod pkce;
mod secret;
pub mod store;
pub mod token;

pub use secret::Secret;
pub use store::TokenStore;
pub use token::TokenSet;

use std::time::Duration;

/// Scope required by the Plugin SDK handshake.
pub const PLUGIN_SDK_SCOPE: &str = "plugin_sdk:read:connection_meta";

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("loopback listener error: {0}")]
    Loopback(String),
    #[error("Zoom sign-in was denied.")]
    Denied,
    #[error("timed out waiting for Zoom sign-in")]
    SignInTimeout,
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("token endpoint returned HTTP {status}: {detail}")]
    TokenEndpoint { status: u16, detail: String },
    #[error("token store error: {0}")]
    Store(String),
    #[error("not signed in (run `attendflow-cli auth login`)")]
    NotSignedIn,
}

#[derive(Debug, Clone)]
pub struct OAuthConfig {
    /// Marketplace **public client ID** (App Credentials -> Use Public Client
    /// OAuth). Not the confidential Client ID. Not a secret.
    pub client_id: String,
    /// PKCE redirect registered on the Marketplace app. Loopback attempts
    /// replace its port with a fresh ephemeral port.
    pub redirect_uri: String,
}

/// Builds the authorize URL. Zoom's General apps request the scopes that are
/// configured on the app; no `scope` parameter is required.
pub fn authorize_url(cfg: &OAuthConfig, challenge: &str, state: &str) -> String {
    let mut u = url::Url::parse(token::ZOOM_AUTHORIZE_URL).expect("static URL");
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", &cfg.redirect_uri)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    u.into()
}

/// Tries to revoke Zoom access with either token. Public clients normally
/// receive a rejection and their users can remove access in Zoom Added Apps.
pub fn revoke_grant(tokens: &TokenSet) -> bool {
    let revoke = |token| token::revoke(&tokens.client_id, token);
    let result = revoke(&tokens.access_token)
        .or_else(|error| tokens.refresh_token.as_ref().map_or(Err(error), revoke));
    if let Err(error) = &result {
        log::info!("Zoom access could not be revoked: {error}");
    }
    result.is_ok()
}

/// Clears local tokens and reports whether Zoom also confirmed revocation.
pub fn sign_out(store: &TokenStore) -> Result<bool, AuthError> {
    let tokens = match store.load() {
        Ok(tokens) => tokens,
        Err(e) => {
            log::warn!("token store unreadable during sign-out; deleting it: {e}");
            None
        }
    };
    store.clear()?;
    Ok(tokens.as_ref().is_some_and(revoke_grant))
}

/// Refreshes now, even if the access token has not expired (re-persisting the
/// rotated tokens). A 4xx from Zoom means the grant is gone: the user removed the
/// app from their Zoom account, or the refresh token expired.
pub fn refresh_now(store: &TokenStore) -> Result<TokenSet, AuthError> {
    let t = store.load()?.ok_or(AuthError::NotSignedIn)?;
    let rt = t.refresh_token.clone().ok_or(AuthError::NotSignedIn)?;
    let fresh = token::refresh(&t.client_id, &rt)?;
    store.save(&fresh)?;
    Ok(fresh)
}

/// Returns a valid access token, refreshing (and re-persisting) if needed.
pub fn valid_tokens(store: &TokenStore, client_id: &str) -> Result<TokenSet, AuthError> {
    let t = store.load()?.ok_or(AuthError::NotSignedIn)?;
    if t.client_id != client_id {
        return Err(AuthError::Config(format!(
            "stored tokens belong to client_id {}, configured {}; run `auth login`",
            t.client_id, client_id
        )));
    }
    if !t.is_expired(Duration::from_secs(120)) {
        return Ok(t);
    }
    let rt = t.refresh_token.clone().ok_or(AuthError::NotSignedIn)?;
    log::info!("access token expired; refreshing");
    let fresh = token::refresh(client_id, &rt)?;
    store.save(&fresh)?;
    Ok(fresh)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorize_url_shape() {
        let cfg = OAuthConfig {
            client_id: "CID".into(),
            redirect_uri: "http://127.0.0.1:47811/callback".into(),
        };
        let u = url::Url::parse(&authorize_url(&cfg, "CH", "ST")).unwrap();
        assert_eq!(u.host_str(), Some("zoom.us"));
        assert_eq!(u.path(), "/oauth/authorize");
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "CID");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:47811/callback");
        assert_eq!(q["code_challenge"], "CH");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], "ST");
        assert!(!q.contains_key("client_secret"));
    }
}
