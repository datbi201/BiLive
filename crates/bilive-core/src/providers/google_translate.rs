//! Multi-endpoint keyless Google Translate provider with per-endpoint cooldown rotation.
//!
//! Endpoint order puts resilient endpoints that pass live checks first and places
//! `/translate_a/single?client=gtx` last because Google rate-limits it aggressively (HTTP 429):
//! 1. `google_web_gtx`: `POST translate.googleapis.com/translate_a/t?client=gtx&format=text`
//! 2. `google_web_chrome_ext`: `POST translate.googleapis.com/translate_a/t?client=dict-chrome-ex`
//! 3. `google_chrome_html`: `POST translate-pa.googleapis.com/v1/translateHtml` (key auto-refresh)
//! 4. `google_rpc`: `POST translate.google.com/_/TranslateWebserverUi/data/batchexecute?rpcids=MkEWBc`
//! 5. `google_single_post`: `POST translate.googleapis.com/translate_a/single?client=gtx&dt=t&dj=1`

use crate::diag_log;
use crate::engine::{TranslateRequest, TranslationProvider};
use crate::failover::ProviderHealth;
use crate::http::{classify_anyhow_error, is_html_challenge, send_classified, web_client, FailureKind, ServiceError};
use crate::lang;
use crate::{TargetLanguage, Tone};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use regex::Regex;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use std::sync::{Arc, LazyLock};
use tokio::sync::Mutex;

const GOOGLE_T_ENDPOINT: &str = "https://translate.googleapis.com/translate_a/t";
const GOOGLE_SINGLE_ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";
const GOOGLE_RPC_ENDPOINT: &str =
    "https://translate.google.com/_/TranslateWebserverUi/data/batchexecute?rpcids=MkEWBc";
const CHROME_LOADER_URL: &str = "https://translate.googleapis.com/translate_a/element.js?cb=_";
const CHROME_HOSTS: [&str; 2] = [
    "translate-pa.googleapis.com",
    "translate-pa.us.rep.googleapis.com",
];
const CHROME_PATH: &str = "/v1/translateHtml";
const MAX_SINGLE_BATCH_CHARS: usize = 1600;
const MAX_ARRAY_BATCH_ITEMS: usize = 50;
const MAX_RPC_BATCH_ITEMS: usize = 40;

static CHROME_CACHED_KEY: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));
static MAIN_SCRIPT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https://translate\.googleapis\.com/_/translate_http/_/js/[^"'\\\s]+"#).unwrap()
});
static API_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"AIza[0-9A-Za-z_\-]{35}").unwrap());

/// Individual keyless Google sub-endpoint identifiers tracked separately in `ProviderHealth`.
pub const GOOGLE_SUB_ENDPOINTS: &[&str] = &[
    "google_web_gtx",
    "google_web_chrome_ext",
    "google_chrome_html",
    "google_rpc",
    "google_single_post",
];

pub fn google_sub_label(id: &str) -> &'static str {
    match id {
        "google_web_gtx" => "Google Web (gtx)",
        "google_web_chrome_ext" => "Google Web (chrome-ex)",
        "google_chrome_html" => "Google Chrome (HTML)",
        "google_rpc" => "Google RPC (MkEWBc)",
        "google_single_post" => "Google Single (POST)",
        _ => "Google Translate",
    }
}

