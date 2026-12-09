use crate::{TargetLanguage, Tone};
use anyhow::Result;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Arc;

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
    async fn translate(&self, req: &TranslateRequest) -> Result<String>;
}

/// Splits Vietnamese input into stable segments (lines / sentences) for incremental autocheck.
pub fn split_segments(input: &str) -> Vec<String> {
    let mut segments = Vec::new();
    for line in input.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut current = String::new();
        for ch in trimmed.chars() {
            current.push(ch);
            if matches!(ch, '.' | '!' | '?') {
                let s = current.trim().to_string();
                if !s.is_empty() {
                    segments.push(s);
                }
                current.clear();
            }
        }
        let rem = current.trim().to_string();
        if !rem.is_empty() {
            segments.push(rem);
        }
    }
    segments
}

pub struct TranslatorEngine {
    cache: HashMap<(TargetLanguage, Tone, String), String>,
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
            last_segments: Vec::new(),
        }
    }

    pub fn clear_session(&mut self) {
        self.last_segments.clear();
    }

    /// Translates incrementally: unchanged segments are served from cache;
    /// edited earlier segments trigger automatic re-translation (autocheck).
    pub async fn translate_incremental(
        &mut self,
        provider: &Arc<dyn TranslationProvider>,
        input: &str,
        target_lang: TargetLanguage,
        tone: Tone,
    ) -> Result<EngineOutput> {
        let segments = split_segments(input);
        let mut outputs = Vec::with_capacity(segments.len());
        let mut cache_hits = 0usize;
        let mut retranslated_indices = Vec::new();

        for (idx, seg) in segments.iter().enumerate() {
            let key = (target_lang, tone, seg.clone());
            if let Some(cached) = self.cache.get(&key) {
                cache_hits += 1;
                outputs.push(cached.clone());
            } else {
                if idx < self.last_segments.len() && self.last_segments[idx] != *seg {
                    retranslated_indices.push(idx + 1);
                }
                let req = TranslateRequest {
                    text: seg.clone(),
                    target_lang,
                    tone,
                };
                let tr = provider.translate(&req).await?;
                self.cache.insert(key, tr.clone());
                outputs.push(tr);
            }
        }

        self.last_segments = segments.clone();

        Ok(EngineOutput {
            translated: outputs.join(" "),
            cache_hits,
            total_segments: segments.len(),
            retranslated_indices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockProvider;

    #[async_trait]
    impl TranslationProvider for MockProvider {
        fn name(&self) -> &str {
            "mock"
        }
        async fn translate(&self, req: &TranslateRequest) -> Result<String> {
            Ok(format!("[{}] {}", req.target_lang.code(), req.text))
        }
    }

    #[test]
    fn splits_sentences_cleanly() {
        let segs = split_segments("Xin chào. Cuộc họp lúc 14h! Cảm ơn");
        assert_eq!(segs, vec!["Xin chào.", "Cuộc họp lúc 14h!", "Cảm ơn"]);
    }

    #[test]
    fn autocheck_detects_edited_earlier_sentence() {
        let rt = tokio_test_runtime();
        let provider: Arc<dyn TranslationProvider> = Arc::new(MockProvider);
        let mut engine = TranslatorEngine::new();

        let first = rt
            .block_on(engine.translate_incremental(
                &provider,
                "Xin chào. Hẹn 14h.",
                TargetLanguage::English,
                Tone::Casual,
            ))
            .unwrap();
        assert_eq!(first.cache_hits, 0);

        let edited = rt
            .block_on(engine.translate_incremental(
                &provider,
                "Xin chào mọi người. Hẹn 14h.",
                TargetLanguage::English,
                Tone::Casual,
            ))
            .unwrap();
        assert_eq!(edited.cache_hits, 1);
        assert_eq!(edited.retranslated_indices, vec![1]);
    }

    fn tokio_test_runtime() -> SimpleExecutor {
        SimpleExecutor
    }

    struct SimpleExecutor;
    impl SimpleExecutor {
        fn block_on<F: std::future::Future>(&self, fut: F) -> F::Output {
            use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
            fn noop(_: *const ()) {}
            fn clone(p: *const ()) -> RawWaker { RawWaker::new(p, &VTABLE) }
            static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
            let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
            let mut cx = Context::from_waker(&waker);
            let mut fut = Box::pin(fut);
            loop {
                if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                    return v;
                }
            }
        }
    }
}
