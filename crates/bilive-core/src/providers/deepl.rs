use crate::engine::{TranslateRequest, TranslationProvider};
use crate::{TargetLanguage, Tone};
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
            client: crate::http::shared_client(),
            api_key,
            endpoint: ep,
            english_variant: variant,
        }
    }

    fn resolve_target_lang(&self, lang: TargetLanguage) -> &str {
        match lang {
            TargetLanguage::English => &self.english_variant,
            TargetLanguage::Portuguese => "PT-BR",
            _ => lang.code(),
        }
    }

    fn derive_usage_endpoint(&self) -> String {
        let trimmed = self.endpoint.trim().trim_end_matches('/');
        if let Some(prefix) = trimmed.strip_suffix("/translate") {
            return format!("{prefix}/usage");
        }
        format!("{trimmed}/usage")
    }
}


const DEEPL_MAX_TEXTS_PER_REQUEST: usize = 50;

impl DeepLProvider {
    async fn translate_texts(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
    ) -> Result<Vec<String>> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập DeepL API Key trong Cài đặt lõi dịch."));
        }
        let body = json!({
            "text": texts,
            "source_lang": "VI",
            "target_lang": self.resolve_target_lang(target_lang),
        });
        let rb = self
            .client
            .post(&self.endpoint)
            .header("Authorization", format!("DeepL-Auth-Key {}", self.api_key.trim()))
            .json(&body);
        let resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;
        let items = resp["translations"]
            .as_array()
            .ok_or_else(|| anyhow!("Phản hồi DeepL không hợp lệ"))?;
        let out: Vec<String> = items
            .iter()
            .map(|t| t["text"].as_str().unwrap_or("").trim().to_string())
            .collect();
        if out.len() != texts.len() {
            return Err(anyhow!("DeepL trả về số câu không khớp"));
        }
        Ok(out)
    }
}

#[async_trait]
impl TranslationProvider for DeepLProvider {
    fn name(&self) -> &str {
        "DeepL (BYOK)"
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let mut out = self
            .translate_texts(std::slice::from_ref(&req.text), req.target_lang)
            .await?;
        out.pop()
            .ok_or_else(|| anyhow!("Phản hồi DeepL không hợp lệ"))
    }

    fn supports_batch(&self) -> bool {
        true
    }

    /// DeepL nhận mảng `text` (tối đa 50 phần tử/yêu cầu) và giữ nguyên thứ tự:
    /// gộp nhiều câu vào 1 request thay vì 1 request/câu.
    async fn translate_batch(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
        _tone: Tone,
    ) -> Result<Vec<String>> {
        let mut all = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(DEEPL_MAX_TEXTS_PER_REQUEST) {
            all.extend(self.translate_texts(chunk, target_lang).await?);
        }
        Ok(all)
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        if self.api_key.trim().is_empty() {
            return Err(anyhow!("Chưa nhập DeepL API Key để kiểm tra."));
        }
        let usage_url = self.derive_usage_endpoint();
        let rb = self
            .client
            .get(usage_url)
            .header("Authorization", format!("DeepL-Auth-Key {}", self.api_key.trim()));
        let _resp: serde_json::Value = crate::http::send_with_retry(rb).await?.json().await?;

        Ok(vec!["EN-US".to_string(), "EN-GB".to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_deepl_variants_and_usage_endpoint() {
        let us = DeepLProvider::new("key:fx".into(), String::new(), "EN-US".into());
        assert_eq!(us.resolve_target_lang(TargetLanguage::English), "EN-US");
        assert_eq!(us.resolve_target_lang(TargetLanguage::Portuguese), "PT-BR");
        assert_eq!(us.resolve_target_lang(TargetLanguage::Thai), "TH");
        assert_eq!(us.endpoint, "https://api-free.deepl.com/v2/translate");
        assert_eq!(us.derive_usage_endpoint(), "https://api-free.deepl.com/v2/usage");

        let gb = DeepLProvider::new("key".into(), String::new(), "EN-GB".into());
        assert_eq!(gb.resolve_target_lang(TargetLanguage::English), "EN-GB");
        assert_eq!(gb.resolve_target_lang(TargetLanguage::Japanese), "JA");
    }
}
