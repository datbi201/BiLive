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
            client: crate::http::shared_client(),
            endpoint: endpoint.trim_end_matches('/').to_string(),
            model,
        }
    }
}

pub fn parse_ollama_models(resp: &serde_json::Value) -> Vec<String> {
    let mut models = Vec::new();
    if let Some(arr) = resp["models"].as_array() {
        for item in arr {
            if let Some(name) = item["name"].as_str() {
                let s = name.trim();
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
        // Model local chạy CPU có thể chậm: nới timeout riêng cho Ollama.
        let rb = self
            .client
            .post(url)
            .timeout(std::time::Duration::from_secs(90))
            .json(&body);
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;

        let text = resp["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi Ollama không hợp lệ"))?;
        Ok(text.trim().to_string())
    }

    fn supports_rewrite(&self) -> bool {
        true
    }

    async fn rewrite_vietnamese(&self, text: &str, tone: crate::Tone) -> Result<String> {
        let url = format!("{}/api/chat", self.endpoint);
        let prompt = crate::engine::build_vietnamese_rewrite_prompt(text, tone);
        let body = json!({
            "model": self.model,
            "stream": false,
            "messages": [
                {
                    "role": "system",
                    "content": "You are a Vietnamese language editor. Output ONLY the rewritten Vietnamese text."
                },
                { "role": "user", "content": prompt }
            ]
        });
        let rb = self
            .client
            .post(url)
            .timeout(std::time::Duration::from_secs(90))
            .json(&body);
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;
        let out = resp["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi Ollama không hợp lệ"))?;
        Ok(out.trim().to_string())
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        let url = format!("{}/api/tags", self.endpoint);
        let rb = self.client.get(url).timeout(std::time::Duration::from_secs(5));
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;

        let models = parse_ollama_models(&resp);
        if models.is_empty() {
            return Err(anyhow!("Ollama chưa có model nào (hãy chạy `ollama pull`)."));
        }
        Ok(models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ollama_tags() {
        let payload = json!({
            "models": [
                { "name": "qwen2.5:3b" },
                { "name": "gemma3:4b" }
            ]
        });
        assert_eq!(parse_ollama_models(&payload), vec!["gemma3:4b", "qwen2.5:3b"]);
    }
}
