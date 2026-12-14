//! Pure parsing for the native loopback listener: it feeds received bytes to
//! [`CodexCallbackHeaders`], decides with [`CodexCallbackParser`], and sends
//! [`CodexCallbackDecision::http_response`].

use std::collections::HashMap;

use super::{CodexAuthenticationError, CodexProtocol};

const MAX_HEADER_BYTES: usize = 65_536;
const TERMINATOR: &[u8] = b"\r\n\r\n";
const TOKEN_CHARACTERS: &[u8] =
    b"!#$%&'*+-.^_`|~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const TARGET_CHARACTERS: &[u8] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~!$&'()*+,;=:@/?%";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodexCallbackHeaderResult {
    Pending,
    Rejected,
    Complete(Vec<u8>),
}

/// Accumulates a request head up to 64 KiB, inclusive of the blank line.
#[derive(Debug, Default)]
pub struct CodexCallbackHeaders {
    data: Vec<u8>,
}

impl CodexCallbackHeaders {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn append(&mut self, chunk: &[u8], eof: bool) -> CodexCallbackHeaderResult {
        let search_start = self.data.len().saturating_sub(3);
        let room = (MAX_HEADER_BYTES + 1).saturating_sub(self.data.len());
        self.data.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if let Some(position) = self.data[search_start..]
            .windows(TERMINATOR.len())
            .position(|window| window == TERMINATOR)
        {
            let end = search_start + position + TERMINATOR.len();
            if end > MAX_HEADER_BYTES {
                return CodexCallbackHeaderResult::Rejected;
            }
            return CodexCallbackHeaderResult::Complete(self.data[..end].to_vec());
        }
        if self.data.len() > MAX_HEADER_BYTES || eof {
            CodexCallbackHeaderResult::Rejected
        } else {
            CodexCallbackHeaderResult::Pending
        }
    }
}

/// No `Debug`: `Code` holds the authorization code.
#[derive(Clone, PartialEq, Eq)]
pub enum CodexCallbackDecision {
    /// Answer with this status and keep waiting for the real callback.
    Reject(u16),
    Code(String),
    /// The provider redirected with `error`: answer 400 and fail the login.
    ProviderError,
}

impl CodexCallbackDecision {
    pub fn status(&self) -> u16 {
        match self {
            Self::Reject(status) => *status,
            Self::Code(_) => 200,
            Self::ProviderError => 400,
        }
    }

    /// The login outcome, or `None` when the listener should keep waiting.
    pub fn outcome(&self) -> Option<Result<String, CodexAuthenticationError>> {
        match self {
            Self::Reject(_) => None,
            Self::Code(code) => Some(Ok(code.clone())),
            Self::ProviderError => Some(Err(CodexAuthenticationError::CallbackRejected)),
        }
    }

    /// A complete HTTP/1.1 response that echoes nothing from the request. iOS passes its
    /// `entrevoix://oauth` URL so the success page closes `ASWebAuthenticationSession`.
    pub fn http_response(&self, app_return_url: Option<&str>) -> Vec<u8> {
        let status = self.status();
        let body = match app_return_url {
            _ if status != 200 => "<p>Authorization failed.</p>".to_owned(),
            None => "<p>You can return to Entrevoix.</p>".to_owned(),
            Some(url) => format!(
                "<p>You can return to Entrevoix.</p><script>window.location.replace('{url}');</script>"
            ),
        };
        let body = format!("<html><body>{body}</body></html>");
        let reason = match status {
            200 => "OK",
            404 => "Not Found",
            _ => "Bad Request",
        };
        format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }
}

pub struct CodexCallbackParser;

impl CodexCallbackParser {
    /// Validates a complete request head strictly and extracts the code for `expected_state`.
    pub fn parse(header: &[u8], expected_state: &str) -> CodexCallbackDecision {
        use CodexCallbackDecision::Reject;
        if header.len() > MAX_HEADER_BYTES || !header.ends_with(TERMINATOR) {
            return Reject(400);
        }
        let Ok(text) = std::str::from_utf8(&header[..header.len() - TERMINATOR.len()]) else {
            return Reject(400);
        };
        let mut lines = text.split("\r\n");
        let request: Vec<&str> = lines.next().unwrap_or_default().split(' ').collect();
        if request.len() != 3
            || request[0] != "GET"
            || !["HTTP/1.0", "HTTP/1.1"].contains(&request[2])
        {
            return Reject(400);
        }
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                return Reject(400);
            };
            if name.is_empty()
                || !name.bytes().all(|byte| TOKEN_CHARACTERS.contains(&byte))
                || !value
                    .chars()
                    .all(|c| c == '\t' || (c >= ' ' && c != '\u{7F}'))
            {
                return Reject(400);
            }
        }
        let target = request[1];
        if !target.starts_with('/')
            || target.starts_with("//")
            || !target.bytes().all(|byte| TARGET_CHARACTERS.contains(&byte))
            || percent_decode(target).is_none()
        {
            return Reject(400);
        }
        let (path, query) = match target.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (target, None),
        };
        if path != CodexProtocol::CALLBACK_PATH {
            return Reject(404);
        }
        let mut items = HashMap::new();
        for pair in query.into_iter().flat_map(|query| query.split('&')) {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let (Some(name), Some(value)) = (percent_decode(name), percent_decode(value)) else {
                return Reject(400);
            };
            if name.is_empty() || items.insert(name, value).is_some() {
                return Reject(400);
            }
        }
        if items
            .get("state")
            .is_none_or(|state| state.is_empty() || state != expected_state)
        {
            return Reject(400);
        }
        if let Some(error) = items.get("error") {
            if error.is_empty() || items.contains_key("code") {
                return Reject(400);
            }
            return CodexCallbackDecision::ProviderError;
        }
        match items.remove("code") {
            Some(code) if !code.is_empty() => CodexCallbackDecision::Code(code),
            _ => Reject(400),
        }
    }
}

/// Foundation's `removingPercentEncoding`: `None` on a malformed escape or invalid UTF-8.
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes.get(index + 1..index + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            decoded.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}
