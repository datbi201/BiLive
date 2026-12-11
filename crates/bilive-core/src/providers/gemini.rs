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
            client: crate::http::shared_client(),
            api_key,
            model,
            endpoint: ep,
        }
    }
}


impl GeminiProvider {
    async fn send_generate(
        &self,
        url: &str,
        prompt: &str,
        disable_thinking: bool,
    ) -> Result<serde_json::Value> {
        let mut generation = json!({ "temperature": 0.2 });
        if disable_thinking {
            generation["thinkingConfig"] = json!({ "thinkingBudget": 0 });
        }
        let body = json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": generation
        });
        let rb = self
            .client
            .post(url)
            .header("x-goog-api-key", self.api_key.trim())
            .json(&body);
        let resp = crate::http::send_with_retry(rb).await?;
        Ok(resp.json().await?)
    }
}

/// Chỉ dòng `gemini-2.5-flash*` cho phép `thinkingBudget = 0` (2.5 Pro bắt buộc > 0).
fn supports_zero_thinking_budget(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.starts_with("gemini-2.5-flash")
}

fn is_bad_request(res: &Result<serde_json::Value>) -> bool {
    match res {
        Err(e) => e
            .downcast_ref::<reqwest::Error>()
            .and_then(|re| re.status())
            .map(|s| s == reqwest::StatusCode::BAD_REQUEST)
            .unwrap_or(false),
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
        // Gemini 2.5 Flash mặc định "suy nghĩ" trước khi trả lời -> thêm vài giây cho việc dịch.
        // Tắt thinking (budget = 0) cho dòng 2.5 Flash; nếu API từ chối thì gửi lại không kèm.
        let disable_thinking = supports_zero_thinking_budget(&self.model);
        let mut resp = self.send_generate(&url, &prompt, disable_thinking).await;
        if disable_thinking && is_bad_request(&resp) {
            resp = self.send_generate(&url, &prompt, false).await;
        }
        let resp = resp?;

        let text = resp["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi Gemini không hợp lệ"))?;
        Ok(text.trim().to_string())
    }

    fn supports_rewrite(&self) -> bool {
        true
    }

    async fn rewrite_vietnamese(&self, text: &str, tone: crate::Tone) -> Result<String> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập Gemini API Key trong Cài đặt lõi dịch."));
        }
        let url = format!("{}/models/{}:generateContent", self.endpoint, self.model);
        let prompt = crate::engine::build_vietnamese_rewrite_prompt(text, tone);
        let disable_thinking = supports_zero_thinking_budget(&self.model);
        let mut resp = self.send_generate(&url, &prompt, disable_thinking).await;
        if disable_thinking && is_bad_request(&resp) {
            resp = self.send_generate(&url, &prompt, false).await;
        }
        let resp = resp?;
        let out = resp["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi Gemini không hợp lệ"))?;
        Ok(out.trim().to_string())
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập Gemini API Key để kiểm tra mô hình."));
        }
        let url = format!("{}/models?pageSize=100", self.endpoint);
        let rb = self
            .client
            .get(url)
            .header("x-goog-api-key", self.api_key.trim());
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;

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
}
