use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD_INDIFFERENT;
use entrevoix_core::domain::PortError;
use entrevoix_core::ports::{CodexCredentials, REFERENCE_DATE_UNIX_SECONDS};
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use super::{CodexAuthenticationError, CodexProtocol};
use crate::safe_network_session::{data, is_success, safe_client};

const DEFAULT_EXPIRES_IN: f64 = 3_600.0;
/// `URLRequest`'s default timeout.
const TOKEN_REQUEST_TIMEOUT: f64 = 60.0;

/// No `Debug`: every field is a secret.
#[derive(Deserialize)]
struct CodexTokenResponse {
    id_token: Option<String>,
    access_token: String,
    refresh_token: String,
    expires_in: Option<f64>,
}

/// OAuth token endpoint client for the ChatGPT Codex client id.
#[derive(Clone, Debug)]
pub struct CodexOAuthTokenClient {
    issuer: Url,
    now: fn() -> f64,
}

impl Default for CodexOAuthTokenClient {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexOAuthTokenClient {
    pub fn new() -> Self {
        Self {
            issuer: Url::parse(CodexProtocol::ISSUER).expect("valid issuer"),
            now: now_since_reference_date,
        }
    }

    /// Points the client at another issuer; used by tests.
    pub fn with_issuer(mut self, issuer: Url) -> Self {
        self.issuer = issuer;
        self
    }

    /// `now` returns seconds since 2001-01-01 UTC, the `CodexCredentials::expires_at` scale.
    pub fn with_now(mut self, now: fn() -> f64) -> Self {
        self.now = now;
        self
    }

    pub fn authorization_url(&self, redirect_uri: &Url, challenge: &str, state: &str) -> Url {
        let mut url = self.endpoint("oauth/authorize");
        let query = form_body(&[
            ("response_type", "code"),
            ("client_id", CodexProtocol::CLIENT_ID),
            ("redirect_uri", redirect_uri.as_str()),
            ("scope", "openid profile email offline_access"),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("id_token_add_organizations", "true"),
            ("codex_cli_simplified_flow", "true"),
            ("state", state),
            ("originator", "opencode"),
        ]);
        url.set_query(Some(&query));
        url
    }

    pub async fn exchange(
        &self,
        code: &str,
        redirect_uri: &Url,
        verifier: &str,
    ) -> Result<CodexCredentials, PortError> {
        self.request_token(
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri.as_str()),
                ("client_id", CodexProtocol::CLIENT_ID),
                ("code_verifier", verifier),
            ],
            CodexAuthenticationError::TokenExchangeFailed,
            None,
        )
        .await
    }

    pub async fn refresh(
        &self,
        credentials: &CodexCredentials,
    ) -> Result<CodexCredentials, PortError> {
        self.request_token(
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &credentials.refresh_token),
                ("client_id", CodexProtocol::CLIENT_ID),
            ],
            CodexAuthenticationError::RefreshFailed,
            Some(credentials),
        )
        .await
    }

    async fn request_token(
        &self,
        items: &[(&str, &str)],
        failure: fn(u16) -> CodexAuthenticationError,
        fallback: Option<&CodexCredentials>,
    ) -> Result<CodexCredentials, PortError> {
        let request = safe_client(TOKEN_REQUEST_TIMEOUT)?
            .post(self.endpoint("oauth/token"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form_body(items));
        let (status, data) = data(request).await?;
        if !is_success(status) {
            return Err(failure(status).into());
        }
        let token: CodexTokenResponse = serde_json::from_slice(&data)
            .map_err(|_| CodexAuthenticationError::MalformedTokenResponse)?;
        let (account_id, compute_residency) =
            jwt_claims(token.id_token.as_deref().unwrap_or(&token.access_token));
        Ok(CodexCredentials {
            expires_at: (self.now)() + token.expires_in.unwrap_or(DEFAULT_EXPIRES_IN),
            account_id: account_id
                .or_else(|| fallback.and_then(|credentials| credentials.account_id.clone())),
            compute_residency: compute_residency
                .or_else(|| fallback.and_then(|credentials| credentials.compute_residency.clone())),
            access_token: token.access_token,
            refresh_token: token.refresh_token,
        })
    }

    fn endpoint(&self, path: &str) -> Url {
        self.issuer
            .join(path)
            .expect("relative path joins the issuer")
    }
}

fn now_since_reference_date() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
        - REFERENCE_DATE_UNIX_SECONDS
}

/// Percent-encodes everything except RFC 3986 unreserved characters, so a space is `%20`
/// and `+` is `%2B`, as Swift's `addingPercentEncoding` with that set does.
fn form_body(items: &[(&str, &str)]) -> String {
    items
        .iter()
        .map(|(name, value)| format!("{}={}", form_encode(name), form_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn form_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// Reads the account id and compute residency from an unverified JWT payload; they are only
/// routing hints sent back to the same backend.
fn jwt_claims(token: &str) -> (Option<String>, Option<String>) {
    let parts: Vec<&str> = token.split('.').filter(|part| !part.is_empty()).collect();
    let Some(Value::Object(claims)) = (parts.len() == 3)
        .then(|| URL_SAFE_NO_PAD_INDIFFERENT.decode(parts[1]).ok())
        .flatten()
        .and_then(|payload| serde_json::from_slice::<Value>(&payload).ok())
    else {
        return (None, None);
    };
    let string = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    let namespaced = claims.get("https://api.openai.com/auth");
    let account_id = string(claims.get("chatgpt_account_id"))
        .or_else(|| string(namespaced.and_then(|auth| auth.get("chatgpt_account_id"))))
        .or_else(|| {
            string(
                claims
                    .get("organizations")
                    .and_then(Value::as_array)
                    .and_then(|organizations| organizations.first())
                    .and_then(|organization| organization.get("id")),
            )
        });
    let residency = string(namespaced.and_then(|auth| auth.get("chatgpt_compute_residency")))
        .or_else(|| string(claims.get("chatgpt_compute_residency")))
        .filter(|residency| residency != "no_constraint");
    (account_id, residency)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(payload: &str) -> String {
        format!(
            "e30.{}.sig",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload)
        )
    }

    #[test]
    fn jwt_claims_prefer_top_level_account_and_namespaced_residency() {
        let token = jwt(
            r#"{"chatgpt_account_id":"top","chatgpt_compute_residency":"us","https://api.openai.com/auth":{"chatgpt_account_id":"nested","chatgpt_compute_residency":"eu"}}"#,
        );
        assert_eq!(jwt_claims(&token), (Some("top".into()), Some("eu".into())));
        let token = jwt(
            r#"{"organizations":[{"id":"org"}],"https://api.openai.com/auth":{"chatgpt_compute_residency":"no_constraint"}}"#,
        );
        assert_eq!(jwt_claims(&token), (Some("org".into()), None));
        assert_eq!(jwt_claims("not-a-jwt"), (None, None));
    }

    #[test]
    fn form_encoding_leaves_only_unreserved_characters() {
        assert_eq!(form_encode("a+b &=%~é"), "a%2Bb%20%26%3D%25~%C3%A9");
    }
}
