//! Keyless Yandex Browser Video Translation endpoint extracted from F-Trans.
//!
//! Endpoint: `POST https://browser.translate.yandex.net/api/v1/tr.json/translate?srv=browser_video_translation&lang=vi-{tl}`

use crate::engine::{TranslateRequest, TranslationProvider};
use crate::http::{send_classified, web_client, FailureKind, ServiceError};
use crate::lang;
use crate::{TargetLanguage, Tone};
use anyhow::Result;
use reqwest::Client;
use serde_json::Value;

const DEFAULT_ENDPOINT: &str = "https://browser.translate.yandex.net/api/v1/tr.json/translate";
const MAX_BATCH_ITEMS: usize = 20;

pub struct YandexTranslateProvider {
    client: Client,
    endpoint: String,
}

impl Default for YandexTranslateProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl YandexTranslateProvider {
    pub fn new() -> Self {
        Self {
            client: web_client(),
            endpoint: DEFAULT_ENDPOINT.to_string(),
        }
    }

    #[cfg(test)]
    pub fn with_endpoint(endpoint: String) -> Self {
        Self {
            client: web_client(),
            endpoint,
        }
    }

    async fn translate_chunk(&self, chunk: &[String], target_lang: TargetLanguage) -> Result<Vec<String>> {
        let tl = lang::to_yandex(target_lang);
        let url = format!("{}?srv=browser_video_translation&lang=vi-{tl}", self.endpoint);
        let form: Vec<(&str, &str)> = chunk.iter().map(|t| ("text", t.as_str())).collect();
        let rb = self.client.post(&url).form(&form);
        let body = send_classified("yandex", rb).await?.text().await?;
        parse_yandex_response(&body, chunk.len())
    }
}

fn parse_yandex_response(body: &str, expected_len: usize) -> Result<Vec<String>> {
    let root: Value = serde_json::from_str(body).map_err(|e| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "yandex",
            format!("Phản hồi Yandex không hợp lệ: {e}"),
        ))
    })?;
    let code = root["code"].as_i64().unwrap_or(200);
    if code != 200 {
        let kind = match code {
            429 => FailureKind::RateLimited,
            401 | 403 => FailureKind::AuthOrForbidden,
            402 => FailureKind::QuotaExceeded,
            _ => FailureKind::InvalidResponse,
        };
        return Err(anyhow::Error::new(ServiceError::new(
            kind,
            "yandex",
            format!("Yandex API trả về mã lỗi {code}."),
        )));
    }
    let arr = root["text"].as_array().ok_or_else(|| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "yandex",
            "Yandex không trả về mảng 'text'.",
        ))
    })?;
    if arr.len() != expected_len {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "yandex",
            format!("Yandex trả về {} mục cho {} câu.", arr.len(), expected_len),
        )));
    }
    let mut out = Vec::with_capacity(expected_len);
    for item in arr {
        let s = item.as_str().map(str::trim).unwrap_or("");
        if s.is_empty() {
            return Err(anyhow::Error::new(ServiceError::new(
                FailureKind::InvalidResponse,
                "yandex",
                "Yandex trả về bản dịch rỗng.",
            )));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

#[async_trait::async_trait]
impl TranslationProvider for YandexTranslateProvider {
    fn name(&self) -> &str {
        "Yandex Translate"
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let mut out = self
            .translate_chunk(std::slice::from_ref(&req.text), req.target_lang)
            .await?;
        out.pop().ok_or_else(|| {
            anyhow::Error::new(ServiceError::new(
                FailureKind::InvalidResponse,
                "yandex",
                "Yandex không trả về kết quả.",
            ))
        })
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
        for chunk in texts.chunks(MAX_BATCH_ITEMS) {
            all.extend(self.translate_chunk(chunk, target_lang).await?);
        }
        Ok(all)
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["Yandex Browser Translate".to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_valid_and_api_error_codes() {
        let ok = r#"{"code":200,"lang":"vi-ru","text":["Здравствуйте"]}"#;
        assert_eq!(parse_yandex_response(ok, 1).unwrap(), vec!["Здравствуйте"]);

        let err = parse_yandex_response(r#"{"code":429}"#, 1).unwrap_err();
        let se = err.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(se.kind, FailureKind::RateLimited);
    }

    #[tokio::test]
    async fn posts_form_encoded_batch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("POST /translate?srv=browser_video_translation&lang=vi-en"));
            let body = r#"{"code":200,"lang":"vi-en","text":["Hello","World"]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let provider = YandexTranslateProvider::with_endpoint(format!("http://127.0.0.1:{port}/translate"));
        let out = provider
            .translate_batch(
                &["Xin chào".into(), "Thế giới".into()],
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap();
        assert_eq!(out, vec!["Hello", "World"]);
    }
}
