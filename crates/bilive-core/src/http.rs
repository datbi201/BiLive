//! HTTP client dùng chung cho mọi provider.
//!
//! Trước đây mỗi lần dịch `build_provider` tạo một `reqwest::Client` mới (mở lại TCP + TLS,
//! không tái sử dụng kết nối) và không có timeout nào: một request treo sẽ giữ khóa engine mãi.
//! Ở đây có 1 client duy nhất (connection pool, keep-alive) cùng timeout và 1 lần thử lại
//! cho lỗi tạm thời.

use anyhow::Result;
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use std::fmt;
use std::sync::OnceLock;
use std::time::Duration;

/// Lỗi báo hiệu máy chủ dịch đang tạm giới hạn tần suất hoặc quá tải (ví dụ HTTP 429),
/// để engine dừng ngay thay vì gửi thêm yêu cầu dự phòng.
#[derive(Debug)]
pub struct RateLimitedError(pub String);

impl fmt::Display for RateLimitedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RateLimitedError {}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Timeout mặc định cho một request dịch (Ollama chạy CPU có thể ghi đè bằng `.timeout()`).
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const RETRY_DELAY: Duration = Duration::from_millis(250);

static SHARED: OnceLock<Client> = OnceLock::new();

/// Trả về client dùng chung (clone rẻ: bên trong là `Arc`).
pub fn shared_client() -> Client {
    SHARED
        .get_or_init(|| {
            Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(DEFAULT_REQUEST_TIMEOUT)
                .pool_idle_timeout(Duration::from_secs(90))
                .pool_max_idle_per_host(4)
                .tcp_keepalive(Duration::from_secs(30))
                .build()
                .unwrap_or_else(|_| Client::new())
        })
        .clone()
}

fn is_transient_status(status: StatusCode) -> bool {
    status.is_server_error() && status != StatusCode::NOT_IMPLEMENTED
}

/// Gửi request; nếu lỗi kết nối/timeout hoặc 5xx thì thử lại đúng 1 lần.
/// Lỗi 4xx (sai key, hết quota, 429...) trả về ngay, không thử lại.
pub async fn send_with_retry(rb: RequestBuilder) -> Result<Response> {
    let retry = rb.try_clone();
    let first = rb.send().await;
    let should_retry = match &first {
        Ok(resp) => is_transient_status(resp.status()),
        Err(e) => e.is_connect() || e.is_timeout(),
    };
    if should_retry {
        if let Some(rb2) = retry {
            tokio::time::sleep(RETRY_DELAY).await;
            if let Ok(resp) = rb2.send().await {
                return Ok(resp.error_for_status()?);
            }
        }
    }
    Ok(first?.error_for_status()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_client_is_reused() {
        let a = shared_client();
        let b = shared_client();
        // Cả hai clone cùng trỏ tới một pool: chỉ kiểm tra không panic và gọi lặp được.
        drop((a, b));
    }

    #[test]
    fn only_5xx_except_501_is_transient() {
        assert!(is_transient_status(StatusCode::BAD_GATEWAY));
        assert!(is_transient_status(StatusCode::SERVICE_UNAVAILABLE));
        assert!(!is_transient_status(StatusCode::NOT_IMPLEMENTED));
        assert!(!is_transient_status(StatusCode::TOO_MANY_REQUESTS));
        assert!(!is_transient_status(StatusCode::UNAUTHORIZED));
    }
}
