//! OpenAI / OpenAI-compatible BYOK provider with JSON-array batching and `<think>` stripping.

use crate::engine::{TranslateRequest, TranslationProvider};
use crate::http::{send_classified, shared_client, FailureKind, ServiceError};
use crate::providers::llm_batch::{
    build_batch_system_prompt, parse_batch_json_array, strip_think_and_fences,
};
use crate::{TargetLanguage, Tone};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::json;

pub struct OpenAiProvider {
    client: Client,
    api_key: String,
    model: String,
    endpoint: String,
}

impl OpenAiProvider {
    pub fn new(api_key: String, model: String, endpoint: String) -> Self {
        Self {
            client: shared_client(),
            api_key,
            model,
            endpoint,
        }
    }

    fn require_key(&self) -> Result<&str> {
        let key = self.api_key.trim();
        if key.is_empty() {
            return Err(anyhow::Error::new(ServiceError::new(
                FailureKind::MissingCredentials,
                "openai",
                "Chưa nhập API Key OpenAI/Compatible trong Cài đặt động cơ dịch.",
            )));
        }
        Ok(key)
    }

    async fn chat_completion(&self, system: &str, user: &str, temperature: f32) -> Result<String> {
        let key = self.require_key()?;
        let body = json!({
            "model": self.model,
            "temperature": temperature,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user }
            ]
        });
        let chat_url = derive_chat_endpoint(&self.endpoint);
        let rb = self.client.post(chat_url).bearer_auth(key).json(&body);
        let resp: serde_json::Value = send_classified("openai", rb).await?.json().await?;
        let text = resp["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| {
                anyhow::Error::new(ServiceError::new(
                    FailureKind::InvalidResponse,
                    "openai",
                    "Phản hồi OpenAI không hợp lệ.",
                ))
            })?;
        Ok(strip_think_and_fences(text))
    }
}

/// Normalizes a user-supplied base URL (e.g. `https://integrate.api.nvidia.com/v1`)
/// or full chat endpoint into `/chat/completions`.
pub fn derive_chat_endpoint(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.openai.com/v1/chat/completions".to_string();
    }
    if trimmed.ends_with("/chat/completions") {
        return trimmed.to_string();
    }
    if let Some(prefix) = trimmed.strip_suffix("/models") {
        return format!("{prefix}/chat/completions");
    }
    format!("{trimmed}/chat/completions")
}

pub fn derive_models_endpoint(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.openai.com/v1/models".to_string();
    }
    if let Some(prefix) = trimmed.strip_suffix("/chat/completions") {
        return format!("{prefix}/models");
    }
    if trimmed.ends_with("/models") {
        return trimmed.to_string();
    }
    format!("{trimmed}/models")
}

pub fn parse_openai_models(resp: &serde_json::Value) -> Vec<String> {
    let mut models = Vec::new();
    if let Some(arr) = resp["data"].as_array() {
        for item in arr {
            if let Some(id) = item["id"].as_str() {
                let s = id.trim();
                if !s.is_empty() {
                    models.push(s.to_string());
                }
            }
        }
    }
    models.sort();
    models.dedup();
    models
}

#[async_trait]
impl TranslationProvider for OpenAiProvider {
    fn name(&self) -> &str {
        "OpenAI / Compatible (BYOK)"
    }

    fn max_concurrency(&self) -> usize {
        1
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let system = format!(
            "You are a professional translator. Translate Vietnamese to {} using a {}. Return ONLY the translated text.",
            req.target_lang.prompt_name(),
            req.tone.prompt_instruction()
        );
        self.chat_completion(&system, &req.text, 0.2).await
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
        let raw = self.chat_completion(&system, &payload, 0.1).await?;
        parse_batch_json_array(&raw, texts.len())
    }

    fn supports_rewrite(&self) -> bool {
        true
    }

    async fn rewrite_vietnamese(&self, text: &str, tone: Tone) -> Result<String> {
        let prompt = crate::engine::build_vietnamese_rewrite_prompt(text, tone);
        self.chat_completion(
            "You are a Vietnamese language editor. Return ONLY the rewritten Vietnamese text.",
            &prompt,
            0.3,
        )
        .await
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        let key = self.require_key()?;
        let url = derive_models_endpoint(&self.endpoint);
        let rb = self.client.get(url).bearer_auth(key);
        let resp: serde_json::Value = send_classified("openai", rb).await?.json().await?;
        let models = parse_openai_models(&resp);
        if models.is_empty() {
            return Err(anyhow!("API không trả về danh sách mô hình nào."));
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
    fn derives_chat_and_models_urls_from_base_or_full_endpoint() {
        assert_eq!(
            derive_chat_endpoint("https://integrate.api.nvidia.com/v1"),
            "https://integrate.api.nvidia.com/v1/chat/completions"
        );
        assert_eq!(
            derive_chat_endpoint("https://integrate.api.nvidia.com/v1/chat/completions"),
            "https://integrate.api.nvidia.com/v1/chat/completions"
        );
        assert_eq!(
            derive_models_endpoint("https://integrate.api.nvidia.com/v1"),
            "https://integrate.api.nvidia.com/v1/models"
        );
        assert_eq!(
            derive_models_endpoint("https://api.openai.com/v1/chat/completions"),
            "https://api.openai.com/v1/models"
        );
    }

    #[test]
    fn parses_openai_models_sorted() {
        let payload = json!({
            "data": [
                { "id": "gpt-4o-mini" },
                { "id": "gpt-4.1-mini" },
                { "id": "gpt-4o-mini" }
            ]
        });
        assert_eq!(
            parse_openai_models(&payload),
            vec!["gpt-4.1-mini", "gpt-4o-mini"]
        );
    }

    #[tokio::test]
    async fn batches_and_strips_think_tags() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let _ = stream.read(&mut buf).await.unwrap();
            let body = json!({
                "choices": [{
                    "message": { "content": "<think>ok</think>\n[\"One\", \"Two\"]" }
                }]
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let provider = OpenAiProvider::new(
            "sk-fake".into(),
            "nvidia/test".into(),
            format!("http://127.0.0.1:{port}/v1"),
        );
        let out = provider
            .translate_batch(
                &["Một".into(), "Hai".into()],
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap();
        assert_eq!(out, vec!["One", "Two"]);
    }
}
