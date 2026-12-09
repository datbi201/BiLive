use crate::engine::{TranslateRequest, TranslationProvider};
use crate::TargetLanguage;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::json;

pub struct DeepLProvider {
    client: Client,
    api_key: String,
    endpoint: String,
    english_variant: String,
}

impl DeepLProvider {
    pub fn new(api_key: String, endpoint: String, english_variant: String) -> Self {
        let ep = if endpoint.trim().is_empty() {
            if api_key.trim().ends_with(":fx") {
                "https://api-free.deepl.com/v2/translate".to_string()
            } else {
                "https://api.deepl.com/v2/translate".to_string()
            }
        } else {
            endpoint
        };
        let variant = if english_variant.trim() == "EN-GB" {
            "EN-GB".to_string()
        } else {
            "EN-US".to_string()
        };
        Self {
            client: Client::new(),
            api_key,
            endpoint: ep,
            english_variant: variant,
        }
    }

    fn resolve_target_lang(&self, lang: TargetLanguage) -> &str {
        match lang {
            TargetLanguage::English => &self.english_variant,
            _ => lang.code(),
        }
    }
}

#[async_trait]
impl TranslationProvider for DeepLProvider {
    fn name(&self) -> &str {
        "DeepL (BYOK)"
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập DeepL API Key trong Cài đặt lõi dịch."));
        }
        let body = json!({
            "text": [req.text],
            "source_lang": "VI",
            "target_lang": self.resolve_target_lang(req.target_lang),
        });
        let resp: serde_json::Value = self
            .client
            .post(&self.endpoint)
            .header("Authorization", format!("DeepL-Auth-Key {}", self.api_key.trim()))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let text = resp["translations"][0]["text"]
            .as_str()
            .ok_or_else(|| anyhow!("Phản hồi DeepL không hợp lệ"))?;
        Ok(text.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_deepl_english_variants() {
        let us = DeepLProvider::new("key:fx".into(), String::new(), "EN-US".into());
        assert_eq!(us.resolve_target_lang(TargetLanguage::English), "EN-US");
        assert_eq!(us.endpoint, "https://api-free.deepl.com/v2/translate");

        let gb = DeepLProvider::new("key".into(), String::new(), "EN-GB".into());
        assert_eq!(gb.resolve_target_lang(TargetLanguage::English), "EN-GB");
        assert_eq!(gb.resolve_target_lang(TargetLanguage::Japanese), "JA");
    }
}
