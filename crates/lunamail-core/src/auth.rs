//! Secure credential storage (OS keyring) and access-token refresh.

use crate::gmail::{GmailError, TokenProvider};
use crate::oauth::{self, TokenSet};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const KEYRING_SERVICE: &str = "lunamail";
const ACCESS_KEYRING_SERVICE: &str = "lunamail-access";

fn entry(service: &str, user: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, user).map_err(|e| format!("Keyring unavailable: {e}"))
}

pub fn store_refresh_token(account_id: &str, token: &str) -> Result<(), String> {
    entry(KEYRING_SERVICE, &format!("refresh:{account_id}"))?
        .set_password(token)
        .map_err(|e| format!("Could not save the token in the OS keyring: {e}"))
}

pub fn load_refresh_token(account_id: &str) -> Result<Option<String>, String> {
    match entry(KEYRING_SERVICE, &format!("refresh:{account_id}"))?.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("Could not read the token from the OS keyring: {e}")),
    }
}

pub fn delete_refresh_token(account_id: &str) {
    if let Ok(e) = entry(KEYRING_SERVICE, &format!("refresh:{account_id}")) {
        let _ = e.delete_credential();
    }
    // Access tokens are only a cache; remove them too if a keyring is usable.
    if let Ok(e) = entry(ACCESS_KEYRING_SERVICE, &format!("access:{account_id}")) {
        let _ = e.delete_credential();
    }
}

/// Holds the in-memory access token for one account and refreshes it with the
/// refresh token from the OS keyring when it is missing or near expiry.
pub struct AccountTokens {
    account_id: String,
    http: reqwest::Client,
    cache: Arc<Mutex<HashMap<String, TokenSet>>>,
}

impl AccountTokens {
    pub fn new(account_id: &str, http: reqwest::Client, cache: Arc<Mutex<HashMap<String, TokenSet>>>) -> Self {
        Self {
            account_id: account_id.to_string(),
            http,
            cache,
        }
    }

    /// Seeds the cache from an interactive sign-in so the first API call works
    /// before any refresh happens.
    pub fn seed(&self, tokens: &oauth::TokenResponse) {
        self.cache
            .lock()
            .unwrap()
            .insert(self.account_id.clone(), TokenSet::from_response(tokens));
    }

    async fn refresh(&self) -> Result<TokenSet, GmailError> {
        let refresh_token = load_refresh_token(&self.account_id)
            .map_err(GmailError::Network)?
            .ok_or(GmailError::NotSignedIn)?;
        let http = self.http.clone();
        let response = oauth::refresh_access_token(&http, &refresh_token)
            .await
            .map_err(|e| match e {
                oauth::OAuthError::Provider(msg) if msg.contains("invalid_grant") => GmailError::NotSignedIn,
                oauth::OAuthError::Network(m) => GmailError::Network(m),
                other => GmailError::Invalid(other.to_string()),
            })?;
        if let Some(new_refresh) = &response.refresh_token {
            if new_refresh != &refresh_token {
                let _ = store_refresh_token(&self.account_id, new_refresh);
            }
        }
        let set = TokenSet::from_response(&response);
        self.cache.lock().unwrap().insert(self.account_id.clone(), set.clone());
        Ok(set)
    }

    fn cached_valid(&self) -> Option<String> {
        let map = self.cache.lock().unwrap();
        map.get(&self.account_id)
            .filter(|t| !t.is_expired())
            .map(|t| t.access_token.clone())
    }
}

#[async_trait::async_trait]
impl TokenProvider for AccountTokens {
    async fn access_token(&self) -> Result<String, GmailError> {
        if let Some(token) = self.cached_valid() {
            return Ok(token);
        }
        let set = self.refresh().await?;
        Ok(set.access_token)
    }
}