enum CustomMode<'a> {
    None,
    DirectSingle(&'a str),
    CustomProxy(&'a str),
}

pub struct GoogleTranslateProvider {
    client: Client,
    endpoint: String,
    health: Arc<ProviderHealth>,
    cooldown_secs_429: u64,
    last_used_endpoint: Mutex<Option<String>>,
}

impl GoogleTranslateProvider {
    pub fn new(endpoint: String, health: Arc<ProviderHealth>, cooldown_secs_429: u64) -> Self {
        Self {
            client: web_client(),
            endpoint: endpoint.trim().to_string(),
            health,
            cooldown_secs_429: cooldown_secs_429.clamp(10, 600),
            last_used_endpoint: Mutex::new(None),
        }
    }

    pub fn last_sub_endpoint_label(&self) -> Option<&'static str> {
        self.last_used_endpoint
            .try_lock()
            .ok()
            .and_then(|g| g.as_deref().map(google_sub_label))
    }

    fn custom_mode(&self) -> CustomMode<'_> {
        let ep = self.endpoint.as_str();
        if ep.is_empty() {
            CustomMode::None
        } else if ep.contains("translate_a/single") {
            CustomMode::DirectSingle(ep)
        } else {
            CustomMode::CustomProxy(ep)
        }
    }

    async fn set_last_used(&self, sub_id: &str) {
        *self.last_used_endpoint.lock().await = Some(sub_id.to_string());
    }

    async fn translate_batch_via_rotation(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
    ) -> Result<Vec<String>> {
        match self.custom_mode() {
            CustomMode::DirectSingle(url) => {
                let res = self.translate_single_post(url, "google_custom_single", texts, target_lang).await;
                if res.is_ok() {
                    self.set_last_used("google_single_post").await;
                }
                return res;
            }
            CustomMode::CustomProxy(url) => {
                let mut out = Vec::with_capacity(texts.len());
                for text in texts {
                    out.push(self.translate_custom_proxy(url, text, target_lang).await?);
                }
                return Ok(out);
            }
            CustomMode::None => {}
        }

        let candidates: Vec<String> = GOOGLE_SUB_ENDPOINTS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let ordered = self.health.order_candidates(&candidates);
        let mut last_err: Option<ServiceError> = None;

        for (sub_id, _was_cooling) in ordered {
            let res = match sub_id.as_str() {
                "google_web_gtx" => {
                    self.translate_a_t("google_web_gtx", "gtx", true, texts, target_lang)
                        .await
                }
                "google_web_chrome_ext" => {
                    self.translate_a_t(
                        "google_web_chrome_ext",
                        "dict-chrome-ex",
                        false,
                        texts,
                        target_lang,
                    )
                    .await
                }
                "google_chrome_html" => self.translate_chrome_html(texts, target_lang).await,
                "google_rpc" => self.translate_rpc_batch(texts, target_lang).await,
                "google_single_post" => {
                    self.translate_single_post(
                        GOOGLE_SINGLE_ENDPOINT,
                        "google_single_post",
                        texts,
                        target_lang,
                    )
                    .await
                }
                _ => continue,
            };

            match res {
                Ok(out) => {
                    self.health.record_success(&sub_id);
                    self.set_last_used(&sub_id).await;
                    if let Some(prev) = &last_err {
                        diag_log::record_event(
                            "FAILOVER",
                            &format!(
                                "google_sub={} -> {} reason={}",
                                prev.provider,
                                sub_id,
                                prev.short_reason()
                            ),
                        );
                    }
                    return Ok(out);
                }
                Err(e) => {
                    let se = classify_anyhow_error(&sub_id, &e);
                    if se.kind.should_failover() {
                        self.health
                            .record_failure(&sub_id, &se, self.cooldown_secs_429);
                    }
                    last_err = Some(se);
                }
            }
        }

        Err(anyhow::Error::new(last_err.unwrap_or_else(|| {
            ServiceError::new(
                FailureKind::RateLimited,
                "google",
                "Tất cả endpoint Google Translate miễn phí đều đang bận.",
            )
        })))
    }

    async fn translate_a_t(
        &self,
        sub_id: &str,
        client_tag: &str,
        include_format_text: bool,
        texts: &[String],
        target_lang: TargetLanguage,
    ) -> Result<Vec<String>> {
        let tl = lang::to_google(target_lang);
        let mut results = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(MAX_ARRAY_BATCH_ITEMS) {
            let url = if include_format_text {
                format!("{GOOGLE_T_ENDPOINT}?client={client_tag}&sl=vi&tl={tl}&format=text")
            } else {
                format!("{GOOGLE_T_ENDPOINT}?client={client_tag}&sl=vi&tl={tl}")
            };
            let form: Vec<(&str, &str)> = chunk.iter().map(|t| ("q", t.as_str())).collect();
            let rb = self.client.post(&url).form(&form);
            let raw = send_classified(sub_id, rb).await?.text().await?;
            results.extend(parse_translate_a_t_response(sub_id, &raw, chunk.len())?);
        }
        Ok(results)
    }

    async fn translate_chrome_html(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
    ) -> Result<Vec<String>> {
        let tl = lang::to_google(target_lang);
        let mut key = CHROME_CACHED_KEY.lock().await.clone();
        if key.is_empty() {
            key = fetch_and_cache_chrome_key(&self.client, "").await?;
        }

        let mut results = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(MAX_ARRAY_BATCH_ITEMS) {
            let escaped: Vec<String> = chunk
                .iter()
                .map(|t| html_escape::encode_text(t).into_owned())
                .collect();
            let payload = json!([[escaped, "vi", tl], "te_lib"]).to_string();

            let (mut status, mut body) = post_chrome_with_fallback(&self.client, &payload, &key).await?;
            if is_chrome_key_refusal(status, &body) {
                let fresh = fetch_and_cache_chrome_key(&self.client, &key).await?;
                if fresh != key {
                    key = fresh;
                    let retry_res = post_chrome_with_fallback(&self.client, &payload, &key).await?;
                    status = retry_res.0;
                    body = retry_res.1;
                }
            }
            if !status.is_success() {
                return Err(anyhow::Error::new(
                    crate::http::classify_http_status("google_chrome_html", status, None, ""),
                ));
            }
            results.extend(parse_chrome_html_response(&body, chunk.len())?);
        }
        Ok(results)
    }

    async fn translate_rpc_batch(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
    ) -> Result<Vec<String>> {
        let tl = lang::to_google(target_lang);
        let mut results = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(MAX_RPC_BATCH_ITEMS) {
            let calls: Vec<Value> = chunk
                .iter()
                .enumerate()
                .map(|(i, piece)| {
                    let inner = json!([[piece, "vi", tl, 1], []]).to_string();
                    json!(["MkEWBc", inner, Value::Null, (i + 1).to_string()])
                })
                .collect();
            let freq = json!([calls]).to_string();
            let rb = self
                .client
                .post(GOOGLE_RPC_ENDPOINT)
                .form(&[("f.req", freq.as_str())]);
            let body = send_classified("google_rpc", rb).await?.text().await?;
            results.extend(parse_rpc_response(&body, chunk.len())?);
        }
        Ok(results)
    }

    async fn translate_single_post(
        &self,
        url: &str,
        sub_id: &str,
        texts: &[String],
        target_lang: TargetLanguage,
    ) -> Result<Vec<String>> {
        let tl = lang::to_google(target_lang);
        let mut all = Vec::with_capacity(texts.len());
        for group in group_by_chars(texts, MAX_SINGLE_BATCH_CHARS) {
            let joined = group.join("\n");
            let rb = self
                .client
                .post(format!("{url}?client=gtx&dt=t&dj=1&ie=UTF-8&oe=UTF-8&sl=vi&tl={tl}"))
                .form(&[("q", joined.as_str())]);
            let raw = send_classified(sub_id, rb).await?.text().await?;
            let out = parse_direct_single_response(sub_id, &raw)?;
            let lines: Vec<String> = out.split('\n').map(|l| l.trim().to_string()).collect();
            if lines.len() != group.len() {
                return Err(anyhow::Error::new(ServiceError::new(
                    FailureKind::InvalidResponse,
                    sub_id,
                    format!("Google Single trả về {} dòng cho {} câu", lines.len(), group.len()),
                )));
            }
            all.extend(lines);
        }
        Ok(all)
    }

    async fn translate_custom_proxy(
        &self,
        url: &str,
        text: &str,
        target_lang: TargetLanguage,
    ) -> Result<String> {
        let tl = lang::to_google(target_lang);
        let body = json!({
            "text": text,
            "source_lang": "vi",
            "target_lang": tl,
        });
        let rb = self.client.post(url).json(&body);
        let raw = send_classified("google_custom_proxy", rb).await?.text().await?;
        parse_custom_api_response(&raw)
    }
}

