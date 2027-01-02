//! Google OAuth 2.0 for desktop apps, ported from Mailspring's onboarding flow
//! (`app/internal_packages/onboarding/lib/onboarding-constants.ts` and
//! `onboarding-helpers.ts`). The installed-app client ID and secret are the ones
//! Mailspring ships for its loopback redirect `http://127.0.0.1:12141`.
//!
//! Flow: authorization code + PKCE (S256) + state, opened in the system browser,
//! callback received on the loopback listener, exchanged for an offline refresh
//! token. Access tokens are refreshed with the refresh token and kept in memory.

use base64::Engine;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub const GMAIL_CLIENT_ID: &str = "662287800555-pdiq3r3puob8a44locitndbocua7c30f.apps.googleusercontent.com";
pub const GMAIL_CLIENT_SECRET: &str = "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";
pub const LOCAL_SERVER_PORT: u16 = 12141;

/// Gmail-only scopes. Mailspring also asked for contacts and calendar; LunaMail
/// only needs mail plus the basic profile used to show the account name.
pub const GMAIL_SCOPES: [&str; 3] = [
    "https://mail.google.com/",
    "https://www.googleapis.com/auth/userinfo.email",
    "https://www.googleapis.com/auth/userinfo.profile",
];

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/auth";
const TOKEN_URL: &str = "https://www.googleapis.com/oauth2/v4/token";
const USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v1/userinfo?alt=json";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";

#[derive(Debug, thiserror::Error)]
pub enum OAuthError {
    #[error("Browser sign-in timed out")]
    Timeout,
    #[error("Sign-in was cancelled")]
    Cancelled,
    #[error("Google returned an error: {0}")]
    Provider(String),
    #[error("OAuth state did not match")]
    StateMismatch,
    #[error("Network error: {0}")]
    Network(String),
    #[error("Invalid response: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UserInfo {
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub picture: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TokenSet {
    pub access_token: String,
    pub expires_at: Instant,
}

impl TokenSet {
    pub fn from_response(resp: &TokenResponse) -> Self {
        let secs = resp.expires_in.unwrap_or(3600).max(60) as u64;
        Self {
            access_token: resp.access_token.clone(),
            expires_at: Instant::now() + Duration::from_secs(secs),
        }
    }

    pub fn is_expired(&self) -> bool {
        Instant::now() + Duration::from_secs(60) >= self.expires_at
    }
}

fn random_urlsafe(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
}

pub fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

pub fn redirect_uri() -> String {
    format!("http://127.0.0.1:{LOCAL_SERVER_PORT}")
}

/// Builds the consent URL. `login_hint` preselects an account when adding one, and
/// `prompt=select_account consent` always lets the user pick an account and keeps
/// Google issuing a refresh token (same prompt Mailspring uses).
pub fn build_auth_url(verifier: &str, state: &str, login_hint: Option<&str>) -> String {
    let challenge = pkce_challenge(verifier);
    let scope = GMAIL_SCOPES.join(" ");
    let redirect = redirect_uri();
    let mut params: Vec<(&str, &str)> = vec![
        ("client_id", GMAIL_CLIENT_ID),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", &scope),
        ("access_type", "offline"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("prompt", "select_account consent"),
        ("include_granted_scopes", "true"),
    ];
    if let Some(hint) = login_hint {
        params.push(("login_hint", hint));
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params)
        .finish();
    format!("{AUTH_URL}?{query}")
}

#[derive(Debug)]
pub struct AuthCode {
    pub code: String,
}

/// Waits for Google to redirect to the loopback listener with `code` and the
/// matching `state`. Answers with a small page that tells the user to go back to
/// LunaMail. Only one request is served.
pub async fn wait_for_callback(expected_state: &str, timeout: Duration) -> Result<AuthCode, OAuthError> {
    let listener = TcpListener::bind(("127.0.0.1", LOCAL_SERVER_PORT))
        .await
        .map_err(|e| OAuthError::Network(format!("Cannot listen on 127.0.0.1:{LOCAL_SERVER_PORT}: {e}")))?;

    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let accepted = tokio::time::timeout_at(deadline, listener.accept()).await;
        let (mut socket, _) = match accepted {
            Err(_) => return Err(OAuthError::Timeout),
            Ok(Err(e)) => return Err(OAuthError::Network(e.to_string())),
            Ok(Ok(pair)) => pair,
        };

        let mut buf = vec![0u8; 65536];
        let n = match socket.read(&mut buf).await {
            Ok(n) if n > 0 => n,
            _ => continue,
        };
        let request = String::from_utf8_lossy(&buf[..n]);
        let first_line = request.lines().next().unwrap_or("");
        let target = first_line.split_whitespace().nth(1).unwrap_or("");

        // Browsers ask for /favicon.ico and other paths; only the root carries the code.
        let Some(query) = target.split_once('?').map(|(_, q)| q) else {
            let _ = respond(&mut socket, 404, "Not found").await;
            continue;
        };
        let params: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let get = |key: &str| {
            params
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };

        if let Some(err) = get("error") {
            let _ = respond(
                &mut socket,
                200,
                "<h3>Sign-in was not completed</h3><p>You can close this tab and return to LunaMail.</p>",
            )
            .await;
            return Err(if err == "access_denied" {
                OAuthError::Cancelled
            } else {
                OAuthError::Provider(err)
            });
        }
        let Some(code) = get("code") else {
            let _ = respond(&mut socket, 400, "Missing authorization code").await;
            continue;
        };

        let state_ok = get("state").as_deref() == Some(expected_state);
        if !state_ok {
            let _ = respond(&mut socket, 400, "Sign-in state did not match. Please try again.").await;
            return Err(OAuthError::StateMismatch);
        }

        let _ = respond(
            &mut socket,
            200,
            "<!doctype html><html><head><title>LunaMail</title><meta charset=\"utf-8\"><style>\
             body{background:#10131c;color:#e8ecf8;font-family:system-ui,sans-serif;display:flex;\
             align-items:center;justify-content:center;height:100vh;margin:0}\
             .card{background:#1a2030;border:1px solid #2c3450;border-radius:18px;padding:36px 44px;\
             text-align:center;box-shadow:0 20px 60px rgba(0,0,0,.45)}\
             h1{font-size:22px;margin:0 0 8px;color:#aeb9ff}p{margin:0;color:#9aa3bd}</style></head>\
             <body><div class=\"card\"><h1>LunaMail is signed in</h1>\
             <p>You can close this tab and return to the app.</p></div></body></html>",
        )
        .await;

        return Ok(AuthCode { code });
    }
}

async fn respond(socket: &mut tokio::net::TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await?;
    socket.flush().await
}

async fn post_form(client: &reqwest::Client, url: &str, form: &[(&str, &str)]) -> Result<TokenResponse, OAuthError> {
    let resp = client
        .post(url)
        .form(form)
        .send()
        .await
        .map_err(|e| OAuthError::Network(e.to_string()))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| OAuthError::Network(e.to_string()))?;
    let parsed: TokenResponse = serde_json::from_str(&text)
        .map_err(|e| OAuthError::InvalidResponse(format!("{e}: {text}")))?;
    if !status.is_success() || parsed.error.is_some() {
        let msg = parsed
            .error_description
            .or(parsed.error)
            .unwrap_or_else(|| format!("HTTP {status}: {text}"));
        return Err(OAuthError::Provider(msg));
    }
    Ok(parsed)
}

