use crate::config::{AppConfig, ProviderKind, ProviderSignature};
use crate::diag_log;
use crate::failover::ProviderHealth;
use crate::http::{classify_anyhow_error, FailureKind, ServiceError};
use crate::{TargetLanguage, Tone};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const MAX_CACHE_ENTRIES: usize = 500;
const MAX_CONCURRENT_TRANSLATIONS: usize = 4;

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "vs", "etc", "eg", "e.g", "ie", "i.e", "vd",
    "tp", "ts", "ths", "no", "st", "fig", "approx",
];

#[derive(Debug, Clone)]
pub struct TranslateRequest {
    pub text: String,
    pub target_lang: TargetLanguage,
    pub tone: Tone,
}

#[derive(Debug, Clone)]
pub struct EngineOutput {
    pub translated: String,
    pub cache_hits: usize,
    pub total_segments: usize,
    pub retranslated_indices: Vec<usize>,
    pub used_provider: ProviderKind,
    pub used_label: String,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RewriteOutput {
    pub text: String,
    pub used_provider: ProviderKind,
    pub used_label: String,
    pub fallback_reason: Option<String>,
}

#[async_trait]
pub trait TranslationProvider: Send + Sync {
    fn name(&self) -> &str;
    /// Optional dynamic label (e.g. specific Google sub-endpoint that actually answered).
    fn active_label(&self) -> String {
        self.name().to_string()
    }
    fn max_concurrency(&self) -> usize {
        4
    }
    async fn translate(&self, req: &TranslateRequest) -> Result<String>;
    /// Whether this provider supports translating multiple segments in a single call.
    fn supports_batch(&self) -> bool {
        false
    }
    /// Translates a batch of segments preserving order. Engine falls back to per-segment
    /// only when a non-fatal format/count mismatch occurs (never on 429/quota/auth/timeout).
    async fn translate_batch(
        &self,
        _texts: &[String],
        _target_lang: TargetLanguage,
        _tone: Tone,
    ) -> Result<Vec<String>> {
        Err(anyhow!("Provider không hỗ trợ dịch theo lô"))
    }
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    fn supports_rewrite(&self) -> bool {
        false
    }
    async fn rewrite_vietnamese(&self, _text: &str, _tone: Tone) -> Result<String> {
        Err(anyhow!(
            "Tính năng viết lại chỉ hỗ trợ AI provider (Gemini, OpenAI/Compatible)."
        ))
    }
}

/// Builds a concise prompt instructing an LLM provider to polish Vietnamese text
/// for clarity, coherence, and grammar while preserving original meaning and structure.
pub fn build_vietnamese_rewrite_prompt(text: &str, tone: Tone) -> String {
    let style = match tone {
        Tone::Casual => "tự nhiên, gần gũi, ngắn gọn phù hợp trao đổi công việc hàng ngày",
        Tone::Formal => "lịch sự, chuyên nghiệp, trang trọng phù hợp email và trao đổi đối tác",
    };
    format!(
        "Hãy viết lại đoạn văn bản tiếng Việt sau cho rõ ràng, mạch lạc và chuẩn ngữ pháp với văn phong {style}. \
        Giữ nguyên ý nghĩa gốc, tên riêng, số liệu và cấu trúc xuống dòng. \
        Chỉ trả về đúng đoạn tiếng Việt đã viết lại, không giải thích và không thêm dấu ngoặc kép:\n\n{text}"
    )
}

/// Builds the ordered candidate list for translation failover.
pub fn build_translate_chain(cfg: &AppConfig) -> Vec<ProviderKind> {
    let mut chain = Vec::new();
    let push_unique = |list: &mut Vec<ProviderKind>, kind: ProviderKind| {
        if kind != ProviderKind::Auto && !list.contains(&kind) {
            list.push(kind);
        }
    };

    if cfg.active_provider == ProviderKind::Auto {
        for &kind in &cfg.failover.free_priority {
            push_unique(&mut chain, kind);
        }
        return chain;
    }

    push_unique(&mut chain, cfg.active_provider);

    if cfg.failover.enabled {
        if cfg.failover.to_other_byok {
            for &kind in &cfg.failover.byok_priority {
                if kind != cfg.active_provider && cfg.has_credentials_for(kind) {
                    push_unique(&mut chain, kind);
                }
            }
        }
        if cfg.failover.to_free {
            for &kind in &cfg.failover.free_priority {
                push_unique(&mut chain, kind);
            }
        }
    }
    chain
}

/// Builds the ordered LLM-only candidate list for Vietnamese rewrite failover.
pub fn build_rewrite_chain(cfg: &AppConfig) -> Vec<ProviderKind> {
    let mut chain = Vec::new();
    if cfg.active_provider.supports_rewrite() && cfg.has_credentials_for(cfg.active_provider) {
        chain.push(cfg.active_provider);
    }
    if cfg.failover.enabled && cfg.failover.to_other_byok {
        for &kind in &cfg.failover.byok_priority {
            if kind.supports_rewrite()
                && cfg.has_credentials_for(kind)
                && !chain.contains(&kind)
            {
                chain.push(kind);
            }
        }
    }
    chain
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct CacheCtx {
    provider: ProviderSignature,
    target_lang: TargetLanguage,
    tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    ctx: Arc<CacheCtx>,
    segment: String,
}

fn is_url_like(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    lower.contains("://") || lower.starts_with("www.")
}

fn is_abbreviation_before_dot(current: &str) -> bool {
    let without_dot = current.trim_end_matches('.');
    let last_token = without_dot
        .split_whitespace()
        .last()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != ':' && c != '/');
    if last_token.is_empty() {
        return false;
    }
    if is_url_like(last_token) {
        return true;
    }
    let lower = last_token.to_ascii_lowercase();
    ABBREVIATIONS.contains(&lower.as_str())
}

/// Splits a single line into sentences safely, ignoring decimals (0.1), URLs, and common abbreviations.
pub fn split_sentences_safe(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut sentences = Vec::new();
    let mut current = String::new();
    let mut chars = trimmed.chars().peekable();

    while let Some(ch) = chars.next() {
        current.push(ch);
        if matches!(ch, '.' | '!' | '?') {
            let next_char = chars.peek().copied();
            let boundary = match next_char {
                None => true,
                Some(n) if n.is_whitespace() => true,
                _ => false,
            };
            if boundary {
                if ch == '.' && is_abbreviation_before_dot(&current) && next_char.is_some() {
                    continue;
                }
                let seg = current.trim().to_string();
                if !seg.is_empty() {
                    sentences.push(seg);
                }
                current.clear();
            }
        }
    }

    let rem = current.trim().to_string();
    if !rem.is_empty() {
        sentences.push(rem);
    }
    sentences
}

/// Two-level splitting: paragraphs by `\n`, then safe sentences per paragraph.
/// Empty lines become empty `Vec<String>` entries so newline structure is preserved.
pub fn split_paragraphs_and_sentences(input: &str) -> Vec<Vec<String>> {
    input.split('\n').map(split_sentences_safe).collect()
}

pub fn split_segments(input: &str) -> Vec<String> {
    split_paragraphs_and_sentences(input)
        .into_iter()
        .flatten()
        .collect()
}

pub struct TranslatorEngine {
    cache: HashMap<CacheKey, String>,
    cache_order: VecDeque<CacheKey>,
    last_segments: Vec<String>,
    health: Arc<ProviderHealth>,
}

impl Default for TranslatorEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TranslatorEngine {
    pub fn new() -> Self {
        Self::new_with_health(Arc::new(ProviderHealth::new()))
    }

