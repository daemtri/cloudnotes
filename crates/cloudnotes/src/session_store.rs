use cloudnotes_core::Session;

const SERVICE: &str = "cloudnotes";
const ACCOUNT: &str = "huawei-session";

/// Load the saved session from the Windows Credential Manager.
///
/// For local testing, `CLOUDNOTES_SESSION_FILE` may point at a JSON file with
/// a serialized [`Session`]; it takes precedence over the credential store.
pub fn load_session() -> Option<Session> {
    if let Ok(path) = std::env::var("CLOUDNOTES_SESSION_FILE") {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(session) = serde_json::from_str::<Session>(&raw) {
                if session.is_authenticated() {
                    return Some(session);
                }
            }
        }
    }
    let entry = keyring::Entry::new(SERVICE, ACCOUNT).ok()?;
    let raw = entry.get_password().ok()?;
    let session: Session = serde_json::from_str(&raw).ok()?;
    session.is_authenticated().then_some(session)
}

pub fn save_session(session: &Session) {
    let Ok(raw) = serde_json::to_string(session) else {
        return;
    };
    if let Ok(entry) = keyring::Entry::new(SERVICE, ACCOUNT) {
        let _ = entry.set_password(&raw);
    }
}

pub fn clear_session() {
    if let Ok(entry) = keyring::Entry::new(SERVICE, ACCOUNT) {
        let _ = entry.delete_credential();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn credential_store_roundtrip() {
        let session = Session::from_pairs([("loginID", "test-login"), ("token", "test-token")]);
        save_session(&session);
        assert_eq!(load_session(), Some(session));
        clear_session();
        assert!(load_session().is_none());
    }
}
