use crate::config::ProviderSignature;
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
}

#[async_trait]
pub trait TranslationProvider: Send + Sync {
    fn name(&self) -> &str;
    fn max_concurrency(&self) -> usize {
        4
    }
    async fn translate(&self, req: &TranslateRequest) -> Result<String>;
    /// Provider có thể dịch nhiều câu trong một lần gọi (DeepL, tab Google Translate).
    fn supports_batch(&self) -> bool {
        false
    }
    /// Dịch một lô câu, giữ nguyên thứ tự. Engine tự quay về dịch từng câu nếu lô lỗi
    /// hoặc số câu trả về không khớp.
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
            "Tính năng viết lại chỉ hỗ trợ AI provider (Gemini, OpenAI/Compatible, Ollama)."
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

/// Phần chung của mọi khóa cache trong một lần dịch (dùng `Arc` để khỏi clone
/// `ProviderSignature` - 2 `String` - cho từng câu).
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
    input
        .split('\n')
        .map(split_sentences_safe)
        .collect()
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
}

impl Default for TranslatorEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TranslatorEngine {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            last_segments: Vec::new(),
        }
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

    /// Translates incrementally: unchanged segments are served from bounded cache;
    /// edited earlier segments trigger autocheck; uncached segments translate in parallel
    /// while preserving original paragraph (`\n`) structure.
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
        // Mỗi câu chỉ được clone đúng một lần (vào khóa); khóa dùng lại cho cả lượt tra cứu
        // lẫn lượt ghép kết quả.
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

        // 1) Lô: một lần gọi cho tất cả câu còn thiếu (nếu provider hỗ trợ).
        if provider.supports_batch() && missing.len() >= 2 {
            let texts: Vec<String> = missing.iter().map(|k| k.segment.clone()).collect();
            match provider.translate_batch(&texts, target_lang, tone).await {
                Ok(out) if out.len() == missing.len() && out.iter().all(|t| !t.trim().is_empty()) => {
                    for (key, translated) in missing.drain(..).zip(out) {
                        self.insert_cache(key, translated);
                    }
                }
                Ok(out) => tracing::warn!(
                    "Dịch theo lô trả về {} kết quả cho {} câu; chuyển sang dịch từng câu",
                    out.len(),
                    missing.len()
                ),
                Err(e) if e.is::<crate::http::RateLimitedError>() => return Err(e),
                Err(e) => tracing::warn!("Dịch theo lô lỗi ({e}); chuyển sang dịch từng câu"),
            }
        }

        // 2) Từng câu, song song có giới hạn (đường dự phòng / provider không hỗ trợ lô).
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
                        .map_err(|e| anyhow::anyhow!("Semaphore lỗi: {e}"))?;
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
                let (key, translated) = res.map_err(|e| anyhow::anyhow!("Task dịch lỗi: {e}"))??;
                self.insert_cache(key, translated);
            }
        }

        // Tiếng Trung/Nhật không dùng dấu cách giữa các câu.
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
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProviderKind;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct MockProvider {
        tag: String,
        delay_ms: u64,
        calls: AtomicUsize,
    }

    impl MockProvider {
        fn new(tag: &str) -> Self {
            Self {
                tag: tag.to_string(),
                delay_ms: 0,
                calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl TranslationProvider for MockProvider {
        fn name(&self) -> &str {
            "mock"
        }
        async fn translate(&self, req: &TranslateRequest) -> Result<String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if self.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
            }
            Ok(format!("[{}:{}] {}", self.tag, req.target_lang.code(), req.text))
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
        let p1_raw = Arc::new(MockProvider::new("gem"));
        let p1: Arc<dyn TranslationProvider> = p1_raw.clone();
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

    #[tokio::test]
    async fn translates_multiple_sentences_in_parallel() {
        let provider: Arc<dyn TranslationProvider> = Arc::new(MockProvider {
            tag: "par".to_string(),
            delay_ms: 40,
            calls: AtomicUsize::new(0),
        });
        let mut engine = TranslatorEngine::new();
        let s = sig(ProviderKind::GeminiByok, "m");
        let start = std::time::Instant::now();
        let out = engine
            .translate_incremental(
                &provider,
                &s,
                "Câu một. Câu hai. Câu ba. Câu bốn.",
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap();
        let elapsed = start.elapsed();
        assert_eq!(out.total_segments, 4);
        assert!(elapsed < Duration::from_millis(130), "elapsed: {:?}", elapsed);
    }

    struct BatchProvider {
        batch_calls: AtomicUsize,
        single_calls: AtomicUsize,
        broken: bool,
    }

    #[async_trait]
    impl TranslationProvider for BatchProvider {
        fn name(&self) -> &str {
            "batch"
        }
        async fn translate(&self, req: &TranslateRequest) -> Result<String> {
            self.single_calls.fetch_add(1, Ordering::SeqCst);
            Ok(format!("S:{}", req.text))
        }
        fn supports_batch(&self) -> bool {
            true
        }
        async fn translate_batch(
            &self,
            texts: &[String],
            _target_lang: TargetLanguage,
            _tone: Tone,
        ) -> Result<Vec<String>> {
            self.batch_calls.fetch_add(1, Ordering::SeqCst);
            let mut out: Vec<String> = texts.iter().map(|t| format!("B:{t}")).collect();
            if self.broken {
                out.pop();
            }
            Ok(out)
        }
    }

    #[tokio::test]
    async fn batch_provider_translates_missing_segments_in_one_call() {
        let raw = Arc::new(BatchProvider {
            batch_calls: AtomicUsize::new(0),
            single_calls: AtomicUsize::new(0),
            broken: false,
        });
        let provider: Arc<dyn TranslationProvider> = raw.clone();
        let mut engine = TranslatorEngine::new();
        let s = sig(ProviderKind::DeepLByok, "EN-US");
        let out = engine
            .translate_incremental(&provider, &s, "Một. Hai. Ba.", TargetLanguage::English, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(out.translated, "B:Một. B:Hai. B:Ba.");
        assert_eq!(raw.batch_calls.load(Ordering::SeqCst), 1);
        assert_eq!(raw.single_calls.load(Ordering::SeqCst), 0);

        // Sửa một câu: chỉ 1 câu thiếu -> không cần gọi lô, chỉ dịch đúng câu đó.
        let out = engine
            .translate_incremental(&provider, &s, "Một. Bốn. Ba.", TargetLanguage::English, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(out.translated, "B:Một. S:Bốn. B:Ba.");
        assert_eq!(out.cache_hits, 2);
        assert_eq!(raw.batch_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn falls_back_to_per_segment_when_batch_result_mismatches() {
        let raw = Arc::new(BatchProvider {
            batch_calls: AtomicUsize::new(0),
            single_calls: AtomicUsize::new(0),
            broken: true,
        });
        let provider: Arc<dyn TranslationProvider> = raw.clone();
        let mut engine = TranslatorEngine::new();
        let s = sig(ProviderKind::GoogleTranslate, "direct");
        let out = engine
            .translate_incremental(&provider, &s, "Một. Hai. Ba.", TargetLanguage::English, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(out.translated, "S:Một. S:Hai. S:Ba.");
        assert_eq!(raw.batch_calls.load(Ordering::SeqCst), 1);
        assert_eq!(raw.single_calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn cjk_targets_join_sentences_without_space() {
        let provider: Arc<dyn TranslationProvider> = Arc::new(MockProvider::new("c"));
        let mut engine = TranslatorEngine::new();
        let s = sig(ProviderKind::GeminiByok, "m");
        let zh = engine
            .translate_incremental(&provider, &s, "Một. Hai.", TargetLanguage::Chinese, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(zh.translated, "[c:ZH] Một.[c:ZH] Hai.");
        let en = engine
            .translate_incremental(&provider, &s, "Một. Hai.", TargetLanguage::English, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(en.translated, "[c:EN] Một. [c:EN] Hai.");
    }

    #[tokio::test]
    async fn duplicate_sentences_are_translated_once() {
        let raw = Arc::new(MockProvider::new("d"));
        let provider: Arc<dyn TranslationProvider> = raw.clone();
        let mut engine = TranslatorEngine::new();
        let s = sig(ProviderKind::GeminiByok, "m");
        let out = engine
            .translate_incremental(&provider, &s, "Vâng. Vâng. Vâng.", TargetLanguage::English, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(out.total_segments, 3);
        assert_eq!(raw.calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn rewrite_prompt_includes_tone_and_input() {
        let formal = build_vietnamese_rewrite_prompt("mai hop nhe", Tone::Formal);
        assert!(formal.contains("lịch sự"));
        assert!(formal.contains("mai hop nhe"));

        let casual = build_vietnamese_rewrite_prompt("mai hop nhe", Tone::Casual);
        assert!(casual.contains("tự nhiên"));
    }
}