/// Exchanges the authorization code for tokens. Uses the same endpoint and form
/// fields as Mailspring's `buildGmailAccountFromAuthResponse`.
pub async fn exchange_code(
    client: &reqwest::Client,
    code: &str,
    verifier: &str,
) -> Result<TokenResponse, OAuthError> {
    let redirect = redirect_uri();
    let resp = post_form(
        client,
        TOKEN_URL,
        &[
            ("code", code),
            ("client_id", GMAIL_CLIENT_ID),
            ("client_secret", GMAIL_CLIENT_SECRET),
            ("redirect_uri", &redirect),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code"),
        ],
    )
    .await?;
    if resp.refresh_token.is_none() {
        return Err(OAuthError::Provider(
            "Google did not return a refresh token. Remove LunaMail from your Google account permissions and sign in again.".into(),
        ));
    }
    Ok(resp)
}

pub async fn refresh_access_token(
    client: &reqwest::Client,
    refresh_token: &str,
) -> Result<TokenResponse, OAuthError> {
    post_form(
        client,
        TOKEN_URL,
        &[
            ("client_id", GMAIL_CLIENT_ID),
            ("client_secret", GMAIL_CLIENT_SECRET),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ],
    )
    .await
}

pub async fn fetch_userinfo(client: &reqwest::Client, access_token: &str) -> Result<UserInfo, OAuthError> {
    let resp = client
        .get(USERINFO_URL)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| OAuthError::Network(e.to_string()))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| OAuthError::Network(e.to_string()))?;
    if !status.is_success() {
        return Err(OAuthError::Provider(format!("profile request failed ({status}): {text}")));
    }
    serde_json::from_str(&text).map_err(|e| OAuthError::InvalidResponse(format!("{e}: {text}")))
}

/// Revokes the grant for a refresh token, matching Mailspring's `oauth-revocation.ts`.
/// Failures are non-fatal: the local account is removed either way.
pub async fn revoke(client: &reqwest::Client, token: &str) {
    let _ = client
        .post(REVOKE_URL)
        .form(&[("token", token)])
        .timeout(Duration::from_secs(5))
        .send()
        .await;
}

/// Runs the complete interactive sign-in: opens the browser, waits for the
/// callback, exchanges the code and returns the refresh token, access token and profile.
pub async fn sign_in(
    client: &reqwest::Client,
    opener: impl Fn(&str) -> Result<(), String>,
    login_hint: Option<&str>,
    cancel: &tokio::sync::Notify,
) -> Result<(TokenResponse, UserInfo, String), OAuthError> {
    let verifier = random_urlsafe(32);
    let state = random_urlsafe(32);
    let url = build_auth_url(&verifier, &state, login_hint);
    opener(&url).map_err(OAuthError::Network)?;

    let callback = tokio::select! {
        r = wait_for_callback(&state, Duration::from_secs(300)) => r?,
        _ = cancel.notified() => return Err(OAuthError::Cancelled),
    };

    let tokens = exchange_code(client, &callback.code, &verifier).await?;
    let user = fetch_userinfo(client, &tokens.access_token).await?;
    Ok((tokens, user, verifier))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_url_has_required_pkce_params() {
        let url = build_auth_url("verifier123", "state456", None);
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/auth?"));
        assert!(url.contains("client_id=662287800555-"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A12141"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("state=state456"));
        assert!(!url.contains("calendar"));
        assert!(!url.contains("contacts"));
        assert!(!url.contains("microsoftonline"));
    }

    #[test]
    fn pkce_challenge_matches_rfc7636_vector() {
        // RFC 7636 Appendix B
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn login_hint_is_encoded() {
        let url = build_auth_url("v", "s", Some("a+b@example.com"));
        assert!(url.contains("login_hint=a%2Bb%40example.com"));
    }
}
