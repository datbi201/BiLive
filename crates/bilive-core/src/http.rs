//! Shared HTTP clients, structured failure classification, `Retry-After` parsing,
//! and bounded transient retries for all translation providers.

use crate::diag_log;
use anyhow::Result;
use chrono::{DateTime, Utc};
use reqwest::header::HeaderMap;
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use std::fmt;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// Modern desktop Chrome User-Agent used only on web translation endpoints.
pub const WEB_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default request timeout for cloud translation APIs and web endpoints.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const RETRY_DELAY: Duration = Duration::from_millis(250);
const MIN_RETRY_AFTER: Duration = Duration::from_secs(5);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);

static API_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(DEFAULT_REQUEST_TIMEOUT)
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(4)
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| Client::new())
});

static WEB_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .user_agent(WEB_USER_AGENT)
        .cookie_store(true)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(DEFAULT_REQUEST_TIMEOUT)
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(4)
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| Client::new())
});

/// Returns the shared HTTP client for BYOK API providers (no cookie jar).
pub fn shared_client() -> Client {
    API_CLIENT.clone()
}

/// Returns the shared HTTP client for keyless web translation providers (cookie jar + Chrome UA).
pub fn web_client() -> Client {
    WEB_CLIENT.clone()
}

/// Normalized error category used by the failover router and circuit breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    RateLimited,
    QuotaExceeded,
    AuthOrForbidden,
    ServerError,
    Timeout,
    Network,
    MissingCredentials,
    BadRequest,
    InvalidResponse,
}

impl FailureKind {
    /// Returns `true` when the failure should trigger automatic failover (if enabled).
    pub fn should_failover(self) -> bool {
        !matches!(self, Self::BadRequest)
    }

    /// Returns `true` when a batch call should abort immediately instead of retrying per-sentence.
    pub fn abort_batch_fallback(self) -> bool {
        matches!(
            self,
            Self::RateLimited
                | Self::QuotaExceeded
                | Self::AuthOrForbidden
                | Self::MissingCredentials
                | Self::Timeout
                | Self::Network
                | Self::ServerError
        )
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::RateLimited => "429",
            Self::QuotaExceeded => "quota",
            Self::AuthOrForbidden => "403/401",
            Self::ServerError => "5xx",
            Self::Timeout => "timeout",
            Self::Network => "network",
            Self::MissingCredentials => "no-key",
            Self::BadRequest => "400",
            Self::InvalidResponse => "invalid",
        }
    }
}

/// Structured provider failure carrying HTTP status, parsed `Retry-After`, and user-safe text.
#[derive(Debug, Clone)]
pub struct ServiceError {
    pub kind: FailureKind,
    pub provider: String,
    pub status: Option<u16>,
    pub retry_after: Option<Duration>,
    pub message: String,
}

