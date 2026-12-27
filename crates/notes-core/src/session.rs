use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Browser cookies for `cloud.huawei.com`.
///
/// `loginID` and `token` are the only cookies required for read requests.
/// Write requests additionally rotate `CSRFToken` / `shareToken` through the
/// `csrftoken` response header.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    cookies: BTreeMap<String, String>,
}

impl Session {
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut session = Self::default();
        for (name, value) in pairs {
            let name = name.into();
            let value = value.into();
            if !name.is_empty() && !value.is_empty() {
                session.cookies.insert(name, value);
            }
        }
        session
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.get(name).map(String::as_str)
    }

    pub fn cookies(&self) -> &BTreeMap<String, String> {
        &self.cookies
    }

    pub fn set_cookie(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name = name.into();
        let value = value.into();
        if value.is_empty() {
            self.cookies.remove(&name);
        } else {
            self.cookies.insert(name, value);
        }
    }

    pub fn remove_cookie(&mut self, name: &str) {
        self.cookies.remove(name);
    }

    /// A usable session must carry both Huawei ID auth cookies.
    pub fn is_authenticated(&self) -> bool {
        ["loginID", "token"].iter().all(|name| {
            self.cookie(name)
                .is_some_and(|value| !value.trim().is_empty())
        })
    }

    pub fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn user_id(&self) -> Option<&str> {
        self.cookie("userId")
            .filter(|value| !value.trim().is_empty())
    }

    pub fn csrf_token(&self) -> Option<&str> {
        self.cookie("shareToken")
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                self.cookie("CSRFToken")
                    .filter(|value| !value.trim().is_empty())
            })
    }

    /// Apply one `Set-Cookie` response header line.
    pub fn apply_set_cookie(&mut self, header: &str) {
        let first = header.split(';').next().unwrap_or_default().trim();
        if let Some((name, value)) = first.split_once('=') {
            let name = name.trim();
            let value = value.trim();
            if !name.is_empty() {
                if value.is_empty() {
                    self.cookies.remove(name);
                } else {
                    self.cookies.insert(name.to_string(), value.to_string());
                }
            }
        }
    }

    /// The server rotates the CSRF token on write operations.
    pub fn update_csrf(&mut self, token: &str) {
        let token = token.trim();
        if token.is_empty() {
            return;
        }
        self.cookies
            .insert("CSRFToken".to_string(), token.to_string());
        self.cookies
            .insert("shareToken".to_string(), token.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_needs_login_id_and_token() {
        assert!(!Session::default().is_authenticated());
        let only_login = Session::from_pairs([("loginID", "abc")]);
        assert!(!only_login.is_authenticated());

        let session = Session::from_pairs([("loginID", "abc"), ("token", "def")]);
        assert!(session.is_authenticated());
    }

    #[test]
    fn cookie_header_and_lookup() {
        let session = Session::from_pairs([("loginID", "abc"), ("token", "def"), ("userId", "42")]);
        assert_eq!(session.cookie_header(), "loginID=abc; token=def; userId=42");
        assert_eq!(session.user_id(), Some("42"));
    }

    #[test]
    fn csrf_prefers_share_token() {
        let mut session = Session::default();
        session.set_cookie("CSRFToken", "old");
        assert_eq!(session.csrf_token(), Some("old"));
        session.set_cookie("shareToken", "new");
        assert_eq!(session.csrf_token(), Some("new"));

        session.update_csrf("rotated");
        assert_eq!(session.cookie("CSRFToken"), Some("rotated"));
        assert_eq!(session.cookie("shareToken"), Some("rotated"));
        assert_eq!(session.csrf_token(), Some("rotated"));
    }

    #[test]
    fn applies_set_cookie_attributes_ignored() {
        let mut session = Session::default();
        session.apply_set_cookie("JSESSIONID=abc123; Path=/; Secure; HttpOnly");
        session.apply_set_cookie("CSRFToken=xyz; Path=/; Max-Age=3600");
        assert_eq!(session.cookie("JSESSIONID"), Some("abc123"));
        assert_eq!(session.cookie("CSRFToken"), Some("xyz"));

        session.apply_set_cookie("CSRFToken=; Path=/; Max-Age=0");
        assert_eq!(session.cookie("CSRFToken"), None);
    }
}
