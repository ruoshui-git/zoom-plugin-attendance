//! AttendFlow Desktop launcher: the Start-menu / MSIX entry point.
//!
//! `attendflow-cli.exe` is a console program (it is also the developer CLI), so
//! starting it directly from a shortcut would flash a console window. This GUI
//! subsystem launcher starts `attendflow-cli.exe app` beside it with no console
//! and sends its log output to `%LOCALAPPDATA%\AttendFlowDesktop\logs\app.log`
//! (the file users attach to support requests).
#![windows_subsystem = "windows"]

mod link;
mod protocol;

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

fn main() {
    let link = link::from_args(std::env::args_os().skip(1));
    let exe = std::env::current_exe();
    protocol::register_on_start(exe.as_deref().ok());

    if let Some(arg) = link {
        handle_link(&arg, exe.as_deref().ok());
    } else if focus_running_app() {
        // A plain second start brings the running window to the front.
    } else if let Err(e) = exe
        .map_err(|e| e.to_string())
        .and_then(|exe| launch(&exe, None))
    {
        message_box(&format!("AttendFlow Desktop could not start.\n\n{e}"));
    }
}

/// True when a running app took the focus request. Anything else (nothing
/// listening, busy, unexpected listener) falls through to a normal start, which
/// exits by itself if another app owns the port.
fn focus_running_app() -> bool {
    use zoom_auth::applink::{AppLink, FOCUS_LINK};
    matches!(
        link::forward(FOCUS_LINK, &AppLink::Focus),
        link::Outcome::Delivered
    )
}

fn handle_link(arg: &OsStr, exe: Option<&Path>) {
    use link::{Message, Outcome};
    use zoom_auth::applink::{self, AppLink};

    let Some((url, action)) = arg
        .to_str()
        .and_then(|url| applink::parse(url).ok().map(|action| (url, action)))
    else {
        log_diagnostic("app link: bad_link");
        message_box(Message::BadLink.text());
        return;
    };
    log_diagnostic(match action {
        AppLink::Connect => "app link: connect",
        AppLink::Focus => "app link: focus",
        AppLink::OAuthCallback(_) => "app link: oauth_callback",
    });
    match link::forward(url, &action) {
        Outcome::Delivered => {}
        Outcome::Show(message) => message_box(message.text()),
        Outcome::StartApp => {
            if !exe.is_some_and(|exe| launch(exe, start_link(url, &action)).is_ok()) {
                log_diagnostic("app link: app startup failed");
                message_box(Message::Unavailable.text());
            }
        }
    }
}

/// The link a cold start hands to `app --link`: only `/connect` (contract §7).
/// A cold `/focus` starts the app plainly; a callback never starts it.
fn start_link<'a>(url: &'a str, action: &zoom_auth::applink::AppLink) -> Option<&'a str> {
    matches!(action, zoom_auth::applink::AppLink::Connect).then_some(url)
}

fn launch(exe: &Path, link: Option<&str>) -> Result<(), String> {
    let moved = attendflow_paths::migrate_legacy().map_err(|e| e.to_string())?;
    let companion = exe
        .parent()
        .ok_or("launcher has no parent folder")?
        .join("attendflow-cli.exe");
    if !companion.is_file() {
        return Err(format!(
            "Missing {}. Please reinstall the app.",
            companion.display()
        ));
    }
    let mut cmd = Command::new(&companion);
    cmd.arg("app")
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(link) = link {
        cmd.arg("--link").arg(link);
    }
    match open_log() {
        Some(log) => {
            let mut log = log;
            for (old, new) in &moved {
                let _ = writeln!(
                    log,
                    "moved data folder {} -> {}",
                    old.display(),
                    new.display()
                );
            }
            let err = log.try_clone().map_err(|e| e.to_string())?;
            cmd.stdout(log).stderr(err);
        }
        None => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", companion.display()))
}

fn log_diagnostic(message: &str) {
    if let Some(mut log) = open_log() {
        let _ = writeln!(log, "{message}");
    }
}

fn open_log() -> Option<std::fs::File> {
    open_log_in(&attendflow_paths::local_dir()?)
}

fn open_log_in(app_dir: &Path) -> Option<std::fs::File> {
    let legacy_dir = app_dir.with_file_name(attendflow_paths::LEGACY_DIR);
    let dir = if !app_dir.exists() && legacy_dir.is_dir() {
        // A diagnostic may precede app startup. Creating the new data root here
        // would cause migrate_legacy to skip the user's old data.
        let dir = legacy_dir.join("logs");
        let _ = std::fs::create_dir(&dir);
        dir
    } else {
        let dir = app_dir.join("logs");
        std::fs::create_dir_all(&dir).ok()?;
        dir
    };
    let log = dir.join("app.log");
    if std::fs::metadata(&log)
        .map(|m| m.len() > MAX_LOG_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&log, dir.join("app.log.1"));
    }
    OpenOptions::new().create(true).append(true).open(log).ok()
}

fn message_box(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide("AttendFlow Desktop"));
    // SAFETY: NUL-terminated UTF-16 buffers that outlive the call; null owner window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use zoom_auth::applink::{self, FOCUS_LINK};

    #[test]
    fn cold_start_passes_only_connect_to_the_app() {
        let connect = "org.attendflow.desktop:/connect";
        assert_eq!(
            start_link(connect, &applink::parse(connect).unwrap()),
            Some(connect)
        );
        assert_eq!(
            start_link(FOCUS_LINK, &applink::parse(FOCUS_LINK).unwrap()),
            None
        );
        let callback = "org.attendflow.desktop:/oauth/callback?state=abcde&code=c";
        assert_eq!(
            start_link(callback, &applink::parse(callback).unwrap()),
            None
        );
    }

    #[test]
    fn diagnostic_log_preserves_legacy_data_migration() {
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let base = std::env::current_dir().unwrap().join(format!(
            "launcher-log-test-{:032x}",
            u128::from_ne_bytes(random)
        ));
        let legacy = base.join(attendflow_paths::LEGACY_DIR);
        let app = base.join(attendflow_paths::APP_DIR);
        fs::create_dir_all(&legacy).unwrap();

        writeln!(open_log_in(&app).unwrap(), "app link: connect").unwrap();
        assert!(!app.exists());
        assert!(attendflow_paths::migrate_in(&base).unwrap().is_some());
        writeln!(open_log_in(&app).unwrap(), "app link: oauth_callback").unwrap();

        let path = app.join("logs").join("app.log");
        let log = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::remove_dir(path.parent().unwrap()).unwrap();
        fs::remove_dir(&app).unwrap();
        fs::remove_dir(&base).unwrap();
        assert_eq!(log, "app link: connect\napp link: oauth_callback\n");
    }
}
