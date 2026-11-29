//! API keys in the OS keychain (Windows Credential Manager, macOS Keychain) via `keyring`.
//! Service name `app.afterword.desktop`, account = provider id. Keys are never written to files,
//! never logged and never included in error messages.
use crate::{Error, Result};

pub const SERVICE: &str = "app.afterword.desktop";

fn entry(provider_id: &str) -> Result<keyring::Entry> {
    let id = provider_id.trim();
    if id.is_empty() { return Err(Error::Invalid("empty provider id".into())); }
    keyring::Entry::new(SERVICE, id).map_err(|e| Error::Keyring(e.to_string()))
}

/// Store (or replace) the key for a provider id such as "anthropic", "openai", "openrouter".
pub fn set_key(provider_id: &str, key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() { return Err(Error::Invalid("empty API key".into())); }
    entry(provider_id)?.set_password(key).map_err(|e| Error::Keyring(e.to_string()))
}

pub fn has_key(provider_id: &str) -> bool {
    get_key(provider_id).ok().flatten().is_some()
}

/// Remove the key; succeeds when there was none.
pub fn delete_key(provider_id: &str) -> Result<()> {
    match entry(provider_id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(Error::Keyring(e.to_string())),
    }
}

/// Crate-internal: the key, if one is stored.
pub(crate) fn get_key(provider_id: &str) -> Result<Option<String>> {
    match entry(provider_id)?.get_password() {
        Ok(k) if !k.is_empty() => Ok(Some(k)),
        Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(Error::Keyring(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Touches the real OS keychain with a dummy entry and removes it again. Run with
    /// `cargo test -- --ignored keychain_roundtrip`.
    #[test]
    #[ignore]
    fn keychain_roundtrip() {
        let id = format!("recap-test-{}", std::process::id());
        assert!(!has_key(&id));
        set_key(&id, "dummy-not-a-real-key").unwrap();
        assert!(has_key(&id));
        assert_eq!(get_key(&id).unwrap().as_deref(), Some("dummy-not-a-real-key"));
        delete_key(&id).unwrap();
        assert!(!has_key(&id));
        delete_key(&id).unwrap();
    }
}