fn is_chrome_key_refusal(status: StatusCode, body: &str) -> bool {
    status == StatusCode::FORBIDDEN
        || status == StatusCode::UNAUTHORIZED
        || (status == StatusCode::BAD_REQUEST && body.contains("API_KEY_"))
}

async fn post_chrome_with_fallback(
    http: &Client,
    payload: &str,
    key: &str,
) -> Result<(StatusCode, String)> {
    match post_chrome_host(http, CHROME_HOSTS[0], payload, key).await {
        Ok((st, body)) if st.as_u16() < 500 => Ok((st, body)),
        _ => post_chrome_host(http, CHROME_HOSTS[1], payload, key).await,
    }
}

async fn post_chrome_host(
    http: &Client,
    host: &str,
    payload: &str,
    key: &str,
) -> Result<(StatusCode, String)> {
    let url = format!("https://{host}{CHROME_PATH}");
    let resp = http
        .post(&url)
        .header("Content-Type", "application/json+protobuf")
        .header("X-Goog-API-Key", key)
        .body(payload.to_string())
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    Ok((status, body))
}

async fn fetch_and_cache_chrome_key(http: &Client, refused: &str) -> Result<String> {
    let mut guard = CHROME_CACHED_KEY.lock().await;
    if !guard.is_empty() && guard.as_str() != refused {
        return Ok(guard.clone());
    }

    let loader = send_classified("google_chrome_html", http.get(CHROME_LOADER_URL))
        .await?
        .text()
        .await?;
    let unescaped = loader.replace(r"\/", "/").replace(r"\u003d", "=");
    let main_url = MAIN_SCRIPT_RE
        .find(&unescaped)
        .ok_or_else(|| anyhow!("Không tìm thấy script chính trong Google translate element."))?
        .as_str()
        .to_string();

    let main_js = send_classified("google_chrome_html", http.get(&main_url))
        .await?
        .text()
        .await?;
    let path_pos = main_js.find("translateHtml");

    let mut keys: Vec<(String, usize)> = API_KEY_RE
        .find_iter(&main_js)
        .map(|m| (m.as_str().to_string(), m.start()))
        .collect();
    if keys.is_empty() {
        return Err(anyhow!("Không tìm thấy key trong Google Chrome translate script."));
    }
    keys.sort_by_key(|(_, idx)| match path_pos {
        Some(p) if *idx > p => *idx - p,
        _ => usize::MAX,
    });
    let chosen = keys
        .iter()
        .map(|(k, _)| k.as_str())
        .find(|k| *k != refused)
        .unwrap_or(&keys[0].0)
        .to_string();

    *guard = chosen.clone();
    Ok(chosen)
}

