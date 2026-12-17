pub mod deepl;
pub mod gemini;
pub mod google_translate;
pub mod ollama;
pub mod openai;

use crate::config::{AppConfig, ProviderKind};
use crate::engine::TranslationProvider;
use std::sync::Arc;

pub fn build_provider(cfg: &AppConfig) -> Arc<dyn TranslationProvider> {
    let profile = cfg.active_profile();
    match cfg.active_provider {
        ProviderKind::GeminiByok => Arc::new(gemini::GeminiProvider::new(
            profile.api_key.clone(),
            if profile.model.trim().is_empty() {
                "gemini-2.5-flash".into()
            } else {
                profile.model.clone()
            },
            profile.endpoint.clone(),
        )),
        ProviderKind::OpenAiByok => Arc::new(openai::OpenAiProvider::new(
            profile.api_key.clone(),
            if profile.model.trim().is_empty() {
                "gpt-4o-mini".into()
            } else {
                profile.model.clone()
            },
            if profile.endpoint.trim().is_empty() {
                "https://api.openai.com/v1/chat/completions".into()
            } else {
                profile.endpoint.clone()
            },
        )),
        ProviderKind::DeepLByok => Arc::new(deepl::DeepLProvider::new(
            profile.api_key.clone(),
            profile.endpoint.clone(),
            cfg.deepl_english_variant.clone(),
        )),
        ProviderKind::OllamaLocal => Arc::new(ollama::OllamaProvider::new(
            if profile.endpoint.trim().is_empty() {
                "http://127.0.0.1:11434".into()
            } else {
                profile.endpoint.clone()
            },
            if profile.model.trim().is_empty() {
                "qwen2.5:3b".into()
            } else {
                profile.model.clone()
            },
        )),
        ProviderKind::GoogleTranslate => Arc::new(google_translate::GoogleTranslateProvider::new(
            profile.endpoint.clone(),
        )),
    }
}
