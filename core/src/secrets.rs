//! API keys, kept in Windows Credential Manager (encrypted for the signed-in user), never in the settings file.

use crate::settings::Provider;
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{HSTRING, PWSTR};

fn target(p: Provider) -> HSTRING {
    format!("Sotto/{p:?}").into()
}

pub fn get(p: Provider) -> Option<String> {
    let mut cred = std::ptr::null_mut::<CREDENTIALW>();
    // SAFETY: on success `cred` points to a credential whose blob has the given size, freed right after copying.
    unsafe {
        CredReadW(&target(p), CRED_TYPE_GENERIC, None, &mut cred).ok()?;
        let c = &*cred;
        let blob = if c.CredentialBlobSize == 0 { &[] } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) };
        let key = String::from_utf8(blob.to_vec()).ok();
        CredFree(cred.cast());
        key
    }
}

/// Store a key; an empty one deletes it.
pub fn set(p: Provider, key: &str) -> windows::core::Result<()> {
    let name = target(p);
    let key = key.trim();
    if key.is_empty() {
        // SAFETY: the name is a valid string.
        return match unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None) } {
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            r => r,
        };
    }
    let mut blob = key.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_ptr().cast_mut()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: every pointer in `cred` outlives the call, which copies them.
    unsafe { CredWriteW(&cred, 0) }
}