impl ServiceError {
    pub fn new(kind: FailureKind, provider: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind,
            provider: provider.into(),
            status: None,
            retry_after: None,
            message: message.into(),
        }
    }

    pub fn with_status(mut self, status: StatusCode) -> Self {
        self.status = Some(status.as_u16());
        self
    }

    pub fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }

    /// Produces a compact reason tag suitable for UI status bars (e.g. `"HTTP 429"` or `"timeout"`).
    pub fn short_reason(&self) -> String {
        match self.status {
            Some(code) => format!("HTTP {code}"),
            None => self.kind.short_tag().to_string(),
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ServiceError {}

/// Extracts a `ServiceError` if `err` already wraps one, or classifies a `reqwest::Error`.
pub fn classify_anyhow_error(provider: &str, err: &anyhow::Error) -> ServiceError {
    if let Some(se) = err.downcast_ref::<ServiceError>() {
        return se.clone();
    }
    if let Some(re) = err.downcast_ref::<reqwest::Error>() {
        if re.is_timeout() {
            return ServiceError::new(
                FailureKind::Timeout,
                provider,
                format!("{provider} quá thời gian chờ"),
            );
        }
        if re.is_connect() {
            return ServiceError::new(
                FailureKind::Network,
                provider,
                format!("Không kết nối được tới {provider}"),
            );
        }
        if let Some(st) = re.status() {
            return classify_http_status(provider, st, None, "");
        }
    }
    ServiceError::new(FailureKind::InvalidResponse, provider, err.to_string())
}

/// Maps an HTTP status code into a structured `ServiceError` without exposing secrets.
pub fn classify_http_status(
    provider: &str,
    status: StatusCode,
    retry_after: Option<Duration>,
    body_snippet: &str,
) -> ServiceError {
    let code = status.as_u16();
    let kind = match status {
        StatusCode::TOO_MANY_REQUESTS => FailureKind::RateLimited,
        StatusCode::PAYMENT_REQUIRED => FailureKind::QuotaExceeded,
        st if st.as_u16() == 456 => FailureKind::QuotaExceeded, // DeepL quota exceeded
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => FailureKind::AuthOrForbidden,
        StatusCode::BAD_REQUEST => FailureKind::BadRequest,
        st if st.is_server_error() => FailureKind::ServerError,
        _ => FailureKind::InvalidResponse,
    };

    let msg = match kind {
        FailureKind::RateLimited => match retry_after {
            Some(d) => format!(
                "{provider} đang giới hạn tần suất (HTTP 429, thử lại sau {}s).",
                d.as_secs()
            ),
            None => format!("{provider} đang giới hạn tần suất (HTTP 429)."),
        },
        FailureKind::QuotaExceeded => format!("{provider} đã hết hạn mức (HTTP {code})."),
        FailureKind::AuthOrForbidden => format!("{provider} từ chối truy cập (HTTP {code})."),
        FailureKind::ServerError => format!("{provider} gặp lỗi máy chủ (HTTP {code})."),
        _ => {
            let trimmed = body_snippet.trim();
            if trimmed.is_empty() {
                format!("{provider} lỗi HTTP {code}.")
            } else {
                format!("{provider} lỗi HTTP {code}: {trimmed}")
            }
        }
    };

    ServiceError::new(kind, provider, msg)
        .with_status(status)
        .with_retry_after(retry_after)
}

/// Parses an HTTP `Retry-After` header (integer seconds or RFC 2822 HTTP-date).
pub fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get("retry-after")?.to_str().ok()?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(secs) = raw.parse::<u64>() {
        return Some(Duration::from_secs(secs).clamp(MIN_RETRY_AFTER, MAX_RETRY_AFTER));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(raw) {
        let now = Utc::now();
        let diff = dt.signed_duration_since(now).num_seconds();
        if diff > 0 {
            return Some(Duration::from_secs(diff as u64).clamp(MIN_RETRY_AFTER, MAX_RETRY_AFTER));
        }
    }
    None
}

/// Returns `true` if a response payload looks like an HTML captcha/block page instead of JSON.
pub fn is_html_challenge(raw: &str) -> bool {
    let s = raw.trim_start();
    s.starts_with('<')
}

fn is_transient_status(status: StatusCode) -> bool {
    status.is_server_error() && status != StatusCode::NOT_IMPLEMENTED
}

fn sanitize_error_snippet(body: &str) -> String {
    let collapsed: String = body
        .chars()
        .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
        .collect();
    let trimmed = collapsed.trim();
    if trimmed.chars().count() > 140 {
        let head: String = trimmed.chars().take(140).collect();
        format!("{head}…")
    } else {
        trimmed.to_string()
    }
}

/// Sends a request with at most 1 retry for transient 5xx (excluding 501), connect error, or timeout.
/// Client errors (429, 401, 402, 403, 456, 400...) return immediately as `ServiceError`.
pub async fn send_classified(provider_id: &str, rb: RequestBuilder) -> Result<Response> {
    let started = Instant::now();
    let retry = rb.try_clone();
    let first = rb.send().await;

    let should_retry = match &first {
        Ok(resp) => is_transient_status(resp.status()),
        Err(e) => e.is_connect() || e.is_timeout(),
    };

    let final_res = if should_retry {
        if let Some(rb2) = retry {
            tokio::time::sleep(RETRY_DELAY).await;
            rb2.send().await
        } else {
            first
        }
    } else {
        first
    };

    let latency_ms = started.elapsed().as_millis();
    match final_res {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }
            let retry_after = parse_retry_after(resp.headers());
            let body = resp.text().await.unwrap_or_default();
            let snippet = if is_html_challenge(&body) {
                "HTML response"
            } else {
                ""
            };
            let err_snippet = if snippet.is_empty() {
                sanitize_error_snippet(&body)
            } else {
                snippet.to_string()
            };
            let se = classify_http_status(provider_id, status, retry_after, &err_snippet);
            diag_log::record_event(
                "HTTP",
                &format!(
                    "provider={provider_id} status={} kind={} {}lat={latency_ms}ms",
                    status.as_u16(),
                    se.kind.short_tag(),
                    retry_after
                        .map(|d| format!("retry_after={}s ", d.as_secs()))
                        .unwrap_or_default()
                ),
            );
            Err(anyhow::Error::new(se))
        }
        Err(e) => {
            let se = if e.is_timeout() {
                ServiceError::new(
                    FailureKind::Timeout,
                    provider_id,
                    format!("{provider_id} quá thời gian chờ"),
                )
            } else if e.is_connect() {
                ServiceError::new(
                    FailureKind::Network,
                    provider_id,
                    format!("Không kết nối được tới {provider_id}"),
                )
            } else {
                ServiceError::new(
                    FailureKind::Network,
                    provider_id,
                    format!("Lỗi mạng ({provider_id}): {e}"),
                )
            };
            diag_log::record_event(
                "HTTP",
                &format!(
                    "provider={provider_id} kind={} lat={latency_ms}ms err={}",
                    se.kind.short_tag(),
                    if e.is_timeout() { "timeout" } else { "connect/net" }
                ),
            );
            Err(anyhow::Error::new(se))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn clients_are_reused_without_panic() {
        drop((shared_client(), web_client()));
    }

    #[test]
    fn only_5xx_except_501_is_transient() {
        assert!(is_transient_status(StatusCode::BAD_GATEWAY));
        assert!(is_transient_status(StatusCode::SERVICE_UNAVAILABLE));
        assert!(!is_transient_status(StatusCode::NOT_IMPLEMENTED));
        assert!(!is_transient_status(StatusCode::TOO_MANY_REQUESTS));
        assert!(!is_transient_status(StatusCode::UNAUTHORIZED));
    }

    #[test]
    fn parses_retry_after_seconds_and_clamps() {
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_static("45"));
        assert_eq!(parse_retry_after(&h), Some(Duration::from_secs(45)));

        h.insert("retry-after", HeaderValue::from_static("1"));
        assert_eq!(parse_retry_after(&h), Some(Duration::from_secs(5)));

        h.insert("retry-after", HeaderValue::from_static("9999"));
        assert_eq!(parse_retry_after(&h), Some(Duration::from_secs(300)));

        h.insert("retry-after", HeaderValue::from_static("invalid"));
        assert_eq!(parse_retry_after(&h), None);
    }

    #[test]
    fn parses_retry_after_http_date() {
        let future = (Utc::now() + chrono::Duration::seconds(30))
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_str(&future).unwrap());
        let parsed = parse_retry_after(&h).expect("should parse RFC2822 date");
        assert!(parsed >= Duration::from_secs(15) && parsed <= Duration::from_secs(45));
    }

    #[test]
    fn classifies_429_and_deepl_456() {
        let se429 = classify_http_status(
            "gemini",
            StatusCode::TOO_MANY_REQUESTS,
            Some(Duration::from_secs(30)),
            "",
        );
        assert_eq!(se429.kind, FailureKind::RateLimited);
        assert_eq!(se429.status, Some(429));
        assert!(se429.kind.abort_batch_fallback());
        assert!(se429.message.contains("30s"));

        let se456 = classify_http_status(
            "deepl",
            StatusCode::from_u16(456).unwrap(),
            None,
            "",
        );
        assert_eq!(se456.kind, FailureKind::QuotaExceeded);
    }

    #[test]
    fn detects_html_challenge() {
        assert!(is_html_challenge("  <!DOCTYPE html><html>...</html>"));
        assert!(!is_html_challenge("[\"Привет\"]"));
    }
}
