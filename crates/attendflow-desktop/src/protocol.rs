use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::{
    Foundation::{
        APPMODEL_ERROR_NO_PACKAGE, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER,
        ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR,
    },
    Storage::Packaging::Appx::GetCurrentPackageFullName,
    System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
    },
};
use zoom_auth::applink::SCHEME;

pub(crate) fn register_on_start(exe: Option<&Path>) {
    let mut size = 0;
    // SAFETY: A zero size and null buffer request only the required buffer length.
    let status = unsafe { GetCurrentPackageFullName(&mut size, null_mut()) };
    let result = register_if_unpacked(status, || {
        let exe = exe.ok_or_else(|| io::Error::other("launcher path unavailable"))?;
        write_protocol(&format!(r"Software\Classes\{SCHEME}"), exe)
    });
    if let Err(diagnostic) = result {
        super::log_diagnostic(&diagnostic);
    }
}

fn register_if_unpacked(
    status: WIN32_ERROR,
    write: impl FnOnce() -> io::Result<()>,
) -> Result<(), String> {
    match status {
        ERROR_INSUFFICIENT_BUFFER => Ok(()),
        APPMODEL_ERROR_NO_PACKAGE => write().map_err(|e| {
            let code = e
                .raw_os_error()
                .map_or_else(|| "unavailable".into(), |code| code.to_string());
            format!("app link registration failed (status {code})")
        }),
        code => Err(format!(
            "app link registration skipped (package status {code})"
        )),
    }
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn write_protocol(base: &str, exe: &Path) -> io::Result<()> {
    let mut quoted_path = OsString::from("\"");
    quoted_path.push(exe);
    quoted_path.push("\"");
    let mut icon = quoted_path.clone();
    icon.push(",0");
    let mut command = quoted_path;
    command.push(" \"%1\"");

    let scheme = Key::create(base)?;
    scheme.ensure_value("", "URL:AttendFlow Desktop")?;
    scheme.ensure_value("URL Protocol", "")?;
    Key::create(&format!(r"{base}\DefaultIcon"))?.ensure_value("", icon)?;
    Key::create(&format!(r"{base}\shell\open\command"))?.ensure_value("", command)?;
    Ok(())
}

struct Key(HKEY);

impl Key {
    fn create(path: &str) -> io::Result<Self> {
        let path = wide(path);
        let mut key = null_mut();
        // SAFETY: NUL-terminated path, writable output handle, and default security options.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                null(),
                0,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            )
        };
        check_status(status)?;
        Ok(Self(key))
    }

    fn ensure_value(&self, name: &str, value: impl AsRef<OsStr>) -> io::Result<()> {
        let name = wide(name);
        let expected = wide(value);
        let mut current = vec![0u16; expected.len()];
        let size = (expected.len() * size_of::<u16>()) as u32;
        let mut current_size = size;
        let mut kind = 0;
        // SAFETY: Valid key, NUL-terminated name, and an aligned buffer of current_size bytes.
        let status = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                &mut kind,
                current.as_mut_ptr().cast(),
                &mut current_size,
            )
        };
        match status {
            ERROR_SUCCESS if kind == REG_SZ && current_size == size && current == expected => {
                return Ok(());
            }
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_MORE_DATA => {}
            code => return check_status(code),
        }
        // SAFETY: Valid key and NUL-terminated name and value. Size includes the value's NUL.
        check_status(unsafe {
            RegSetValueExW(
                self.0,
                name.as_ptr(),
                0,
                REG_SZ,
                expected.as_ptr().cast(),
                size,
            )
        })
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: The key owns one successfully opened registry handle.
        unsafe { RegCloseKey(self.0) };
    }
}

fn check_status(status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, RegOpenKeyExW, REG_DWORD};

    #[test]
    fn writes_only_when_package_identity_is_absent() {
        let writes = Cell::new(0);
        let write = || {
            writes.set(writes.get() + 1);
            Ok(())
        };
        assert_eq!(
            register_if_unpacked(ERROR_INSUFFICIENT_BUFFER, write),
            Ok(())
        );
        for unexpected in [ERROR_SUCCESS, 5] {
            assert_eq!(
                register_if_unpacked(unexpected, write),
                Err(format!(
                    "app link registration skipped (package status {unexpected})"
                ))
            );
        }
        assert_eq!(writes.get(), 0);
        assert_eq!(
            register_if_unpacked(APPMODEL_ERROR_NO_PACKAGE, write),
            Ok(())
        );
        assert_eq!(writes.get(), 1);
        let diagnostic = register_if_unpacked(APPMODEL_ERROR_NO_PACKAGE, || {
            Err(io::Error::other("fixture detail that must never be logged"))
        });
        assert_eq!(
            diagnostic,
            Err("app link registration failed (status unavailable)".into())
        );
    }

    struct TestTree(String);

    impl Drop for TestTree {
        fn drop(&mut self) {
            let path = wide(&self.0);
            // SAFETY: The path is NUL-terminated and refers to this test's random subtree.
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr()) };
        }
    }

    fn open_read_only(path: &str) -> io::Result<Key> {
        let path = wide(path);
        let mut key = null_mut();
        // SAFETY: NUL-terminated path and valid output handle pointer.
        check_status(unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            )
        })?;
        Ok(Key(key))
    }

    #[test]
    fn registry_writer_creates_and_repairs_only_differing_values() {
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let base = format!(
            r"Software\AttendFlowTest\{:032x}",
            u128::from_ne_bytes(random)
        );
        let tree = TestTree(base.clone());
        let icon = format!(r"{base}\DefaultIcon");
        let command = format!(r"{base}\shell\open\command");
        let exe = Path::new(r"C:\Program Files\出勤助手\AttendFlowDesktop.exe");
        {
            let scheme = Key::create(&base).unwrap();
            scheme
                .ensure_value("", "a much longer stale protocol display name")
                .unwrap();
            let name = wide("URL Protocol");
            let data = 0u32.to_ne_bytes();
            // SAFETY: The open key, NUL-terminated name and four-byte DWORD are valid.
            check_status(unsafe {
                RegSetValueExW(
                    scheme.0,
                    name.as_ptr(),
                    0,
                    REG_DWORD,
                    data.as_ptr(),
                    data.len() as u32,
                )
            })
            .unwrap();
        }
        for _ in 0..2 {
            write_protocol(&base, exe).unwrap();

            // These handles have no write access, so ensure_value can succeed only
            // by finding the exact existing REG_SZ value and skipping the write.
            let scheme = open_read_only(&base).unwrap();
            scheme.ensure_value("", "URL:AttendFlow Desktop").unwrap();
            scheme.ensure_value("URL Protocol", "").unwrap();
            open_read_only(&icon)
                .unwrap()
                .ensure_value(
                    "",
                    "\"C:\\Program Files\\出勤助手\\AttendFlowDesktop.exe\",0",
                )
                .unwrap();
            open_read_only(&command)
                .unwrap()
                .ensure_value(
                    "",
                    "\"C:\\Program Files\\出勤助手\\AttendFlowDesktop.exe\" \"%1\"",
                )
                .unwrap();
            assert!(scheme.ensure_value("", "different").is_err());
        }
        drop(tree);
        assert_eq!(
            open_read_only(&base).err().unwrap().raw_os_error(),
            Some(ERROR_FILE_NOT_FOUND as i32)
        );
    }
}
