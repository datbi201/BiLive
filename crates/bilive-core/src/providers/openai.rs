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
            client: Client::new(),
            api_key,
            model,
            endpoint,
        }
    }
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
        let resp: serde_json::Value = self
            .client
            .post(&self.endpoint)
            .bearer_auth(self.api_key.trim())
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let text = resp["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi OpenAI không hợp lệ"))?;
        Ok(text.trim().to_string())
    }
}
