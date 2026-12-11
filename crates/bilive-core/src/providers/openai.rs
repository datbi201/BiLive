use crate::engine::{TranslateRequest, TranslationProvider};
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
            client: crate::http::shared_client(),
            api_key,
            model,
            endpoint,
        }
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

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập API Key trong Cài đặt lõi dịch."));
        }
        let system = format!(
            "You are a professional translator. Translate Vietnamese to {} using a {}. Return ONLY the translated text.",
            req.target_lang.prompt_name(),
            req.tone.prompt_instruction()
        );
        let body = json!({
            "model": self.model,
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": req.text }
            ]
        });
        let chat_url = derive_chat_endpoint(&self.endpoint);
        let rb = self
            .client
            .post(chat_url)
            .bearer_auth(self.api_key.trim())
            .json(&body);
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;

        let text = resp["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi OpenAI không hợp lệ"))?;
        Ok(text.trim().to_string())
    }

    fn supports_rewrite(&self) -> bool {
        true
    }

    async fn rewrite_vietnamese(&self, text: &str, tone: crate::Tone) -> Result<String> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập API Key trong Cài đặt lõi dịch."));
        }
        let prompt = crate::engine::build_vietnamese_rewrite_prompt(text, tone);
        let body = json!({
            "model": self.model,
            "temperature": 0.3,
            "messages": [
                {
                    "role": "system",
                    "content": "You are a Vietnamese language editor. Return ONLY the rewritten Vietnamese text."
                },
                { "role": "user", "content": prompt }
            ]
        });
        let chat_url = derive_chat_endpoint(&self.endpoint);
        let rb = self
            .client
            .post(chat_url)
            .bearer_auth(self.api_key.trim())
            .json(&body);
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;
        let out = resp["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi OpenAI không hợp lệ"))?;
        Ok(out.trim().to_string())
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập API Key để kiểm tra mô hình."));
        }
        let url = derive_models_endpoint(&self.endpoint);
        let rb = self.client.get(url).bearer_auth(self.api_key.trim());
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;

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
}