/// Parses `translate_a/t` JSON responses (either `["..."]` or `[["...", "src"]]`).
pub fn parse_translate_a_t_response(
    sub_id: &str,
    raw: &str,
    expected_len: usize,
) -> Result<Vec<String>> {
    if is_html_challenge(raw) {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::RateLimited,
            sub_id,
            "Google Translate trả về trang xác minh thay vì JSON.",
        )));
    }
    let root: Value = serde_json::from_str(raw).map_err(|e| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            sub_id,
            format!("Phản hồi {sub_id} không hợp lệ: {e}"),
        ))
    })?;
    let arr = root.as_array().ok_or_else(|| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            sub_id,
            format!("{sub_id} không trả về mảng JSON."),
        ))
    })?;
    if arr.len() != expected_len {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            sub_id,
            format!("{sub_id} trả về {} kết quả cho {} câu.", arr.len(), expected_len),
        )));
    }

    let mut out = Vec::with_capacity(expected_len);
    for item in arr {
        let s = if let Some(pair) = item.as_array() {
            pair.first().and_then(|v| v.as_str()).unwrap_or("")
        } else {
            item.as_str().unwrap_or("")
        };
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(anyhow::Error::new(ServiceError::new(
                FailureKind::InvalidResponse,
                sub_id,
                format!("{sub_id} trả về bản dịch rỗng."),
            )));
        }
        out.push(trimmed.to_string());
    }
    Ok(out)
}

/// Parses `translate-pa.googleapis.com/v1/translateHtml` JSON responses.
pub fn parse_chrome_html_response(raw: &str, expected_len: usize) -> Result<Vec<String>> {
    let root: Value = serde_json::from_str(raw).map_err(|e| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "google_chrome_html",
            format!("Phản hồi Google Chrome không hợp lệ: {e}"),
        ))
    })?;
    let arr = root
        .get(0)
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            anyhow::Error::new(ServiceError::new(
                FailureKind::InvalidResponse,
                "google_chrome_html",
                "Google Chrome không trả về dữ liệu hợp lệ.",
            ))
        })?;
    if arr.len() != expected_len {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "google_chrome_html",
            format!("Google Chrome trả về {} kết quả cho {} câu.", arr.len(), expected_len),
        )));
    }
    let mut out = Vec::with_capacity(expected_len);
    for item in arr {
        let raw_text = item.as_str().unwrap_or("");
        let decoded = html_escape::decode_html_entities(raw_text).trim().to_string();
        if decoded.is_empty() {
            return Err(anyhow::Error::new(ServiceError::new(
                FailureKind::InvalidResponse,
                "google_chrome_html",
                "Google Chrome trả về bản dịch rỗng.",
            )));
        }
        out.push(decoded);
    }
    Ok(out)
}

