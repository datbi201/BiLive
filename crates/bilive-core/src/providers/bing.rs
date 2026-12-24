//! Keyless Bing Translator provider using scraped page session tokens and cookies.
//!
//! Adapted from OverTrans-Gemini. Automatically refreshes cached token once on HTTP 401 or error object.

use crate::engine::{TranslateRequest, TranslationProvider};
use crate::http::{send_classified, web_client, FailureKind, ServiceError};
use crate::lang;
use anyhow::Result;
use regex::Regex;
use reqwest::Client;
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use uuid::Uuid;

const DEFAULT_HOST: &str = "https://www.bing.com";

#[derive(Clone)]
struct BingCredentials {
    key: String,
    token: String,
    ig: String,
    iid: String,
    expires: Instant,
}

static BING_SESSION: LazyLock<Mutex<Option<BingCredentials>>> = LazyLock::new(|| Mutex::new(None));
static BING_SEQ: AtomicU64 = AtomicU64::new(1);

static ABUSE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"params_AbusePreventionHelper\s*=\s*\[\s*(\d+)\s*,\s*"([^"]+)"\s*,\s*(\d+)\s*\]"#)
        .unwrap()
});
static IG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"IG:"([0-9A-Fa-f]+)""#).unwrap());
static IID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"data-iid="(translator\.\d+)""#).unwrap());

pub struct BingTranslateProvider {
    client: Client,
    host: String,
    use_global_cache: bool,
    local_session: Mutex<Option<BingCredentials>>,
}

impl Default for BingTranslateProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl BingTranslateProvider {
    pub fn new() -> Self {
        Self {
            client: web_client(),
            host: DEFAULT_HOST.to_string(),
            use_global_cache: true,
            local_session: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub fn with_host(host: String) -> Self {
        Self {
            client: web_client(),
            host: host.trim_end_matches('/').to_string(),
            use_global_cache: false,
            local_session: Mutex::new(None),
        }
    }

    async fn clear_credentials(&self) {
        if self.use_global_cache {
            *BING_SESSION.lock().await = None;
        } else {
            *self.local_session.lock().await = None;
        }
    }

    async fn get_credentials(&self, force_refresh: bool) -> Result<BingCredentials> {
        let slot = if self.use_global_cache {
            &*BING_SESSION
        } else {
            &self.local_session
        };
        let mut guard = slot.lock().await;
        if !force_refresh {
            if let Some(ref creds) = *guard {
                if creds.expires > Instant::now() {
                    return Ok(creds.clone());
                }
            }
        }

        let rb = self.client.get(format!("{}/translator", self.host));
        let page = send_classified("bing", rb).await?.text().await?;
        let creds = parse_bing_credentials(&page)?;
        *guard = Some(creds.clone());
        Ok(creds)
    }

    async fn translate_once(
        &self,
        creds: &BingCredentials,
        text: &str,
        to: &str,
    ) -> Result<String> {
        let seq = BING_SEQ.fetch_add(1, Ordering::Relaxed);
        let url = format!(
            "{}/ttranslatev3?isVertical=1&IG={}&IID={}.{seq}",
            self.host, creds.ig, creds.iid
        );
        let rb = self.client.post(&url).form(&[
            ("fromLang", "vi"),
            ("to", to),
            ("text", text),
            ("token", creds.token.as_str()),
            ("key", creds.key.as_str()),
        ]);
        let body = send_classified("bing", rb).await?.text().await?;
        parse_bing_translation(&body)
    }
}

fn parse_bing_credentials(page: &str) -> Result<BingCredentials> {
    let caps = ABUSE_RE.captures(page).ok_or_else(|| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "bing",
            "Không lấy được token từ trang Bing Translator.",
        ))
    })?;
    let key = caps[1].to_string();
    let token = caps[2].to_string();
    let ms = caps[3].parse::<u64>().unwrap_or(600_000);
    let lifetime = Duration::from_millis(ms);
    let margin = (lifetime / 2).min(Duration::from_secs(300));
    let ig = IG_RE
        .captures(page)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| Uuid::new_v4().simple().to_string().to_uppercase());
    let iid = IID_RE
        .captures(page)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| "translator.5024".to_string());

    Ok(BingCredentials {
        key,
        token,
        ig,
        iid,
        expires: Instant::now() + lifetime.saturating_sub(margin),
    })
}

