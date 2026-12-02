use crate::providers::Backend;

pub fn get(backend: Backend) -> Result<String, String> {
    let account = backend
        .key_name()
        .ok_or("This connection uses no API key.")?;
    #[cfg(target_os = "macos")]
    if let Some(key) = mac::get(account)? {
        return Ok(key);
    }
    std::env::var(account)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "Add your {} key in Settings or set {account} before launch.",
                backend.label()
            )
        })
}

#[cfg(target_os = "macos")]
pub mod mac {
    use std::collections::HashMap;
    use std::ffi::{CStr, CString, c_char};
    use std::sync::{Mutex, OnceLock};
    unsafe extern "C" {
        fn qs_read_key(account: *const c_char, value: *mut *mut c_char) -> i32;
        fn qs_authorize_key(account: *const c_char, value: *mut *mut c_char) -> i32;
        fn qs_store_key(account: *const c_char, value: *const c_char) -> i32;
        fn qs_authorize_store_key(account: *const c_char, value: *const c_char) -> i32;
        fn qs_remove_key(account: *const c_char) -> i32;
        fn qs_free_key(value: *mut c_char);
    }
    const ACCESS_MESSAGE: &str = "macOS has not allowed access to this saved credential.";

    fn blocked() -> &'static Mutex<HashMap<String, i32>> {
        static BLOCKED: OnceLock<Mutex<HashMap<String, i32>>> = OnceLock::new();
        BLOCKED.get_or_init(Mutex::default)
    }

    fn requires_authorization(status: i32) -> bool {
        matches!(status, -128 | -25293 | -25308 | -25315)
    }

    pub fn needs_authorization(error: &str) -> bool {
        error.contains(ACCESS_MESSAGE)
    }

    pub fn access_blocked(account: &str) -> bool {
        blocked()
            .lock()
            .is_ok_and(|entries| entries.contains_key(account))
    }

    fn check(status: i32) -> Result<(), String> {
        if status == 0 {
            Ok(())
        } else if requires_authorization(status) {
            Err(format!(
                "{ACCESS_MESSAGE} Open the connection in Mali to approve access. You may need to unlock your login keychain. ({status})"
            ))
        } else {
            Err(format!(
                "Keychain returned {status}. Check access in Keychain Access and try again."
            ))
        }
    }
    pub fn get(account: &str) -> Result<Option<String>, String> {
        read(account, false)
    }

    pub fn retry(account: &str) -> Result<Option<String>, String> {
        blocked()
            .lock()
            .map_err(|_| "Credential access stopped. Restart Mali.")?
            .remove(account);
        get(account)
    }

    pub fn authorize(account: &str) -> Result<Option<String>, String> {
        read(account, true)
    }

    fn read(account: &str, authorize: bool) -> Result<Option<String>, String> {
        let mut blocked = blocked()
            .lock()
            .map_err(|_| "Credential access stopped. Restart Mali.")?;
        if !authorize && let Some(status) = blocked.get(account) {
            check(*status)?;
        }
        let name = CString::new(account).map_err(|_| "Invalid Keychain account.")?;
        let mut ptr = std::ptr::null_mut();
        let status = unsafe {
            if authorize {
                qs_authorize_key(name.as_ptr(), &mut ptr)
            } else {
                qs_read_key(name.as_ptr(), &mut ptr)
            }
        };
        if requires_authorization(status) {
            blocked.insert(account.into(), status);
        } else {
            blocked.remove(account);
        }
        if status == -25300 {
            return Ok(None);
        }
        check(status)?;
        let key = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        unsafe { qs_free_key(ptr) };
        Ok(Some(key))
    }
    pub fn store(account: &str, value: &str) -> Result<(), String> {
        if value.len() > 4096 || value.is_empty() || !value.bytes().all(|c| c.is_ascii_graphic()) {
            return Err("Paste an API key without whitespace or control characters.".into());
        }
        store_secret(account, value)
    }
    pub fn store_secret(account: &str, value: &str) -> Result<(), String> {
        write_secret(account, value, false)
    }
    pub fn store_authorized_secret(account: &str, value: &str) -> Result<(), String> {
        write_secret(account, value, true)
    }
    fn write_secret(account: &str, value: &str, authorize: bool) -> Result<(), String> {
        if value.is_empty() || value.len() > 64 * 1024 {
            return Err("The credential is empty or too large for this connection.".into());
        }
        let account = CString::new(account).map_err(|_| "Invalid Keychain account.")?;
        let value = CString::new(value).map_err(|_| "Invalid credential.")?;
        check(unsafe {
            if authorize {
                qs_authorize_store_key(account.as_ptr(), value.as_ptr())
            } else {
                qs_store_key(account.as_ptr(), value.as_ptr())
            }
        })?;
        blocked()
            .lock()
            .map_err(|_| "Credential access stopped. Restart Mali.")?
            .remove(account.to_str().map_err(|_| "Invalid Keychain account.")?);
        Ok(())
    }
    pub fn remove(account: &str) -> Result<(), String> {
        let name = CString::new(account).map_err(|_| "Invalid Keychain account.")?;
        check(unsafe { qs_remove_key(name.as_ptr()) })?;
        blocked()
            .lock()
            .map_err(|_| "Credential access stopped. Restart Mali.")?
            .remove(account);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn denied_locked_and_cancelled_access_explain_explicit_authorization() {
            for status in [-128, -25293, -25308, -25315] {
                let error = check(status).unwrap_err();
                assert!(needs_authorization(&error));
                assert!(error.contains("approve access"));
            }
            assert!(!needs_authorization(&check(-26275).unwrap_err()));
            assert!(check(0).is_ok());
        }
    }
}