/// Parses `batchexecute?rpcids=MkEWBc` responses into ordered translations.
pub fn parse_rpc_response(body: &str, expected_len: usize) -> Result<Vec<String>> {
    if is_html_challenge(body) {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::RateLimited,
            "google_rpc",
            "Google RPC trả về trang xác minh.",
        )));
    }
    let start = body.find('[').ok_or_else(|| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "google_rpc",
            "Google RPC phản hồi không đúng định dạng.",
        ))
    })?;
    let root: Value = serde_json::from_str(&body[start..]).map_err(|e| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "google_rpc",
            format!("Google RPC JSON lỗi: {e}"),
        ))
    })?;
    let entries = root.as_array().ok_or_else(|| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            "google_rpc",
            "Google RPC không phải mảng JSON.",
        ))
    })?;

    let mut answers: Vec<Option<String>> = vec![None; expected_len];
    for entry in entries {
        let Some(arr) = entry.as_array() else { continue };
        if arr.len() < 7 || arr[0].as_str() != Some("wrb.fr") {
            continue;
        }
        let Some(tag) = arr[6].as_str() else { continue };
        let Ok(pos) = tag.parse::<usize>() else { continue };
        if pos < 1 || pos > expected_len {
            continue;
        }
        if let Some(payload_str) = arr[2].as_str() {
            if let Ok(parsed) = parse_rpc_single(payload_str) {
                answers[pos - 1] = Some(parsed);
            }
        }
    }

    let mut out = Vec::with_capacity(expected_len);
    for ans in answers {
        match ans {
            Some(text) if !text.trim().is_empty() => out.push(text.trim().to_string()),
            _ => {
                return Err(anyhow::Error::new(ServiceError::new(
                    FailureKind::InvalidResponse,
                    "google_rpc",
                    "Google RPC thiếu một hoặc nhiều câu dịch.",
                )));
            }
        }
    }
    Ok(out)
}

fn parse_rpc_single(data: &str) -> Result<String> {
    let root: Value = serde_json::from_str(data)?;
    let result = &root[1][0][0];
    if let Some(sentences) = result.get(5).and_then(|v| v.as_array()) {
        let parts: Vec<&str> = sentences
            .iter()
            .filter_map(|s| s.get(0).and_then(|v| v.as_str()))
            .collect();
        let mut joined = String::new();
        for p in parts {
            let part = p.trim();
            if part.is_empty() {
                continue;
            }
            if let (Some(last), Some(first)) = (joined.chars().last(), part.chars().next()) {
                if !is_cjk_char(last) && !is_cjk_char(first) {
                    joined.push(' ');
                }
            }
            joined.push_str(part);
        }
        if !joined.is_empty() {
            return Ok(joined);
        }
    }
    result
        .get(0)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow!("Google RPC thiếu chuỗi dịch"))
}

fn is_cjk_char(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
}

fn parse_direct_single_response(sub_id: &str, raw: &str) -> Result<String> {
    if is_html_challenge(raw) {
        return Err(anyhow::Error::new(ServiceError::new(
            FailureKind::RateLimited,
            sub_id,
            "Google Translate trả về trang xác minh thay vì JSON.",
        )));
    }
    let val: Value = serde_json::from_str(raw).map_err(|e| {
        anyhow::Error::new(ServiceError::new(
            FailureKind::InvalidResponse,
            sub_id,
            format!("Phản hồi Google Single không hợp lệ: {e}"),
        ))
    })?;

    if let Some(sentences) = val.get("sentences").and_then(|v| v.as_array()) {
        let joined: String = sentences
            .iter()
            .filter_map(|s| s.get("trans").and_then(|t| t.as_str()))
            .collect();
        let trimmed = joined.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }

    if let Some(outer) = val.as_array().and_then(|a| a.first()).and_then(|v| v.as_array()) {
        let joined: String = outer
            .iter()
            .filter_map(|seg| seg.as_array()?.first()?.as_str())
            .collect();
        let trimmed = joined.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }

    Err(anyhow::Error::new(ServiceError::new(
        FailureKind::InvalidResponse,
        sub_id,
        "Google Single không trả về kết quả dịch.",
    )))
}

fn parse_custom_api_response(raw: &str) -> Result<String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| anyhow!("Phản hồi proxy Google Translate không hợp lệ: {e}"))?;
    let data = val
        .get("data")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if data.is_empty() {
        return Err(anyhow!("Proxy Google Translate không trả về trường 'data'."));
    }
    Ok(data.to_string())
}

