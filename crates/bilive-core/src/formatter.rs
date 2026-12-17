use crate::{OutputMode, TargetLanguage};

pub fn format_bilingual(
    vietnamese: &str,
    translated: &str,
    _lang: TargetLanguage,
    mode: OutputMode,
    include_source: bool,
) -> String {
    let vi = vietnamese.trim();
    let tr = translated.trim();
    if vi.is_empty() {
        return String::new();
    }
    if tr.is_empty() {
        return vi.to_string();
    }
    // Không gồm văn bản gốc: chỉ xuất bản dịch, bỏ qua kiểu trình bày song ngữ.
    if !include_source {
        return tr.to_string();
    }
    match mode {
        OutputMode::ChatNewline => format!("{vi}\n---\n{tr}"),
        OutputMode::ChatCompact => format!("{vi}\n{tr}"),
        OutputMode::ChatSlash => format!("{vi} / {tr}"),
        OutputMode::EmailBlock => format!("{vi}\n\n---\n{tr}"),
    }
}

/// Tách phần văn bản mới được gõ thêm sau `baseline` trong ô nhập liệu đích.
/// Nếu người dùng lỡ xóa/sửa vào phần cuối của `baseline`, tự động thu gọn `baseline` về phần tiền tố chung.
pub fn extract_new_after_baseline(full_text: &str, baseline: &mut String) -> String {
    if baseline.is_empty() {
        return full_text.to_string();
    }
    if let Some(rest) = full_text.strip_prefix(baseline.as_str()) {
        return rest.to_string();
    }
    let common_bytes = baseline
        .char_indices()
        .zip(full_text.chars())
        .take_while(|((_, a), b)| a == b)
        .map(|((idx, c), _)| idx + c.len_utf8())
        .last()
        .unwrap_or(0);
    baseline.truncate(common_bytes);
    full_text[common_bytes..].to_string()
}

/// Ghép lại phần `baseline` (có sẵn trước khi mở BiLive) với nội dung thay thế (bản đã dịch hoặc bản tiếng Việt đã polish).
pub fn compose_with_baseline(baseline: &str, replacement: &str, sync_new_only: bool) -> String {
    if !sync_new_only || baseline.is_empty() {
        return replacement.to_string();
    }
    if replacement.is_empty() {
        return baseline.to_string();
    }
    if baseline.ends_with(|c: char| c.is_whitespace())
        || replacement.starts_with(|c: char| c.is_whitespace())
    {
        format!("{baseline}{replacement}")
    } else {
        format!("{baseline} {replacement}")
    }
}

/// Nối văn bản nhận từ Phần mềm B vào cuối nội dung hiện có trong ô nhập liệu.
pub fn append_voice_text(existing: &str, incoming: &str) -> String {
    let cleaned = incoming.trim_matches(|c| c == '\r' || c == '\n');
    if cleaned.trim().is_empty() {
        return existing.to_string();
    }
    if existing.is_empty() {
        return cleaned.to_string();
    }
    if existing.ends_with(|c: char| c.is_whitespace())
        || cleaned.starts_with(|c: char| c.is_whitespace())
    {
        format!("{existing}{cleaned}")
    } else {
        format!("{existing} {cleaned}")
    }
}

