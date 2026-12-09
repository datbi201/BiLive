use crate::engine::{TranslateRequest, TranslationProvider};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::json;

pub struct GeminiProvider {
    client: Client,
    api_key: String,
    model: String,
}

impl GeminiProvider {
    pub fn new(api_key: String, model: String) -> Self {
        Self {
            client: Client::new(),
            api_key,
            model,
        }
    }
}

#[async_trait]
impl TranslationProvider for GeminiProvider {
    fn name(&self) -> &str {
        "Gemini (BYOK)"
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập Gemini API Key trong Cài đặt lõi dịch."));
        }
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
            self.model, self.api_key.trim()
        );
        let prompt = format!(
            "Translate the following Vietnamese text into {} using a {}. Return ONLY the translated text with no quotes or explanations:\n\n{}",
            req.target_lang.prompt_name(),
            req.tone.prompt_instruction(),
            req.text
        );
        let body = json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": { "temperature": 0.2 }
        });
        let resp: serde_json::Value = self
            .client
            .post(url)
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let text = resp["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi Gemini không hợp lệ"))?;
        Ok(text.trim().to_string())
    }
}
