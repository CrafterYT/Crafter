//! Keys in the Windows Credential Manager, for the current user on this PC only.

#![allow(unsafe_code)] // The Credential Manager has no other way in.

use crafter_core::{CrafterError, Result};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
    CredReadW, CredWriteW,
};
use windows::core::{HSTRING, PWSTR};

/// Longer ones do not fit there.
const LONGEST: usize = 2_560;

fn target(connection: &str, name: &str) -> HSTRING {
    format!("Crafter/{connection}/{name}").into()
}

pub fn save(connection: &str, name: &str, secret: &str) -> Result<()> {
    if secret.is_empty() || secret.len() > LONGEST {
        return Err(CrafterError::app("This key is empty or too long."));
    }
    let target = target(connection, name);
    let mut bytes = secret.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_ptr().cast_mut()),
        CredentialBlobSize: bytes.len() as u32,
        CredentialBlob: bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..CREDENTIALW::default()
    };
    // SAFETY: Windows only reads the name and the bytes, and both outlive the call.
    unsafe { CredWriteW(&credential, 0) }
        .map_err(|e| CrafterError::app("Windows did not keep the key.").with_source(e))
}

pub fn read(connection: &str, name: &str) -> Option<String> {
    let mut found = std::ptr::null_mut();
    // SAFETY: on success `found` is a credential that is ours to free, and nothing of it is
    // used afterwards.
    unsafe {
        CredReadW(
            &target(connection, name),
            CRED_TYPE_GENERIC,
            None,
            &mut found,
        )
        .ok()?;
        let one = &*found;
        let length = one.CredentialBlobSize as usize;
        let text = match one.CredentialBlob.is_null() {
            true => String::new(),
            false => {
                let bytes = std::slice::from_raw_parts(one.CredentialBlob, length);
                String::from_utf8_lossy(bytes).into_owned()
            }
        };
        CredFree(found.cast());
        Some(text)
    }
}

pub fn forget(connection: &str, name: &str) -> Result<()> {
    // SAFETY: only a name goes in.
    match unsafe { CredDeleteW(&target(connection, name), CRED_TYPE_GENERIC, None) } {
        Err(error) if error.code() != ERROR_NOT_FOUND.to_hresult() => {
            Err(CrafterError::app("Windows did not delete the key.").with_source(error))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_kept_and_deleted() {
        let name = format!("TEST_{}", std::process::id());
        assert_eq!(read("test", &name), None);
        save("test", &name, "a made-up key ü").unwrap();
        assert_eq!(read("test", &name).as_deref(), Some("a made-up key ü"));
        forget("test", &name).unwrap();
        assert_eq!(read("test", &name), None);
        forget("test", &name).unwrap();
        assert!(save("test", &name, "").is_err());
    }
}
