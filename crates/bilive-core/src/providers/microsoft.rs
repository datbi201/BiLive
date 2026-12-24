//! Keyless Microsoft Translator provider using HMAC-SHA256 `X-MT-Signature`.
//!
//! Adapted from OverTrans-Gemini and F-Trans. Supports batching up to 25 items and 950 chars.

use crate::engine::{TranslateRequest, TranslationProvider};
use crate::http::{send_classified, web_client, FailureKind, ServiceError};
use crate::lang;
use crate::{TargetLanguage, Tone};
use anyhow::Result;
use base64::Engine;
use chrono::Utc;
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde_json::{json, Value};
use sha2::Sha256;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

const HOST: &str = "api.cognitive.microsofttranslator.com";
const MAX_BATCH_ITEMS: usize = 25;
const MAX_BATCH_CHARS: usize = 950;

const PRIVATE_KEY: [u8; 64] = [
    0xa2, 0x29, 0x3a, 0x3d, 0xd0, 0xdd, 0x32, 0x73, 0x97, 0x7a, 0x64, 0xdb, 0xc2, 0xf3, 0x27, 0xf5,
    0xd7, 0xbf, 0x87, 0xd9, 0x45, 0x9d, 0xf0, 0x5a, 0x09, 0x66, 0xc6, 0x30, 0xc6, 0x6a, 0xaa, 0x84,
    0x9a, 0x41, 0xaa, 0x94, 0x3a, 0xa8, 0xd5, 0x1a, 0x6e, 0x4d, 0xaa, 0xc9, 0xa3, 0x70, 0x12, 0x35,
    0xc7, 0xeb, 0x12, 0xf6, 0xe8, 0x23, 0x07, 0x9e, 0x47, 0x10, 0x95, 0x91, 0x88, 0x55, 0xd8, 0x17,
];

pub struct MicrosoftTranslateProvider {
    client: Client,
    base_url: String,
    sign_host: String,
}

impl Default for MicrosoftTranslateProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MicrosoftTranslateProvider {
    pub fn new() -> Self {
        Self {
            client: web_client(),
            base_url: format!("https://{HOST}"),
            sign_host: HOST.to_string(),
        }
    }

    #[cfg(test)]
    pub fn with_base_url(base_url: String, sign_host: String) -> Self {
        Self {
            client: web_client(),
            base_url: base_url.trim_end_matches('/').to_string(),
            sign_host,
        }
    }

    async fn translate_chunk(&self, chunk: &[String], target_lang: TargetLanguage) -> Result<Vec<String>> {
        let to = lang::to_microsoft(target_lang);
        let url_no_scheme = format!("{}/translate?api-version=3.0&to={to}&from=vi", self.sign_host);
        let full_url = format!("{}/translate?api-version=3.0&to={to}&from=vi", self.base_url);
        let sig = sign_request(&url_no_scheme);
        let payload: Vec<Value> = chunk.iter().map(|t| json!({ "Text": t })).collect();

        let rb = self
            .client
            .post(&full_url)
            .header("X-MT-Signature", sig)
            .json(&payload);
        let body = send_classified("microsoft", rb).await?.text().await?;
        parse_microsoft_response(&body, chunk.len())
    }
}

fn sign_request(url_no_scheme: &str) -> String {
    let guid = Uuid::new_v4().simple().to_string();
    let date = Utc::now().format("%a, %d %b %Y %H:%M:%SGMT").to_string();
    let msg = format!(
        "MSTranslatorAndroidApp{}{}{}",
        urlencoding::encode(url_no_scheme),
        date,
        guid
    )
    .to_lowercase();

    let mut mac = HmacSha256::new_from_slice(&PRIVATE_KEY).expect("HMAC key is 64 bytes");
    mac.update(msg.as_bytes());
    let hash = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    format!("MSTranslatorAndroidApp::{hash}::{date}::{guid}")
}

fn parse_microsoft_response(body: &str, expected_len: usize) -> Result<Vec<String>> {
    let root: Value = serde_json::from_str(body).map_err(|e| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "microsoft",
            format!("Phản hồi Microsoft Translator không hợp lệ: {e}"),
        ))
    })?;
    let arr = root.as_array().ok_or_else(|| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "microsoft",
            "Microsoft Translator không trả về mảng JSON.",
        ))
    })?;
    if arr.len() != expected_len {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "microsoft",
            format!("Microsoft Translator trả về {} mục cho {} câu.", arr.len(), expected_len),
        )));
    }
    let mut out = Vec::with_capacity(expected_len);
    for item in arr {
        let text = item["translations"][0]["text"]
            .as_str()
            .map(str::trim)
            .unwrap_or("");
        if text.is_empty() {
            return Err(anyhow::Error::new(ServiceError::new(
                FailureKind::InvalidResponse,
                "microsoft",
                "Microsoft Translator trả về bản dịch rỗng.",
            )));
        }
        out.push(text.to_string());
    }
    Ok(out)
}

fn group_batches(texts: &[String]) -> Vec<&[String]> {
    let mut groups = Vec::new();
    let mut start = 0usize;
    let mut char_sum = 0usize;
    for (i, t) in texts.iter().enumerate() {
        let len = t.chars().count();
        if i > start && (i - start >= MAX_BATCH_ITEMS || char_sum + len > MAX_BATCH_CHARS) {
            groups.push(&texts[start..i]);
            start = i;
            char_sum = 0;
        }
        char_sum += len;
    }
    if start < texts.len() {
        groups.push(&texts[start..]);
    }
    groups
}

#[async_trait::async_trait]
impl TranslationProvider for MicrosoftTranslateProvider {
    fn name(&self) -> &str {
        "Microsoft Translator"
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
                "microsoft",
                "Microsoft Translator không trả về kết quả.",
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
        for group in group_batches(texts) {
            all.extend(self.translate_chunk(group, target_lang).await?);
        }
        Ok(all)
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["Microsoft Translator v3.0".to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn signature_has_expected_prefix_and_segments() {
        let sig = sign_request("api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=en&from=vi");
        let parts: Vec<&str> = sig.split("::").collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], "MSTranslatorAndroidApp");
        assert!(!parts[1].is_empty());
        assert!(parts[2].ends_with("GMT"));
        assert_eq!(parts[3].len(), 32);
    }

    #[test]
    fn parses_valid_and_rejects_mismatched_response() {
        let ok = r#"[{"translations":[{"text":"Hello"}]},{"translations":[{"text":"World"}]}]"#;
        assert_eq!(parse_microsoft_response(ok, 2).unwrap(), vec!["Hello", "World"]);
        assert!(parse_microsoft_response(ok, 3).is_err());
        assert!(parse_microsoft_response("{}", 1).is_err());
    }

    #[tokio::test]
    async fn sends_signature_header_and_parses_batch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.contains("POST /translate?api-version=3.0&to=ru&from=vi"));
            assert!(req.to_ascii_lowercase().contains("x-mt-signature: mstranslatorandroidapp::"));
            let body = r#"[{"translations":[{"text":"Привет"}]},{"translations":[{"text":"Мир"}]}]"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let provider = MicrosoftTranslateProvider::with_base_url(
            format!("http://127.0.0.1:{port}"),
            "api.cognitive.microsofttranslator.com".to_string(),
        );
        let out = provider
            .translate_batch(
                &["Xin chào".into(), "Thế giới".into()],
                TargetLanguage::Russian,
                Tone::Casual,
            )
            .await
            .unwrap();
        assert_eq!(out, vec!["Привет", "Мир"]);
    }
}