fn group_by_chars(texts: &[String], max_chars: usize) -> Vec<&[String]> {
    let mut groups = Vec::new();
    let mut start = 0usize;
    let mut chars = 0usize;
    for (i, t) in texts.iter().enumerate() {
        let len = t.chars().count() + 1;
        if i > start && chars + len > max_chars {
            groups.push(&texts[start..i]);
            start = i;
            chars = 0;
        }
        chars += len;
    }
    if start < texts.len() {
        groups.push(&texts[start..]);
    }
    groups
}

#[async_trait]
impl TranslationProvider for GoogleTranslateProvider {
    fn name(&self) -> &str {
        "Google Translate"
    }

    fn active_label(&self) -> String {
        self.last_sub_endpoint_label()
            .unwrap_or("Google Translate")
            .to_string()
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let mut out = self
            .translate_batch_via_rotation(std::slice::from_ref(&req.text), req.target_lang)
            .await?;
        out.pop().ok_or_else(|| {
            anyhow::Error::new(ServiceError::new(
                FailureKind::InvalidResponse,
                "google",
                "Google Translate không trả về kết quả.",
            ))
        })
    }

    fn supports_batch(&self) -> bool {
        true
    }

    async fn translate_batch(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
        _tone: Tone,
    ) -> Result<Vec<String>> {
        self.translate_batch_via_rotation(texts, target_lang).await
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["Google Multi-Endpoint (5 đường dự phòng)".to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_translate_a_t_string_and_pair_shapes() {
        assert_eq!(
            parse_translate_a_t_response("google_web_gtx", r#"["Привет","Мир"]"#, 2).unwrap(),
            vec!["Привет", "Мир"]
        );
        assert_eq!(
            parse_translate_a_t_response("google_web_chrome_ext", r#"[["Hello","vi"]]"#, 1).unwrap(),
            vec!["Hello"]
        );
        assert!(parse_translate_a_t_response("google_web_gtx", "<html>blocked</html>", 1).is_err());
        assert!(parse_translate_a_t_response("google_web_gtx", r#"["One"]"#, 2).is_err());
    }

    #[test]
    fn parses_chrome_html_and_decodes_entities() {
        let body = r#"[["Tom &amp; Jerry","5 &lt; 6"],["vi","vi"]]"#;
        assert_eq!(
            parse_chrome_html_response(body, 2).unwrap(),
            vec!["Tom & Jerry", "5 < 6"]
        );
    }

    #[test]
    fn parses_rpc_batchexecute_payload() {
        let inner = json!([
            null,
            [[[null, null, null, null, null, [["Hello", null, null, null, null], ["World"]]]]]
        ])
        .to_string();
        let envelope = format!(")]}}'\n{}", json!([["wrb.fr", "MkEWBc", inner, null, null, null, "1"]]));
        assert_eq!(parse_rpc_response(&envelope, 1).unwrap(), vec!["Hello World"]);
    }

    #[test]
    fn parses_direct_single_and_legacy_and_groups() {
        let dj1 = r#"{"sentences":[{"trans":"Hello.\n"},{"trans":"How are you?"}]}"#;
        assert_eq!(parse_direct_single_response("s", dj1).unwrap(), "Hello.\nHow are you?");

        let legacy = r#"[[["Hello.", "Xin chào."], ["Bye.", "Tạm biệt."]], null, "vi"]"#;
        assert_eq!(parse_direct_single_response("s", legacy).unwrap(), "Hello.Bye.");

        let texts: Vec<String> = ["aaaa", "bbbb", "cccc", "dddd"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(group_by_chars(&texts, 10).len(), 2);
    }

    #[tokio::test]
    async fn custom_single_endpoint_uses_post_and_surfaces_429_without_retry() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        tokio::spawn(async move {
            loop {
                if let Ok((mut stream, _)) = listener.accept().await {
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    assert!(req.starts_with("POST /translate_a/single?"));
                    let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 42\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let health = Arc::new(ProviderHealth::new());
        let provider = GoogleTranslateProvider::new(
            format!("http://127.0.0.1:{port}/translate_a/single"),
            health,
            60,
        );
        let err = provider
            .translate_batch(
                &["Câu một.".into(), "Câu hai.".into()],
                TargetLanguage::English,
                Tone::Casual,
            )
            .await
            .unwrap_err();
        let se = err.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(se.kind, FailureKind::RateLimited);
        assert_eq!(se.status, Some(429));
        assert_eq!(se.retry_after, Some(std::time::Duration::from_secs(42)));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
