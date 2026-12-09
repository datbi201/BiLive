pub mod deepl;
pub mod gemini;
pub mod ollama;
pub mod openai;

use crate::config::{ProviderConfig, ProviderKind};
use crate::engine::TranslationProvider;
use std::sync::Arc;

pub fn build_provider(cfg: &ProviderConfig) -> Arc<dyn TranslationProvider> {
    match cfg.kind {
        ProviderKind::GeminiByok => Arc::new(gemini::GeminiProvider::new(
            cfg.api_key.clone(),
            if cfg.model.is_empty() { "gemini-2.5-flash".into() } else { cfg.model.clone() },
        )),
        ProviderKind::OpenAiByok => Arc::new(openai::OpenAiProvider::new(
            cfg.api_key.clone(),
            if cfg.model.is_empty() { "gpt-4o-mini".into() } else { cfg.model.clone() },
            if cfg.endpoint.is_empty() {
                "https://api.openai.com/v1/chat/completions".into()
            } else {
                cfg.endpoint.clone()
            },
        )),
        ProviderKind::DeepLByok => Arc::new(deepl::DeepLProvider::new(
            cfg.api_key.clone(),
            cfg.endpoint.clone(),
        )),
        ProviderKind::OllamaLocal => Arc::new(ollama::OllamaProvider::new(
            if cfg.endpoint.is_empty() { "http://127.0.0.1:11434".into() } else { cfg.endpoint.clone() },
            if cfg.model.is_empty() { "qwen2.5:3b".into() } else { cfg.model.clone() },
        )),
    }
}
