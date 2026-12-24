//! Google Gemini BYOK provider with JSON-array batch translation and `ServiceError` classification.

use crate::engine::{TranslateRequest, TranslationProvider};
use crate::http::{send_classified, shared_client, FailureKind, ServiceError};
use crate::providers::llm_batch::{build_batch_system_prompt, parse_batch_json_array};
use crate::{TargetLanguage, Tone};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::json;

pub struct GeminiProvider {
    client: Client,
    api_key: String,
    model: String,
    endpoint: String,
}

impl GeminiProvider {
    pub fn new(api_key: String, model: String, endpoint: String) -> Self {
        let ep = if endpoint.trim().is_empty() {
            "https://generativelanguage.googleapis.com/v1beta".to_string()
        } else {
            endpoint.trim_end_matches('/').to_string()
        };
        Self {
            client: shared_client(),
            api_key,
            model,
            endpoint: ep,
        }
    }

    fn require_key(&self) -> Result<&str> {
        let key = self.api_key.trim();
        if key.is_empty() {
            return Err(anyhow::Error::new(ServiceError::new(
                FailureKind::MissingCredentials,
                "gemini",
                "Chưa nhập Gemini API Key trong Cài đặt động cơ dịch.",
            )));
        }
        Ok(key)
    }

    async fn send_generate(
        &self,
        url: &str,
        prompt: &str,
        system_instruction: Option<&str>,
        disable_thinking: bool,
    ) -> Result<serde_json::Value> {
        let key = self.require_key()?;
        let mut generation = json!({ "temperature": 0.2 });
        if disable_thinking {
            generation["thinkingConfig"] = json!({ "thinkingBudget": 0 });
        }
        let mut body = json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": generation
        });
        if let Some(sys) = system_instruction {
            body["systemInstruction"] = json!({ "parts": [{ "text": sys }] });
        }
        let rb = self
            .client
            .post(url)
            .header("x-goog-api-key", key)
            .json(&body);
        let resp = send_classified("gemini", rb).await?;
        Ok(resp.json().await?)
    }

    async fn generate_text(&self, prompt: &str, system: Option<&str>) -> Result<String> {
        self.require_key()?;
        let url = format!("{}/models/{}:generateContent", self.endpoint, self.model);
        let disable_thinking = supports_zero_thinking_budget(&self.model);
        let mut resp = self
            .send_generate(&url, prompt, system, disable_thinking)
            .await;
        if disable_thinking && is_bad_request(&resp) {
            resp = self.send_generate(&url, prompt, system, false).await;
        }
        let resp = resp?;
        let text = resp["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| {
                anyhow::Error::new(ServiceError::new(
                    FailureKind::InvalidResponse,
                    "gemini",
                    "Phản hồi Gemini không hợp lệ.",
                ))
            })?;
        Ok(text.trim().to_string())
    }
}

/// Only `gemini-2.5-flash*` supports `thinkingBudget = 0` (2.5 Pro requires > 0).
fn supports_zero_thinking_budget(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.starts_with("gemini-2.5-flash")
}

fn is_bad_request(res: &Result<serde_json::Value>) -> bool {
    match res {
        Err(e) => e
            .downcast_ref::<ServiceError>()
            .is_some_and(|se| se.kind == FailureKind::BadRequest),
        Ok(_) => false,
    }
}

pub fn parse_gemini_models(resp: &serde_json::Value) -> Vec<String> {
    let mut models = Vec::new();
    if let Some(arr) = resp["models"].as_array() {
        for item in arr {
            let supports_generate = item["supportedGenerationMethods"]
                .as_array()
                .map(|methods| {
                    methods
                        .iter()
                        .any(|m| m.as_str() == Some("generateContent"))
                })
                .unwrap_or(true);
            if !supports_generate {
                continue;
            }
            if let Some(raw_name) = item["name"].as_str() {
                let id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
                if !id.is_empty() {
                    models.push(id.to_string());
                }
            }
        }
    }
    models.sort();
    models.dedup();
    models
}

#[async_trait]
impl TranslationProvider for GeminiProvider {
    fn name(&self) -> &str {
        "Gemini (BYOK)"
    }

    fn max_concurrency(&self) -> usize {
        // Free-tier Gemini enforces strict RPM/RPS; avoid burst fan-out.
        1
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let prompt = format!(
            "Translate the following Vietnamese text into {} using a {}. Return ONLY the translated text with no quotes or explanations:\n\n{}",
            req.target_lang.prompt_name(),
            req.tone.prompt_instruction(),
            req.text
        );
        self.generate_text(&prompt, None).await
    }

    fn supports_batch(&self) -> bool {
        true
    }

    async fn translate_batch(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
        tone: Tone,
    ) -> Result<Vec<String>> {
        let system = build_batch_system_prompt(target_lang, tone);
        let payload = serde_json::to_string(texts)?;
        let raw = self.generate_text(&payload, Some(&system)).await?;
        parse_batch_json_array(&raw, texts.len())
    }

    fn supports_rewrite(&self) -> bool {
        true
    }

    async fn rewrite_vietnamese(&self, text: &str, tone: Tone) -> Result<String> {
        let prompt = crate::engine::build_vietnamese_rewrite_prompt(text, tone);
        self.generate_text(&prompt, None).await
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        let key = self.require_key()?;
        let url = format!("{}/models?pageSize=100", self.endpoint);
        let rb = self.client.get(url).header("x-goog-api-key", key);
        let resp: serde_json::Value = send_classified("gemini", rb).await?.json().await?;
        let models = parse_gemini_models(&resp);
        if models.is_empty() {
            return Err(anyhow!("Không tìm thấy mô hình Gemini hỗ trợ generateContent."));
        }
        Ok(models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn zero_thinking_budget_only_for_25_flash() {
        assert!(supports_zero_thinking_budget("gemini-2.5-flash"));
        assert!(supports_zero_thinking_budget("gemini-2.5-flash-lite"));
        assert!(!supports_zero_thinking_budget("gemini-2.5-pro"));
        assert!(!supports_zero_thinking_budget("gemini-1.5-flash"));
    }

    #[test]
    fn parses_and_filters_gemini_models() {
        let payload = json!({
            "models": [
                {
                    "name": "models/gemini-2.5-flash",
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/text-embedding-004",
                    "supportedGenerationMethods": ["embedContent"]
                },
                {
                    "name": "models/gemini-2.5-pro",
                    "supportedGenerationMethods": ["generateContent"]
                }
            ]
        });
        let list = parse_gemini_models(&payload);
        assert_eq!(list, vec!["gemini-2.5-flash", "gemini-2.5-pro"]);
    }

    #[tokio::test]
    async fn batches_multiple_segments_into_one_gemini_call() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.contains("systemInstruction"));
            let body = json!({
                "candidates": [{
                    "content": { "parts": [{ "text": "```json\n[\"Hello.\", \"Thanks.\"]\n```" }] }
                }]
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let provider = GeminiProvider::new(
            "AIzaFake".into(),
            "gemini-2.5-flash".into(),
            format!("http://127.0.0.1:{port}"),
        );
        assert_eq!(provider.max_concurrency(), 1);
        assert!(provider.supports_batch());
        let out = provider
            .translate_batch(
                &["Xin chào.".into(), "Cảm ơn.".into()],
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap();
        assert_eq!(out, vec!["Hello.", "Thanks."]);
    }
}
