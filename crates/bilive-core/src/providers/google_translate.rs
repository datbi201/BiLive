use crate::engine::{TranslateRequest, TranslationProvider};
use crate::http::RateLimitedError;
use crate::{TargetLanguage, Tone};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde_json::json;

const FRIENDLY_BUSY_MSG: &str =
    "Máy chủ Google Translate đang bận, xin thử lại sau ít giây hoặc chuyển sang dịch vụ dịch khác.";

const DIRECT_ENDPOINT: &str = "https://translate.google.com/translate_a/single";
const CHROME_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
/// Giữ lô ký tự ở mức an toàn cho URL query của HTTP GET (~1200 ký tự gốc).
const MAX_BATCH_CHARS: usize = 1200;

pub fn map_target_lang_to_google(lang: TargetLanguage) -> &'static str {
    match lang {
        TargetLanguage::English => "en",
        TargetLanguage::Chinese => "zh-CN",
        TargetLanguage::Japanese => "ja",
        TargetLanguage::Korean => "ko",
        TargetLanguage::French => "fr",
        TargetLanguage::Spanish => "es",
        TargetLanguage::German => "de",
        TargetLanguage::Russian => "ru",
        TargetLanguage::Portuguese => "pt",
        TargetLanguage::Thai => "th",
    }
}

enum RequestMode<'a> {
    Direct(&'a str),
    CustomApi(&'a str),
}

pub struct GoogleTranslateProvider {
    client: Client,
    endpoint: String,
}

impl GoogleTranslateProvider {
    pub fn new(endpoint: String) -> Self {
        Self {
            client: crate::http::shared_client(),
            endpoint: endpoint.trim().to_string(),
        }
    }

    fn resolve_mode(&self) -> RequestMode<'_> {
        let ep = self.endpoint.as_str();
        if ep.is_empty() {
            RequestMode::Direct(DIRECT_ENDPOINT)
        } else if ep.contains("translate_a/single") {
            RequestMode::Direct(ep)
        } else {
            RequestMode::CustomApi(ep)
        }
    }

    async fn translate_text(&self, text: &str, target_lang: TargetLanguage) -> Result<String> {
        let tl = map_target_lang_to_google(target_lang);
        match self.resolve_mode() {
            RequestMode::Direct(url) => {
                let rb = self
                    .client
                    .get(url)
                    .header("User-Agent", CHROME_USER_AGENT)
                    .query(&[
                        ("client", "gtx"),
                        ("dt", "t"),
                        ("dj", "1"),
                        ("ie", "UTF-8"),
                        ("oe", "UTF-8"),
                        ("sl", "vi"),
                        ("tl", tl),
                        ("q", text),
                    ]);
                let raw = send_google_request(rb).await?;
                parse_direct_response(&raw)
            }
            RequestMode::CustomApi(url) => {
                let body = json!({
                    "text": text,
                    "source_lang": "vi",
                    "target_lang": tl,
                });
                let rb = self
                    .client
                    .post(url)
                    .header("User-Agent", CHROME_USER_AGENT)
                    .json(&body);
                let raw = send_google_request(rb).await?;
                parse_custom_api_response(&raw)
            }
        }
    }
}

async fn send_google_request(rb: reqwest::RequestBuilder) -> Result<String> {
    match crate::http::send_with_retry(rb).await {
        Ok(resp) => Ok(resp.text().await?),
        Err(err) => {
            let is_busy = err
                .downcast_ref::<reqwest::Error>()
                .and_then(|re| re.status())
                .is_some_and(|st| st == StatusCode::TOO_MANY_REQUESTS || st == StatusCode::FORBIDDEN);
            if is_busy {
                Err(anyhow::Error::new(RateLimitedError(
                    FRIENDLY_BUSY_MSG.to_string(),
                )))
            } else {
                Err(err)
            }
        }
    }
}

fn parse_direct_response(raw: &str) -> Result<String> {
    if raw.trim_start().starts_with('<') {
        return Err(anyhow::Error::new(RateLimitedError(
            FRIENDLY_BUSY_MSG.to_string(),
        )));
    }
    let val: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| anyhow!("Phản hồi Google Translate không hợp lệ: {e}"))?;

    if let Some(sentences) = val.get("sentences").and_then(|v| v.as_array()) {
        let joined: String = sentences
            .iter()
            .filter_map(|s| s.get("trans").and_then(|t| t.as_str()))
            .collect();
        let trimmed = joined.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }

    // Dự phòng nếu mirror trả định dạng mảng lồng cũ (không áp dụng `dj=1`).
    if let Some(outer) = val.as_array().and_then(|a| a.first()).and_then(|v| v.as_array()) {
        let joined: String = outer
            .iter()
            .filter_map(|seg| seg.as_array()?.first()?.as_str())
            .collect();
        let trimmed = joined.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }

    Err(anyhow!("Google Translate không trả về kết quả dịch."))
}

fn parse_custom_api_response(raw: &str) -> Result<String> {
    let val: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| anyhow!("Phản hồi proxy Google Translate không hợp lệ: {e}"))?;
    let data = val
        .get("data")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if data.is_empty() {
        return Err(anyhow!("Proxy Google Translate không trả về trường 'data'."));
    }
    Ok(data.to_string())
}

