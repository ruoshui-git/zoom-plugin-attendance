//! Non-secret local configuration: `%APPDATA%\AttendFlowDesktop\config.toml`.
//! Never put tokens or client secrets here.

use std::{path::PathBuf, sync::Once};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use zoom_auth::attempt::{validate_web_redirect, Mode};

pub use zoom_auth::applink::WEB_REDIRECT_URI as DEFAULT_REDIRECT_URI;
pub const DEFAULT_DOMAIN: &str = "https://zoom.us";

/// Public client ID compiled into release builds (`scripts\package.ps1 -ClientId`,
/// via the `ATTENDFLOW_BUILTIN_CLIENT_ID` build env var) so end users never
/// configure anything. A public PKCE client ID is not a secret. A non-empty
/// `client_id` in config.toml or `ATTENDFLOW_CLIENT_ID` still overrides it (dev).
pub const BUILTIN_CLIENT_ID: &str = match option_env!("ATTENDFLOW_BUILTIN_CLIENT_ID") {
    Some(id) => id,
    None => "",
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Marketplace PUBLIC client ID (App Credentials -> Use Public Client OAuth), not the confidential Client ID.
    pub client_id: String,
    /// Must exactly match the redirect URL registered on the Marketplace app.
    pub redirect_uri: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub loopback_redirect_uri: String,
    /// Domain passed to StartToolSuiteAuth.
    pub domain: String,
    #[serde(skip)]
    pub client_id_source: Source,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    Env,
    File,
    #[default]
    BuiltIn,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::File => "file",
            Self::BuiltIn => "built-in",
        }
    }
}

fn effective(env: &str, file: &str, builtin: &str) -> (String, Source) {
    for (value, source) in [(env, Source::Env), (file, Source::File)] {
        if !value.trim().is_empty() {
            return (value.into(), source);
        }
    }
    (builtin.trim().into(), Source::BuiltIn)
}

fn is_legacy_redirect(redirect: &str) -> bool {
    url::Url::parse(redirect).is_ok_and(|url| {
        url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    })
}

pub fn config_path() -> Result<PathBuf> {
    let base = attendflow_paths::roaming_dir().context("APPDATA not set")?;
    Ok(base.join("config.toml"))
}

impl Config {
    /// Resolve the effective settings without changing the saved file.
    pub fn load() -> Result<Config> {
        let path = config_path()?;
        let cfg = match std::fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).with_context(|| format!("parsing {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        cfg.resolve(
            |name| std::env::var(name).unwrap_or_default(),
            BUILTIN_CLIENT_ID,
        )
    }

    fn resolve(mut self, env: impl Fn(&str) -> String, builtin_id: &str) -> Result<Self> {
        (self.client_id, self.client_id_source) =
            effective(&env("ATTENDFLOW_CLIENT_ID"), &self.client_id, builtin_id);
        self.client_id = self.client_id.trim().into();
        let (redirect, source) = effective(
            &env("ATTENDFLOW_REDIRECT_URI"),
            &self.redirect_uri,
            DEFAULT_REDIRECT_URI,
        );
        self.redirect_uri = if source == Source::File && is_legacy_redirect(&redirect) {
            static WARN: Once = Once::new();
            WARN.call_once(|| log::warn!("Using the HTTPS redirect in place of the old loopback redirect_uri in config.toml"));
            DEFAULT_REDIRECT_URI.into()
        } else {
            redirect
        };
        self.loopback_redirect_uri = effective(
            &env("ATTENDFLOW_LOOPBACK_REDIRECT_URI"),
            &self.loopback_redirect_uri,
            "",
        )
        .0;
        self.domain = effective("", &self.domain, DEFAULT_DOMAIN).0;
        self.validate()?;
        Ok(self)
    }

    pub fn validate(&self) -> Result<()> {
        validate_web_redirect(&self.redirect_uri)?;
        if self.mode() == Mode::Loopback {
            zoom_auth::loopback::parse_redirect(&self.loopback_redirect_uri)?;
        }
        Ok(())
    }

    pub fn mode(&self) -> Mode {
        if self.loopback_redirect_uri.is_empty() {
            Mode::Web
        } else {
            Mode::Loopback
        }
    }

