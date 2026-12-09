use crate::engine::{TranslateRequest, TranslationProvider};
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
            client: Client::new(),
            api_key,
            model,
            endpoint: ep,
        }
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

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập Gemini API Key trong Cài đặt lõi dịch."));
        }
        let url = format!("{}/models/{}:generateContent", self.endpoint, self.model);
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
            .header("x-goog-api-key", self.api_key.trim())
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

    async fn list_models(&self) -> Result<Vec<String>> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập Gemini API Key để kiểm tra mô hình."));
        }
        let url = format!("{}/models?pageSize=100", self.endpoint);
        let resp: serde_json::Value = self
            .client
            .get(url)
            .header("x-goog-api-key", self.api_key.trim())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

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
}
