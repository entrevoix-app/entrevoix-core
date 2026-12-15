use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use entrevoix_core::domain::PortError;
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{Client, RequestBuilder, redirect};
use url::Url;

const MAX_REDIRECTS: usize = 10;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// Provider responses are small JSON documents; a larger body is refused rather than buffered.
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// A fresh client per request, like Swift's ephemeral `URLSession`: no cookie store, no cache,
/// and redirects followed only within the original origin, so credentials never reach another
/// host. `timeout` is an idle timeout, as `URLRequest.timeoutInterval` is.
pub(crate) fn safe_client(timeout: f64) -> Result<Client, PortError> {
    let timeout = Duration::try_from_secs_f64(timeout)
        .ok()
        .filter(|timeout| !timeout.is_zero())
        .unwrap_or(DEFAULT_TIMEOUT);
    Client::builder()
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > MAX_REDIRECTS {
                attempt.error("too many redirects")
            } else if attempt
                .previous()
                .first()
                .is_some_and(|original| allows_redirect(original, attempt.url()))
            {
                attempt.follow()
            } else {
                // Like `completionHandler(nil)`: the 3xx response becomes the result.
                attempt.stop()
            }
        }))
        .connect_timeout(timeout)
        .read_timeout(timeout)
        .build()
        .map_err(transport_error)
}

/// Sends the request and returns the status code and the whole body, refusing cleartext to
/// non-local hosts and bodies over `MAX_RESPONSE_BYTES`.
pub(crate) async fn data(request: RequestBuilder) -> Result<(u16, Vec<u8>), PortError> {
    let (client, request) = request.build_split();
    let request = request.map_err(transport_error)?;
    // Redirects stay on the same origin, so checking the first URL covers the whole exchange.
    if !allows_transport(request.url()) {
        return Err(PortError::unloggable(
            "The resource could not be loaded because the App Transport Security policy requires the use of a secure connection.",
        ));
    }
    let mut response = client.execute(request).await.map_err(transport_error)?;
    let status = response.status().as_u16();
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(response_too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(response_too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

/// The app's ATS policy (`NSAllowsLocalNetworking` only): https anywhere, http only to local
/// hosts, which reqwest would otherwise allow on every platform.
pub(crate) fn allows_transport(url: &Url) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => match url.host() {
            Some(url::Host::Ipv4(address)) => is_local_ipv4(address),
            Some(url::Host::Ipv6(address)) => is_local_ipv6(address),
            Some(url::Host::Domain(domain)) => {
                let domain = domain.trim_end_matches('.');
                !domain.contains('.') || domain.ends_with(".local")
            }
            None => false,
        },
        _ => false,
    }
}

fn is_local_ipv4(address: Ipv4Addr) -> bool {
    address.is_loopback() || address.is_private() || address.is_link_local()
}

fn is_local_ipv6(address: Ipv6Addr) -> bool {
    address.to_ipv4_mapped().map_or(
        address.is_loopback() || address.is_unique_local() || address.is_unicast_link_local(),
        is_local_ipv4,
    )
}

fn response_too_large() -> PortError {
    PortError::unloggable("The requested resource exceeds the maximum size allowed.")
}

/// `Url` lowercases every scheme but only http(s) hosts, so hosts compare case-insensitively
/// like Swift `SameOriginPolicy`.
pub(crate) fn allows_redirect(original: &Url, redirected: &Url) -> bool {
    original.scheme() == redirected.scheme()
        && original.host_str().map(str::to_lowercase)
            == redirected.host_str().map(str::to_lowercase)
        && original.port_or_known_default() == redirected.port_or_known_default()
}

/// A header whose value is hidden from `Debug`; `None` when the name or value is not valid HTTP.
pub(crate) fn secret_header(name: &str, value: &str) -> Option<(HeaderName, HeaderValue)> {
    let name = HeaderName::from_bytes(name.as_bytes()).ok()?;
    let mut value = HeaderValue::from_str(value).ok()?;
    value.set_sensitive(true);
    Some((name, value))
}

/// Swift surfaces `URLError`s, which are not log-safe, through their localized description.
fn transport_error(error: reqwest::Error) -> PortError {
    let message = if error.is_timeout() {
        "The request timed out."
    } else if error.is_connect() {
        "Could not connect to the server."
    } else {
        "A network error occurred."
    };
    PortError::unloggable(message)
}

/// Swift's `DecodingError` description; it is neither log-safe nor a typed adapter error.
pub(crate) fn decoding_error() -> PortError {
    PortError::unloggable("The data couldn't be read because it isn't in the correct format.")
}

pub(crate) fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

#[cfg(test)]
mod tests {
    use super::{allows_redirect, allows_transport};
    use url::Url;

    fn allows(from: &str, to: &str) -> bool {
        allows_redirect(&Url::parse(from).unwrap(), &Url::parse(to).unwrap())
    }

    #[test]
    fn same_origin_policy_compares_scheme_host_and_effective_port() {
        assert!(allows(
            "https://api.example.com/v1/models",
            "https://API.example.com:443/v2"
        ));
        assert!(allows("http://127.0.0.1:8080/a", "http://127.0.0.1:8080/b"));
        assert!(!allows(
            "https://api.example.com/a",
            "http://api.example.com/a"
        ));
        assert!(!allows(
            "https://api.example.com/a",
            "https://evil.example.com/a"
        ));
        assert!(!allows(
            "http://127.0.0.1:8080/a",
            "http://127.0.0.1:8081/a"
        ));
    }

    // Swift: NetworkSafetyTests.swift:7 testSameOriginPolicyAcceptsCaseAndImplicitPorts
    #[test]
    fn same_origin_policy_accepts_case_and_implicit_ports() {
        assert!(allows(
            "HTTPS://EXAMPLE.com/path",
            "https://example.COM:443/other"
        ));
        assert!(allows(
            "http://example.com:80/path",
            "http://example.com/other"
        ));
        assert!(allows(
            "custom://example.com/path",
            "CUSTOM://EXAMPLE.COM/other"
        ));
    }

    // Swift: NetworkSafetyTests.swift:22 testSameOriginPolicyRejectsSchemeHostAndPortChanges
    #[test]
    fn same_origin_policy_rejects_scheme_host_and_port_changes() {
        for redirected in [
            "http://example.com/path",
            "https://other.example.com/path",
            "https://example.com:444/path",
        ] {
            assert!(
                !allows("https://example.com/path", redirected),
                "{redirected}"
            );
        }
    }

    #[test]
    fn cleartext_is_allowed_only_to_local_hosts() {
        let allowed = |url: &str| allows_transport(&Url::parse(url).unwrap());
        assert!(allowed("https://api.example.com/v1"));
        assert!(allowed("https://8.8.8.8/v1"));
        for local in [
            "http://127.0.0.1:8080/v1",
            "http://localhost:11434/v1",
            "http://[::1]/v1",
            "http://10.0.0.2/v1",
            "http://192.168.1.10/v1",
            "http://172.16.0.1/v1",
            "http://169.254.1.1/v1",
            "http://[fe80::1]/v1",
            "http://[fd00::1]/v1",
            "http://[::ffff:127.0.0.1]/v1",
            "http://studio.local/v1",
            "http://studio.local./v1",
        ] {
            assert!(allowed(local), "{local}");
        }
        for remote in [
            "http://api.example.com/v1",
            "http://8.8.8.8/v1",
            "http://[2001:db8::1]/v1",
            "http://[::ffff:8.8.8.8]/v1",
            "http://local.example.com/v1",
            "file:///tmp/models",
        ] {
            assert!(!allowed(remote), "{remote}");
        }
    }
}