fn parse_bing_translation(body: &str) -> Result<String> {
    let root: Value = serde_json::from_str(body).map_err(|e| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "bing",
            format!("Phản hồi Bing Translator không hợp lệ: {e}"),
        ))
    })?;
    if root.is_object() {
        let code = root["statusCode"].as_i64().unwrap_or(0);
        let kind = if code == 429 {
            FailureKind::RateLimited
        } else if code == 401 || code == 403 {
            FailureKind::AuthOrForbidden
        } else {
            FailureKind::InvalidResponse
        };
        return Err(anyhow::Error::new(ServiceError::new(
            kind,
            "bing",
            format!("Bing Translator từ chối yêu cầu (code {code})."),
        )));
    }
    let translated = root[0]["translations"][0]["text"]
        .as_str()
        .map(str::trim)
        .unwrap_or("");
    if translated.is_empty() {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "bing",
            "Bing Translator trả về bản dịch rỗng.",
        )));
    }
    Ok(translated.to_string())
}

#[async_trait::async_trait]
impl TranslationProvider for BingTranslateProvider {
    fn name(&self) -> &str {
        "Bing Translator"
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let to = lang::to_microsoft(req.target_lang);
        let creds = self.get_credentials(false).await?;
        match self.translate_once(&creds, &req.text, to).await {
            Ok(out) => Ok(out),
            Err(err) => {
                let should_refresh = err
                    .downcast_ref::<ServiceError>()
                    .is_some_and(|se| {
                        se.kind != FailureKind::RateLimited
                            && (se.status == Some(401)
                                || (se.kind == FailureKind::AuthOrForbidden && se.status != Some(403))
                                || se.message.contains("từ chối yêu cầu"))
                    });
                if should_refresh {
                    self.clear_credentials().await;
                    let fresh = self.get_credentials(true).await?;
                    self.translate_once(&fresh, &req.text, to).await
                } else {
                    Err(err)
                }
            }
        }
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["Bing Translator (Web)".to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TargetLanguage, Tone};
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_bing_page_tokens_and_translation() {
        let html = r#"<div data-iid="translator.5030"></div><script>IG:"ABCDEF1234";var params_AbusePreventionHelper = [123456,"tok_abc",3600000];</script>"#;
        let creds = parse_bing_credentials(html).unwrap();
        assert_eq!(creds.key, "123456");
        assert_eq!(creds.token, "tok_abc");
        assert_eq!(creds.ig, "ABCDEF1234");
        assert_eq!(creds.iid, "translator.5030");

        let ok = r#"[{"translations":[{"text":"Hello","to":"en"}]}]"#;
        assert_eq!(parse_bing_translation(ok).unwrap(), "Hello");
        assert!(parse_bing_translation(r#"{"statusCode":429}"#).is_err());
    }

    #[tokio::test]
    async fn refreshes_token_once_on_401() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let page_hits = Arc::new(AtomicUsize::new(0));
        let page_hits_srv = page_hits.clone();
        let tx_hits = Arc::new(AtomicUsize::new(0));
        let tx_hits_srv = tx_hits.clone();

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /translator") {
                    let hit = page_hits_srv.fetch_add(1, Ordering::SeqCst);
                    let body = format!(
                        r#"<div data-iid="translator.5024"></div><script>IG:"AA11";var params_AbusePreventionHelper = [{hit},"tok{hit}",600000];</script>"#
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                } else {
                    let hit = tx_hits_srv.fetch_add(1, Ordering::SeqCst);
                    if hit == 0 {
                        let resp = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else {
                        let body = r#"[{"translations":[{"text":"Hello"}]}]"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    }
                }
            }
        });

        let provider = BingTranslateProvider::with_host(format!("http://127.0.0.1:{port}"));
        let out = provider
            .translate(&TranslateRequest {
                text: "Xin chào".into(),
                target_lang: TargetLanguage::English,
                tone: Tone::Casual,
            })
            .await
            .unwrap();
        assert_eq!(out, "Hello");
        assert_eq!(page_hits.load(Ordering::SeqCst), 2);
        assert_eq!(tx_hits.load(Ordering::SeqCst), 2);
    }
}