    pub fn effective_redirect(&self) -> &str {
        match self.mode() {
            Mode::Web => &self.redirect_uri,
            Mode::Loopback => &self.loopback_redirect_uri,
        }
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = config_path()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, toml::to_string_pretty(self)?)?;
        Ok(path)
    }

    pub fn oauth(&self) -> zoom_auth::OAuthConfig {
        zoom_auth::OAuthConfig {
            client_id: self.client_id.clone(),
            redirect_uri: self.effective_redirect().into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toml_roundtrip_and_defaults() {
        let c: Config = toml::from_str("client_id = \"abc\"").unwrap();
        let c = c.resolve(|_| String::new(), "fallback").unwrap();
        assert_eq!(c.client_id, "abc");
        assert_eq!(c.redirect_uri, DEFAULT_REDIRECT_URI);
        assert_eq!(c.domain, DEFAULT_DOMAIN);
        let s = toml::to_string_pretty(&c).unwrap();
        assert!(!s.to_lowercase().contains("secret"));
    }

    #[test]
    fn effective_values_follow_env_file_default_order() {
        let file: Config = toml::from_str(
            r#"
            client_id = "file"
            redirect_uri = "https://example.test/file"
            loopback_redirect_uri = "http://127.0.0.1:8310/file"
        "#,
        )
        .unwrap();
        let env = |name: &str| {
            match name {
                "ATTENDFLOW_CLIENT_ID" => "env",
                "ATTENDFLOW_REDIRECT_URI" => "https://example.test/env",
                "ATTENDFLOW_LOOPBACK_REDIRECT_URI" => "http://[::1]:8311/env",
                _ => "",
            }
            .into()
        };
        let cfg = file.clone().resolve(env, "built-in").unwrap();
        assert_eq!(
            (&*cfg.client_id, cfg.client_id_source),
            ("env", Source::Env)
        );
        assert_eq!(cfg.redirect_uri, "https://example.test/env");
        assert_eq!(cfg.mode(), Mode::Loopback);
        assert_eq!(cfg.oauth().redirect_uri, "http://[::1]:8311/env");
        let cfg = file.resolve(|_| "  ".into(), "built-in").unwrap();
        assert_eq!(
            (&*cfg.client_id, cfg.client_id_source),
            ("file", Source::File)
        );
        assert_eq!(cfg.redirect_uri, "https://example.test/file");
        assert_eq!(cfg.effective_redirect(), "http://127.0.0.1:8310/file");
        let empty: Config = toml::from_str(
            r#"
            client_id = ""
            redirect_uri = "  "
            loopback_redirect_uri = ""
        "#,
        )
        .unwrap();
        let cfg = empty.resolve(|_| "".into(), "built-in").unwrap();
        assert_eq!(
            (&*cfg.client_id, cfg.client_id_source),
            ("built-in", Source::BuiltIn)
        );
        assert_eq!(cfg.mode(), Mode::Web);
        assert_eq!(cfg.oauth().redirect_uri, DEFAULT_REDIRECT_URI);
    }

    #[test]
    fn legacy_file_redirects_migrate_but_environment_cannot_enable_legacy_mode() {
        for redirect_uri in [
            "http://127.0.0.1:47811/callback",
            "http://localhost/callback",
            "http://[::1]:8310/",
        ] {
            let file = Config {
                redirect_uri: redirect_uri.into(),
                ..Config::default()
            };
            let cfg = file.clone().resolve(|_| String::new(), "built-in").unwrap();
            assert_eq!(cfg.mode(), Mode::Web);
            assert_eq!(cfg.redirect_uri, DEFAULT_REDIRECT_URI);
            assert_eq!(file.redirect_uri, redirect_uri);
            assert!(file
                .clone()
                .resolve(
                    |name| if name == "ATTENDFLOW_REDIRECT_URI" {
                        redirect_uri.into()
                    } else {
                        String::new()
                    },
                    "built-in"
                )
                .is_err());
        }
        for invalid in [
            "http://localhost:8310/callback",
            "https://127.0.0.1:8310/callback",
            "http://example.test:8310/callback",
        ] {
            let file = Config {
                loopback_redirect_uri: invalid.into(),
                ..Config::default()
            };
            assert!(file.resolve(|_| String::new(), "built-in").is_err());
        }
    }
}
