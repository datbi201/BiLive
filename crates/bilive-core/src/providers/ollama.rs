use crate::engine::{TranslateRequest, TranslationProvider};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::json;

pub struct OllamaProvider {
    client: Client,
    endpoint: String,
    model: String,
}

impl OllamaProvider {
    pub fn new(endpoint: String, model: String) -> Self {
        Self {
            client: Client::new(),
            endpoint: endpoint.trim_end_matches('/').to_string(),
            model,
        }
    }
}

#[async_trait]
impl TranslationProvider for OllamaProvider {
    fn name(&self) -> &str {
        "Ollama (Local Offline)"
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let url = format!("{}/api/chat", self.endpoint);
        let system = format!(
            "Translate Vietnamese to {} using a {}. Output ONLY the translated text without explanation.",
            req.target_lang.prompt_name(),
            req.tone.prompt_instruction()
        );
        let body = json!({
            "model": self.model,
            "stream": false,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": req.text }
            ]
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

        let text = resp["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi Ollama không hợp lệ"))?;
        Ok(text.trim().to_string())
    }
}
