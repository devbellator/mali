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
    use std::ffi::{CStr, CString, c_char};
    unsafe extern "C" {
        fn qs_read_key(account: *const c_char, value: *mut *mut c_char) -> i32;
        fn qs_store_key(account: *const c_char, value: *const c_char) -> i32;
        fn qs_remove_key(account: *const c_char) -> i32;
        fn qs_free_key(value: *mut c_char);
    }
    fn check(status: i32) -> Result<(), String> {
        if status == 0 {
            Ok(())
        } else {
            Err(format!(
                "Keychain returned {status}. Check access in Keychain Access and try again."
            ))
        }
    }
    pub fn get(account: &str) -> Result<Option<String>, String> {
        let account = CString::new(account).unwrap();
        let mut ptr = std::ptr::null_mut();
        let status = unsafe { qs_read_key(account.as_ptr(), &mut ptr) };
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
        if value.is_empty() || value.len() > 64 * 1024 {
            return Err("The credential is empty or too large for this connection.".into());
        }
        let account = CString::new(account).map_err(|_| "Invalid Keychain account.")?;
        let value = CString::new(value).map_err(|_| "Invalid credential.")?;
        check(unsafe { qs_store_key(account.as_ptr(), value.as_ptr()) })
    }
    pub fn remove(account: &str) -> Result<(), String> {
        let account = CString::new(account).unwrap();
        check(unsafe { qs_remove_key(account.as_ptr()) })
    }
}