/// Tạo đoạn văn bản để dán vào cuối ô nhập liệu đích (thêm dấu cách đầu nếu cần).
pub fn voice_paste_suffix(existing_target: &str, incoming: &str) -> String {
    let cleaned = incoming.trim_matches(|c| c == '\r' || c == '\n');
    if cleaned.trim().is_empty() {
        return String::new();
    }
    if existing_target.is_empty()
        || existing_target.ends_with(|c: char| c.is_whitespace())
        || cleaned.starts_with(|c: char| c.is_whitespace())
    {
        cleaned.to_string()
    } else {
        format!(" {cleaned}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_chat_newline_with_horizontal_divider() {
        let out = format_bilingual(
            "Xin chào",
            "Hello",
            TargetLanguage::English,
            OutputMode::ChatNewline,
            true,
        );
        assert_eq!(out, "Xin chào\n---\nHello");
    }

    #[test]
    fn formats_chat_compact() {
        let out = format_bilingual(
            "Xin chào",
            "Hello",
            TargetLanguage::English,
            OutputMode::ChatCompact,
            true,
        );
        assert_eq!(out, "Xin chào\nHello");
    }

    #[test]
    fn formats_chat_slash() {
        let out = format_bilingual(
            "Xin chào",
            "Hello",
            TargetLanguage::English,
            OutputMode::ChatSlash,
            true,
        );
        assert_eq!(out, "Xin chào / Hello");
    }

    #[test]
    fn formats_email_block() {
        let out = format_bilingual(
            "Chào anh chị",
            "Dear colleagues",
            TargetLanguage::English,
            OutputMode::EmailBlock,
            true,
        );
        assert_eq!(out, "Chào anh chị\n\n---\nDear colleagues");
    }

    #[test]
    fn translation_only_when_source_excluded() {
        for mode in [
            OutputMode::ChatNewline,
            OutputMode::ChatCompact,
            OutputMode::ChatSlash,
            OutputMode::EmailBlock,
        ] {
            let out = format_bilingual("Xin chào", "Hello", TargetLanguage::English, mode, false);
            assert_eq!(out, "Hello");
        }
    }

    #[test]
    fn falls_back_to_source_when_no_translation_yet() {
        let out = format_bilingual("Xin chào", "", TargetLanguage::English, OutputMode::ChatSlash, false);
        assert_eq!(out, "Xin chào");
    }

    #[test]
    fn supports_ten_popular_languages() {
        assert_eq!(TargetLanguage::ALL.len(), 10);
    }

    #[test]
    fn extracts_new_text_after_baseline_and_shrinks_on_backspace() {
        let mut base = "Hi John, ".to_string();
        assert_eq!(
            extract_new_after_baseline("Hi John, hôm nay họp lúc 3h", &mut base),
            "hôm nay họp lúc 3h"
        );
        assert_eq!(base, "Hi John, ");

        // User backspaced the trailing space in baseline and typed Vietnamese
        assert_eq!(
            extract_new_after_baseline("Hi John,hôm nay", &mut base),
            "hôm nay"
        );
        assert_eq!(base, "Hi John,");

        // User cleared the entire box
        assert_eq!(extract_new_after_baseline("", &mut base), "");
        assert_eq!(base, "");
    }

    #[test]
    fn composes_with_baseline_respecting_whitespace() {
        assert_eq!(
            compose_with_baseline("Hi John, ", "let's meet at 3pm", true),
            "Hi John, let's meet at 3pm"
        );
        assert_eq!(
            compose_with_baseline("Hi John,", "let's meet at 3pm", true),
            "Hi John, let's meet at 3pm"
        );
        assert_eq!(
            compose_with_baseline("Hi John,\n", "let's meet at 3pm", true),
            "Hi John,\nlet's meet at 3pm"
        );
        assert_eq!(
            compose_with_baseline("Hi John, ", "let's meet at 3pm", false),
            "let's meet at 3pm"
        );
    }

    #[test]
    fn appends_voice_text_with_smart_spacing() {
        assert_eq!(append_voice_text("", "Xin chào\r\n"), "Xin chào");
        assert_eq!(append_voice_text("Xin chào", "bạn khỏe không"), "Xin chào bạn khỏe không");
        assert_eq!(append_voice_text("Xin chào ", "bạn"), "Xin chào bạn");
        assert_eq!(append_voice_text("Dòng 1\n", "Dòng 2"), "Dòng 1\nDòng 2");
        assert_eq!(append_voice_text("Giữ nguyên", "  \r\n "), "Giữ nguyên");

        assert_eq!(voice_paste_suffix("", "Xin chào"), "Xin chào");
        assert_eq!(voice_paste_suffix("Alo", "bạn ơi"), " bạn ơi");
        assert_eq!(voice_paste_suffix("Alo ", "bạn ơi"), "bạn ơi");
    }
}