    pub fn new_with_health(health: Arc<ProviderHealth>) -> Self {
        Self {
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            last_segments: Vec::new(),
            health,
        }
    }

    pub fn health(&self) -> Arc<ProviderHealth> {
        self.health.clone()
    }

    pub fn clear_session(&mut self) {
        self.last_segments.clear();
    }

    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    fn insert_cache(&mut self, key: CacheKey, value: String) {
        if self.cache.contains_key(&key) {
            self.cache.insert(key, value);
            return;
        }
        while self.cache.len() >= MAX_CACHE_ENTRIES {
            if let Some(oldest) = self.cache_order.pop_front() {
                self.cache.remove(&oldest);
            } else {
                break;
            }
        }
        self.cache_order.push_back(key.clone());
        self.cache.insert(key, value);
    }

    /// Translates incrementally against a single provider, keeping cache isolated per `provider_sig`.
    pub async fn translate_incremental(
        &mut self,
        provider: &Arc<dyn TranslationProvider>,
        provider_sig: &ProviderSignature,
        input: &str,
        target_lang: TargetLanguage,
        tone: Tone,
    ) -> Result<EngineOutput> {
        let ctx = Arc::new(CacheCtx {
            provider: provider_sig.clone(),
            target_lang,
            tone,
        });
        let paragraphs = split_paragraphs_and_sentences(input);
        let keys: Vec<Vec<CacheKey>> = paragraphs
            .iter()
            .map(|para| {
                para.iter()
                    .map(|seg| CacheKey {
                        ctx: ctx.clone(),
                        segment: seg.clone(),
                    })
                    .collect()
            })
            .collect();
        let total_segments: usize = keys.iter().map(Vec::len).sum();

        let mut cache_hits = 0usize;
        let mut retranslated_indices = Vec::new();
        let mut missing: Vec<CacheKey> = Vec::new();
        {
            let mut seen: HashSet<&CacheKey> = HashSet::new();
            for (idx, key) in keys.iter().flatten().enumerate() {
                if self.cache.contains_key(key) {
                    cache_hits += 1;
                } else {
                    if idx < self.last_segments.len() && self.last_segments[idx] != key.segment {
                        retranslated_indices.push(idx + 1);
                    }
                    if seen.insert(key) {
                        missing.push(key.clone());
                    }
                }
            }
        }

        // 1) Batch path: collapse all missing segments into a single call when supported.
        if provider.supports_batch() && missing.len() >= 2 {
            let texts: Vec<String> = missing.iter().map(|k| k.segment.clone()).collect();
            match provider.translate_batch(&texts, target_lang, tone).await {
                Ok(out)
                    if out.len() == missing.len() && out.iter().all(|t| !t.trim().is_empty()) =>
                {
                    for (key, translated) in missing.drain(..).zip(out) {
                        self.insert_cache(key, translated);
                    }
                }
                Ok(out) => tracing::warn!(
                    "Dịch theo lô trả về {} kết quả cho {} câu; chuyển sang dịch từng câu",
                    out.len(),
                    missing.len()
                ),
                Err(e) => {
                    let se = classify_anyhow_error(provider.name(), &e);
                    if se.kind.abort_batch_fallback() {
                        return Err(e);
                    }
                    tracing::warn!("Dịch theo lô lỗi định dạng ({e}); chuyển sang dịch từng câu");
                }
            }
        }

        // 2) Per-segment path (bounded concurrency).
        if !missing.is_empty() {
            let limit = provider.max_concurrency().clamp(1, MAX_CONCURRENT_TRANSLATIONS);
            let semaphore = Arc::new(Semaphore::new(limit));
            let mut join_set: JoinSet<Result<(CacheKey, String)>> = JoinSet::new();

            for key in missing {
                let permit_sem = semaphore.clone();
                let prov = provider.clone();
                join_set.spawn(async move {
                    let _permit = permit_sem
                        .acquire_owned()
                        .await
                        .map_err(|e| anyhow!("Semaphore lỗi: {e}"))?;
                    let req = TranslateRequest {
                        text: key.segment.clone(),
                        target_lang: key.ctx.target_lang,
                        tone: key.ctx.tone,
                    };
                    let translated = prov.translate(&req).await?;
                    Ok((key, translated))
                });
            }

            while let Some(res) = join_set.join_next().await {
                let (key, translated) = res.map_err(|e| anyhow!("Task dịch lỗi: {e}"))??;
                self.insert_cache(key, translated);
            }
        }

        let sentence_sep = match target_lang {
            TargetLanguage::Chinese | TargetLanguage::Japanese => "",
            _ => " ",
        };
        let mut translated_lines = Vec::with_capacity(keys.len());
        for para in &keys {
            let parts: Vec<&str> = para
                .iter()
                .map(|k| self.cache.get(k).map(String::as_str).unwrap_or(""))
                .collect();
            translated_lines.push(parts.join(sentence_sep));
        }

        self.last_segments = paragraphs.into_iter().flatten().collect();

        Ok(EngineOutput {
            translated: translated_lines.join("\n"),
            cache_hits,
            total_segments,
            retranslated_indices,
            used_provider: provider_sig.kind,
            used_label: provider.active_label(),
            fallback_reason: None,
        })
    }

