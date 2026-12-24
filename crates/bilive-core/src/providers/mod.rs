pub mod bing;
pub mod deepl;
pub mod gemini;
pub mod google_translate;
pub mod llm_batch;
pub mod microsoft;
pub mod openai;
pub mod yandex;

use crate::config::{AppConfig, ProviderKind};
use crate::engine::TranslationProvider;
use crate::failover::ProviderHealth;
use std::sync::Arc;

/// Builds a concrete provider instance for a specific `ProviderKind` (excluding `Auto`,
/// which is orchestrated by the failover router).
pub fn build_provider_for_kind(
    cfg: &AppConfig,
    kind: ProviderKind,
    health: Arc<ProviderHealth>,
) -> Arc<dyn TranslationProvider> {
    let profile = cfg.profiles.get(kind);
    match kind {
        ProviderKind::Auto | ProviderKind::GoogleTranslate => {
            Arc::new(google_translate::GoogleTranslateProvider::new(
                profile.endpoint.clone(),
                health,
                cfg.failover.cooldown_secs_429,
            ))
        }
        ProviderKind::MicrosoftTranslate => {
            Arc::new(microsoft::MicrosoftTranslateProvider::new())
        }
        ProviderKind::BingTranslate => Arc::new(bing::BingTranslateProvider::new()),
        ProviderKind::YandexTranslate => Arc::new(yandex::YandexTranslateProvider::new()),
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
    }
}

/// Builds the active provider directly (used by model discovery and single-provider checks).
pub fn build_provider(cfg: &AppConfig) -> Arc<dyn TranslationProvider> {
    build_provider_for_kind(cfg, cfg.active_provider, Arc::new(ProviderHealth::new()))
}