/// Gom các câu thành từng nhóm, mỗi nhóm không vượt `max_chars` ký tự (tối thiểu 1 câu/nhóm).
fn group_by_chars(texts: &[String], max_chars: usize) -> Vec<&[String]> {
    let mut groups = Vec::new();
    let mut start = 0usize;
    let mut chars = 0usize;
    for (i, t) in texts.iter().enumerate() {
        let len = t.chars().count() + 1;
        if i > start && chars + len > max_chars {
            groups.push(&texts[start..i]);
            start = i;
            chars = 0;
        }
        chars += len;
    }
    if start < texts.len() {
        groups.push(&texts[start..]);
    }
    groups
}

#[async_trait]
impl TranslationProvider for GoogleTranslateProvider {
    fn name(&self) -> &str {
        "Google Translate"
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        self.translate_text(&req.text, req.target_lang).await
    }

    fn supports_batch(&self) -> bool {
        true
    }

    async fn translate_batch(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
        _tone: Tone,
    ) -> Result<Vec<String>> {
        let mut all = Vec::with_capacity(texts.len());
        for group in group_by_chars(texts, MAX_BATCH_CHARS) {
            let out = self.translate_text(&group.join("\n"), target_lang).await?;
            let lines: Vec<String> = out.split('\n').map(|l| l.trim().to_string()).collect();
            if lines.len() != group.len() {
                return Err(anyhow!(
                    "Google Translate trả về {} dòng cho {} câu",
                    lines.len(),
                    group.len()
                ));
            }
            all.extend(lines);
        }
        Ok(all)
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["translate.google.com (Direct)".to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn maps_all_ten_languages_to_google_codes() {
        assert_eq!(map_target_lang_to_google(TargetLanguage::English), "en");
        assert_eq!(map_target_lang_to_google(TargetLanguage::Chinese), "zh-CN");
        assert_eq!(map_target_lang_to_google(TargetLanguage::Japanese), "ja");
        assert_eq!(map_target_lang_to_google(TargetLanguage::Korean), "ko");
        assert_eq!(map_target_lang_to_google(TargetLanguage::French), "fr");
        assert_eq!(map_target_lang_to_google(TargetLanguage::Spanish), "es");
        assert_eq!(map_target_lang_to_google(TargetLanguage::German), "de");
        assert_eq!(map_target_lang_to_google(TargetLanguage::Russian), "ru");
        assert_eq!(map_target_lang_to_google(TargetLanguage::Portuguese), "pt");
        assert_eq!(map_target_lang_to_google(TargetLanguage::Thai), "th");
    }

    #[test]
    fn parses_dj1_sentences_and_legacy_format() {
        let dj1 = r#"{"sentences":[{"trans":"Hello.\n","orig":"Xin chào.\n"},{"trans":"How are you?"}]}"#;
        assert_eq!(parse_direct_response(dj1).unwrap(), "Hello.\nHow are you?");

        let legacy = r#"[[["Hello.", "Xin chào."], ["How are you?", "Bạn khỏe không?"]], null, "vi"]"#;
        assert_eq!(parse_direct_response(legacy).unwrap(), "Hello.How are you?");

        assert!(parse_direct_response(r#"{"sentences":[]}"#).is_err());
    }

    #[test]
    fn parses_custom_api_data_field() {
        let ok = r#"{"code":200,"data":"Hello world"}"#;
        assert_eq!(parse_custom_api_response(ok).unwrap(), "Hello world");
        assert!(parse_custom_api_response(r#"{"data":"   "}"#).is_err());
    }

    #[test]
    fn groups_sentences_under_char_limit() {
        let texts: Vec<String> = ["aaaa", "bbbb", "cccc", "dddd"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let groups = group_by_chars(&texts, 10);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[1].len(), 2);

        let long = vec!["x".repeat(50)];
        assert_eq!(group_by_chars(&long, 10).len(), 1);
    }

    #[tokio::test]
    async fn direct_provider_sends_expected_query_and_parses_batch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            assert!(req.starts_with("GET /translate_a/single?"));
            assert!(req.contains("client=gtx"));
            assert!(req.contains("dt=t"));
            assert!(req.contains("dj=1"));
            assert!(req.contains("sl=vi"));
            assert!(req.contains("tl=en"));
            assert!(req.to_ascii_lowercase().contains("user-agent: mozilla/5.0"));

            let body = r#"{"sentences":[{"trans":"Hello\n"},{"trans":"World"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let provider = GoogleTranslateProvider::new(format!("http://127.0.0.1:{port}/translate_a/single"));
        let out = provider
            .translate_batch(
                &["Xin chào".to_string(), "Thế giới".to_string()],
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap();
        assert_eq!(out, vec!["Hello", "World"]);
    }

    #[tokio::test]
    async fn http_429_returns_friendly_rate_limited_error_without_batch_fallback() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        tokio::spawn(async move {
            loop {
                if let Ok((mut stream, _)) = listener.accept().await {
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let body = "Too Many Requests";
                    let resp = format!(
                        "HTTP/1.1 429 Too Many Requests\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let provider: Arc<dyn TranslationProvider> = Arc::new(GoogleTranslateProvider::new(format!(
            "http://127.0.0.1:{port}/translate_a/single"
        )));
        let mut engine = crate::engine::TranslatorEngine::new();
        let sig = crate::config::ProviderSignature {
            kind: crate::config::ProviderKind::GoogleTranslate,
            model: String::new(),
            endpoint: String::new(),
        };
        let err = engine
            .translate_incremental(
                &provider,
                &sig,
                "Câu một. Câu hai. Câu ba.",
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("đang bận"), "{msg}");
        assert!(!msg.contains("429"), "{msg}");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