    /// Runs `translate_incremental` across the configured failover chain with cooldown skipping.
    pub async fn translate_with_failover(
        &mut self,
        cfg: &AppConfig,
        input: &str,
        target_lang: TargetLanguage,
        tone: Tone,
    ) -> Result<EngineOutput> {
        let health = self.health.clone();
        self.translate_with_builder(cfg, input, target_lang, tone, move |c, kind| {
            crate::providers::build_provider_for_kind(c, kind, health.clone())
        })
        .await
    }

    /// Generic failover execution helper (injectable provider builder for deterministic tests).
    pub async fn translate_with_builder<F>(
        &mut self,
        cfg: &AppConfig,
        input: &str,
        target_lang: TargetLanguage,
        tone: Tone,
        mut make_provider: F,
    ) -> Result<EngineOutput>
    where
        F: FnMut(&AppConfig, ProviderKind) -> Arc<dyn TranslationProvider>,
    {
        let chain = build_translate_chain(cfg);
        if chain.is_empty() {
            return Err(anyhow::Error::new(ServiceError::new(
                FailureKind::MissingCredentials,
                cfg.active_provider.short_label(),
                "Không có động cơ dịch khả dụng.",
            )));
        }

        let keys: Vec<String> = chain.iter().map(|k| k.health_key().to_string()).collect();
        let ordered_keys = self.health.order_candidates(&keys);
        let ordered_kinds: Vec<(ProviderKind, bool)> = ordered_keys
            .into_iter()
            .filter_map(|(k, cooling)| {
                chain
                    .iter()
                    .copied()
                    .find(|pk| pk.health_key() == k)
                    .map(|pk| (pk, cooling))
            })
            .collect();

        let primary_kind = chain[0];
        let mut fallback_note: Option<String> = None;
        let mut last_err: Option<ServiceError> = None;

        // If the primary provider was skipped due to active cooldown, record why.
        if let Some((first_kind, _)) = ordered_kinds.first() {
            if *first_kind != primary_kind {
                if let Some(snap) = self.health.snapshot(primary_kind.health_key()) {
                    fallback_note = Some(format!(
                        "{} cooldown {}s ({})",
                        primary_kind.short_label(),
                        snap.remaining_secs,
                        snap.last_reason
                    ));
                }
            }
        }

        for (kind, _was_cooling) in ordered_kinds {
            let provider = make_provider(cfg, kind);
            let sig = cfg.signature_for(kind);
            match self
                .translate_incremental(&provider, &sig, input, target_lang, tone)
                .await
            {
                Ok(mut out) => {
                    self.health.record_success(kind.health_key());
                    if kind != primary_kind {
                        out.fallback_reason = fallback_note.clone().or_else(|| {
                            last_err.as_ref().map(|e| {
                                format!("{} báo {}", primary_kind.short_label(), e.short_reason())
                            })
                        });
                        diag_log::record_event(
                            "FAILOVER",
                            &format!(
                                "translate {} -> {} ({})",
                                primary_kind.health_key(),
                                kind.health_key(),
                                out.fallback_reason.as_deref().unwrap_or("failover")
                            ),
                        );
                    }
                    return Ok(out);
                }
                Err(err) => {
                    let se = classify_anyhow_error(kind.health_key(), &err);
                    if se.kind.should_failover() {
                        self.health.record_failure(
                            kind.health_key(),
                            &se,
                            cfg.failover.cooldown_secs_429,
                        );
                    }
                    if kind == primary_kind && fallback_note.is_none() {
                        fallback_note = Some(format!(
                            "{} báo {}",
                            primary_kind.short_label(),
                            se.short_reason()
                        ));
                    }
                    let allow_continue = se.kind.should_failover()
                        && (cfg.failover.enabled || cfg.active_provider == ProviderKind::Auto);
                    last_err = Some(se);
                    if !allow_continue {
                        return Err(err);
                    }
                }
            }
        }

        Err(anyhow::Error::new(last_err.unwrap_or_else(|| {
            ServiceError::new(
                FailureKind::RateLimited,
                "failover",
                "Tất cả động cơ dịch trong chuỗi đều đang lỗi hoặc giới hạn tần suất.",
            )
        })))
    }
}

/// Runs Vietnamese AI rewrite across configured LLM BYOK providers with cooldown failover.
pub async fn rewrite_with_failover(
    cfg: &AppConfig,
    health: &Arc<ProviderHealth>,
    text: &str,
    tone: Tone,
) -> Result<RewriteOutput> {
    let h = health.clone();
    rewrite_with_builder(cfg, health, text, tone, move |c, kind| {
        crate::providers::build_provider_for_kind(c, kind, h.clone())
    })
    .await
}

pub async fn rewrite_with_builder<F>(
    cfg: &AppConfig,
    health: &Arc<ProviderHealth>,
    text: &str,
    tone: Tone,
    mut make_provider: F,
) -> Result<RewriteOutput>
where
    F: FnMut(&AppConfig, ProviderKind) -> Arc<dyn TranslationProvider>,
{
    let chain = build_rewrite_chain(cfg);
    if chain.is_empty() {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::MissingCredentials,
            "rewrite",
            "Không có AI provider (Gemini / OpenAI-compatible) nào đã cấu hình API Key để viết lại.",
        )));
    }
    let keys: Vec<String> = chain.iter().map(|k| k.health_key().to_string()).collect();
    let ordered_keys = health.order_candidates(&keys);
    let ordered_kinds: Vec<ProviderKind> = ordered_keys
        .into_iter()
        .filter_map(|(k, _)| chain.iter().copied().find(|pk| pk.health_key() == k))
        .collect();

    let primary = chain[0];
    let mut fallback_reason: Option<String> = None;
    if ordered_kinds.first() != Some(&primary) {
        if let Some(snap) = health.snapshot(primary.health_key()) {
            fallback_reason = Some(format!(
                "{} cooldown {}s ({})",
                primary.short_label(),
                snap.remaining_secs,
                snap.last_reason
            ));
        }
    }

    let mut last_err: Option<ServiceError> = None;
    for kind in ordered_kinds {
        let provider = make_provider(cfg, kind);
        match provider.rewrite_vietnamese(text, tone).await {
            Ok(rewritten) => {
                health.record_success(kind.health_key());
                if kind != primary {
                    let reason = fallback_reason.clone().or_else(|| {
                        last_err
                            .as_ref()
                            .map(|e| format!("{} báo {}", primary.short_label(), e.short_reason()))
                    });
                    diag_log::record_event(
                        "FAILOVER",
                        &format!(
                            "rewrite {} -> {} ({})",
                            primary.health_key(),
                            kind.health_key(),
                            reason.as_deref().unwrap_or("failover")
                        ),
                    );
                    return Ok(RewriteOutput {
                        text: rewritten,
                        used_provider: kind,
                        used_label: provider.active_label(),
                        fallback_reason: reason,
                    });
                }
                return Ok(RewriteOutput {
                    text: rewritten,
                    used_provider: kind,
                    used_label: provider.active_label(),
                    fallback_reason: None,
                });
            }
            Err(err) => {
                let se = classify_anyhow_error(kind.health_key(), &err);
                if se.kind.should_failover() {
                    health.record_failure(kind.health_key(), &se, cfg.failover.cooldown_secs_429);
                }
                if kind == primary && fallback_reason.is_none() {
                    fallback_reason =
                        Some(format!("{} báo {}", primary.short_label(), se.short_reason()));
                }
                last_err = Some(se);
            }
        }
    }

    Err(anyhow::Error::new(last_err.unwrap_or_else(|| {
        ServiceError::new(
            FailureKind::RateLimited,
            "rewrite",
            "Tất cả AI provider viết lại đều đang lỗi hoặc giới hạn tần suất.",
        )
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct MockProvider {
        tag: String,
        delay_ms: u64,
        calls: AtomicUsize,
        fail_kind: Option<FailureKind>,
    }

    impl MockProvider {
        fn new(tag: &str) -> Self {
            Self {
                tag: tag.to_string(),
                delay_ms: 0,
                calls: AtomicUsize::new(0),
                fail_kind: None,
            }
        }

        fn failing(tag: &str, kind: FailureKind) -> Self {
            Self {
                tag: tag.to_string(),
                delay_ms: 0,
                calls: AtomicUsize::new(0),
                fail_kind: Some(kind),
            }
        }
    }

    #[async_trait]
    impl TranslationProvider for MockProvider {
        fn name(&self) -> &str {
            &self.tag
        }
        async fn translate(&self, req: &TranslateRequest) -> Result<String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if let Some(kind) = self.fail_kind {
                return Err(anyhow::Error::new(
                    ServiceError::new(kind, &self.tag, "mock error")
                        .with_status(reqwest::StatusCode::TOO_MANY_REQUESTS),
                ));
            }
            if self.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
            }
            Ok(format!("[{}:{}] {}", self.tag, req.target_lang.code(), req.text))
        }
        fn supports_rewrite(&self) -> bool {
            true
        }
        async fn rewrite_vietnamese(&self, text: &str, _tone: Tone) -> Result<String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if let Some(kind) = self.fail_kind {
                return Err(anyhow::Error::new(
                    ServiceError::new(kind, &self.tag, "rewrite 429")
                        .with_status(reqwest::StatusCode::TOO_MANY_REQUESTS),
                ));
            }
            Ok(format!("[RW:{}] {text}", self.tag))
        }
    }

    fn sig(kind: ProviderKind, model: &str) -> ProviderSignature {
        ProviderSignature {
            kind,
            model: model.to_string(),
            endpoint: "https://example.invalid".to_string(),
        }
    }

    #[test]
    fn splits_sentences_safely_preserving_decimals_urls_and_abbr() {
        let segs = split_sentences_safe(
            "Phiên bản v0.1.0 tăng 3.5 lần. Gửi Mr. Nam xem https://example.com/a.b nhé!",
        );
        assert_eq!(
            segs,
            vec![
                "Phiên bản v0.1.0 tăng 3.5 lần.",
                "Gửi Mr. Nam xem https://example.com/a.b nhé!"
            ]
        );
    }

    #[tokio::test]
    async fn preserves_newlines_and_blank_lines() {
        let provider: Arc<dyn TranslationProvider> = Arc::new(MockProvider::new("m1"));
        let mut engine = TranslatorEngine::new();
        let out = engine
            .translate_incremental(
                &provider,
                &sig(ProviderKind::GeminiByok, "gemini-2.5-flash"),
                "Chào anh.\n\nHôm nay họp lúc 14h.\nCảm ơn.",
                TargetLanguage::English,
                Tone::Formal,
            )
            .await
            .unwrap();
        assert_eq!(
            out.translated,
            "[m1:EN] Chào anh.\n\n[m1:EN] Hôm nay họp lúc 14h.\n[m1:EN] Cảm ơn."
        );
    }

    #[tokio::test]
    async fn autocheck_and_provider_cache_invalidation() {
        let p1: Arc<dyn TranslationProvider> = Arc::new(MockProvider::new("gem"));
        let p2: Arc<dyn TranslationProvider> = Arc::new(MockProvider::new("oai"));
        let mut engine = TranslatorEngine::new();

        let s_gem = sig(ProviderKind::GeminiByok, "gemini-2.5-flash");
        let s_oai = sig(ProviderKind::OpenAiByok, "gpt-4o-mini");

        let first = engine
            .translate_incremental(&p1, &s_gem, "Xin chào. Hẹn 14h.", TargetLanguage::English, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(first.cache_hits, 0);

        let edited = engine
            .translate_incremental(
                &p1,
                &s_gem,
                "Xin chào mọi người. Hẹn 14h.",
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap();
        assert_eq!(edited.cache_hits, 1);
        assert_eq!(edited.retranslated_indices, vec![1]);

        let switched = engine
            .translate_incremental(
                &p2,
                &s_oai,
                "Xin chào mọi người. Hẹn 14h.",
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap();
        assert_eq!(switched.cache_hits, 0);
        assert!(switched.translated.contains("[oai:EN]"));
    }

    #[tokio::test]
    async fn cache_evicts_above_limit() {
        let provider: Arc<dyn TranslationProvider> = Arc::new(MockProvider::new("ev"));
        let mut engine = TranslatorEngine::new();
        let s = sig(ProviderKind::GeminiByok, "m");
        for i in 0..520 {
            let txt = format!("Câu số {i}");
            engine
                .translate_incremental(&provider, &s, &txt, TargetLanguage::English, Tone::Casual)
                .await
                .unwrap();
        }
        assert_eq!(engine.cache_len(), MAX_CACHE_ENTRIES);
    }

    #[test]
    fn builds_failover_chains_respecting_toggles_and_keys() {
        let mut cfg = AppConfig::default();
        cfg.active_provider = ProviderKind::GeminiByok;
        cfg.profiles.gemini.api_key = "AIza1".into();
        cfg.profiles.deepl.api_key = "key:fx".into();

        // Both toggles ON: Gemini -> DeepL (only keyed BYOK) -> Google -> Microsoft -> Bing -> Yandex
        assert_eq!(
            build_translate_chain(&cfg),
            vec![
                ProviderKind::GeminiByok,
                ProviderKind::DeepLByok,
                ProviderKind::GoogleTranslate,
                ProviderKind::MicrosoftTranslate,
                ProviderKind::BingTranslate,
                ProviderKind::YandexTranslate,
            ]
        );

        // Disable other BYOK: Gemini -> free pool
        cfg.failover.to_other_byok = false;
        assert_eq!(
            build_translate_chain(&cfg),
            vec![
                ProviderKind::GeminiByok,
                ProviderKind::GoogleTranslate,
                ProviderKind::MicrosoftTranslate,
                ProviderKind::BingTranslate,
                ProviderKind::YandexTranslate,
            ]
        );

        // Disable free fallback too: Gemini only
        cfg.failover.to_free = false;
        assert_eq!(build_translate_chain(&cfg), vec![ProviderKind::GeminiByok]);

        // Auto always puts free_priority first
        cfg.active_provider = ProviderKind::Auto;
        assert_eq!(build_translate_chain(&cfg), ProviderKind::FREE_POOL.to_vec());
    }

    #[tokio::test]
    async fn failover_skips_cooled_429_provider_and_keeps_cache_isolated() {
        let mut cfg = AppConfig::default();
        cfg.active_provider = ProviderKind::GeminiByok;
        cfg.profiles.gemini.api_key = "AIza1".into();
        cfg.failover.to_other_byok = false;

        let gem_mock = Arc::new(MockProvider::failing("gem", FailureKind::RateLimited));
        let google_mock = Arc::new(MockProvider::new("google"));
        let mut engine = TranslatorEngine::new();

        let out1 = engine
            .translate_with_builder(&cfg, "Xin chào", TargetLanguage::English, Tone::Casual, |_c, k| {
                if k == ProviderKind::GeminiByok {
                    gem_mock.clone()
                } else {
                    google_mock.clone()
                }
            })
            .await
            .unwrap();
        assert_eq!(out1.used_provider, ProviderKind::GoogleTranslate);
        assert!(out1.fallback_reason.as_deref().unwrap().contains("429"));
        assert_eq!(gem_mock.calls.load(Ordering::Relaxed), 1);

        // Second call skips Gemini immediately while cooling down.
        let out2 = engine
            .translate_with_builder(&cfg, "Xin chào", TargetLanguage::English, Tone::Casual, |_c, k| {
                if k == ProviderKind::GeminiByok {
                    gem_mock.clone()
                } else {
                    google_mock.clone()
                }
            })
            .await
            .unwrap();
        assert_eq!(out2.used_provider, ProviderKind::GoogleTranslate);
        assert_eq!(out2.cache_hits, 1);
        assert_eq!(gem_mock.calls.load(Ordering::Relaxed), 1);

        // Resetting cooldown lets a recovered Gemini translate fresh without Google cache poisoning.
        engine.health().reset_all();
        let gem_ok = Arc::new(MockProvider::new("gem_ok"));
        let out3 = engine
            .translate_with_builder(&cfg, "Xin chào", TargetLanguage::English, Tone::Casual, |_c, k| {
                if k == ProviderKind::GeminiByok {
                    gem_ok.clone()
                } else {
                    google_mock.clone()
                }
            })
            .await
            .unwrap();
        assert_eq!(out3.used_provider, ProviderKind::GeminiByok);
        assert_eq!(out3.cache_hits, 0);
        assert!(out3.translated.contains("[gem_ok:EN]"));
    }

    #[tokio::test]
    async fn rewrite_fails_over_only_among_keyed_llms() {
        let mut cfg = AppConfig::default();
        cfg.active_provider = ProviderKind::GeminiByok;
        cfg.profiles.gemini.api_key = "AIza1".into();
        cfg.profiles.openai.api_key = "sk-1".into();
        cfg.profiles.deepl.api_key = "dl:fx".into();

        assert_eq!(
            build_rewrite_chain(&cfg),
            vec![ProviderKind::GeminiByok, ProviderKind::OpenAiByok]
        );

        let health = Arc::new(ProviderHealth::new());
        let gem_fail = Arc::new(MockProvider::failing("gem", FailureKind::RateLimited));
        let oai_ok = Arc::new(MockProvider::new("oai"));

        let out = rewrite_with_builder(&cfg, &health, "mai hop", Tone::Formal, |_c, k| {
            if k == ProviderKind::GeminiByok {
                gem_fail.clone()
            } else {
                oai_ok.clone()
            }
        })
        .await
        .unwrap();
        assert_eq!(out.used_provider, ProviderKind::OpenAiByok);
        assert!(out.text.contains("[RW:oai]"));
        assert!(out.fallback_reason.as_deref().unwrap().contains("429"));
    }

    #[test]
    fn rewrite_prompt_includes_tone_and_input() {
        let formal = build_vietnamese_rewrite_prompt("mai hop nhe", Tone::Formal);
        assert!(formal.contains("lịch sự"));
        assert!(formal.contains("mai hop nhe"));
    }
}
