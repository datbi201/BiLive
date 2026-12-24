//! Ignored live smoke tests checking each keyless translation provider against real endpoints.
//!
//! Run manually with: `cargo test -p bilive-core --test live_smoke -- --ignored --nocapture`

use bilive_core::config::{AppConfig, ProviderKind};
use bilive_core::engine::{TranslateRequest, TranslatorEngine};
use bilive_core::failover::ProviderHealth;
use bilive_core::providers::build_provider_for_kind;
use bilive_core::{TargetLanguage, Tone};
use std::sync::Arc;
use std::time::Instant;

#[tokio::test]
#[ignore]
async fn smoke_test_all_free_providers_and_auto_failover() {
    let cfg = AppConfig::default();
    let sample = "Xin chào anh, hôm nay mình họp lúc 14 giờ nhé.";

    for &kind in ProviderKind::FREE_POOL {
        let health = Arc::new(ProviderHealth::new());
        let provider = build_provider_for_kind(&cfg, kind, health);
        let started = Instant::now();
        let res = provider
            .translate(&TranslateRequest {
                text: sample.to_string(),
                target_lang: TargetLanguage::Russian,
                tone: Tone::Casual,
            })
            .await;
        match res {
            Ok(text) => println!(
                "[OK] {:?} ({}) in {} ms -> {}",
                kind,
                provider.active_label(),
                started.elapsed().as_millis(),
                text
            ),
            Err(e) => println!(
                "[ERR] {:?} in {} ms -> {}",
                kind,
                started.elapsed().as_millis(),
                e
            ),
        }
    }

    // Batch test via Auto failover (2 sentences)
    let mut engine = TranslatorEngine::new();
    let started = Instant::now();
    let out = engine
        .translate_with_failover(
            &cfg,
            "Xin chào anh. Hôm nay trời đẹp quá.",
            TargetLanguage::English,
            Tone::Casual,
        )
        .await
        .expect("Auto failover batch should succeed");
    println!(
        "[AUTO BATCH OK] used={} ({:?}) fallback={:?} in {} ms -> {}",
        out.used_label,
        out.used_provider,
        out.fallback_reason,
        started.elapsed().as_millis(),
        out.translated
    );
}
