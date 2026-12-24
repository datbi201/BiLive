//! Shared JSON-array batching and reasoning-tag cleanup for LLM providers (Gemini & OpenAI).

use crate::{TargetLanguage, Tone};
use anyhow::{anyhow, Result};
use regex::Regex;
use std::sync::LazyLock;

static THINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<think(?:\s[^>]*)?>.*?</think\s*>").unwrap());

/// Strips `<think>...</think>` reasoning blocks and outer Markdown code fences from LLM output.
pub fn strip_think_and_fences(raw: &str) -> String {
    let no_think = THINK_RE.replace_all(raw, "");
    let trimmed = no_think.trim();
    if let Some(rest) = trimmed.strip_prefix("```json") {
        if let Some(inner) = rest.strip_suffix("```") {
            return inner.trim().to_string();
        }
    }
    if let Some(rest) = trimmed.strip_prefix("```") {
        if let Some(inner) = rest.strip_suffix("```") {
            return inner.trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Builds the system instruction for translating a JSON array of Vietnamese segments in one call.
pub fn build_batch_system_prompt(target_lang: TargetLanguage, tone: Tone) -> String {
    format!(
        "You are a professional translator. Translate the given JSON array of Vietnamese strings into {} using a {}. \
         Return ONLY a valid JSON array of strings of the exact same length and exact same order, with no markdown fences, quotes outside JSON, or explanations.",
        target_lang.prompt_name(),
        tone.prompt_instruction()
    )
}

/// Parses an LLM JSON-array batch translation response, validating exact segment count.
pub fn parse_batch_json_array(raw: &str, expected_len: usize) -> Result<Vec<String>> {
    let cleaned = strip_think_and_fences(raw);
    let parsed: Vec<String> = serde_json::from_str(&cleaned)
        .map_err(|e| anyhow!("LLM không trả về JSON array hợp lệ: {e}"))?;
    if parsed.len() != expected_len {
        return Err(anyhow!(
            "LLM trả về {} mục cho {} câu",
            parsed.len(),
            expected_len
        ));
    }
    Ok(parsed.into_iter().map(|s| s.trim().to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_think_blocks_and_json_fences() {
        let raw = "<think>planning...</think>\n```json\n[\"Hello\", \"World\"]\n```";
        assert_eq!(
            parse_batch_json_array(raw, 2).unwrap(),
            vec!["Hello", "World"]
        );
        assert_eq!(strip_think_and_fences("<think>x</think>  Hi  "), "Hi");
    }

    #[test]
    fn rejects_mismatched_length_or_invalid_json() {
        assert!(parse_batch_json_array("[\"Only one\"]", 2).is_err());
        assert!(parse_batch_json_array("not json", 1).is_err());
    }
}
