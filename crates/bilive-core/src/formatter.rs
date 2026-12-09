use crate::{OutputMode, TargetLanguage};

pub fn format_bilingual(
    vietnamese: &str,
    translated: &str,
    lang: TargetLanguage,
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
        OutputMode::EmailBlock => format!("{vi}\n\n---\n[{}]\n{tr}", lang.prompt_name()),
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
        assert_eq!(out, "Chào anh chị\n\n---\n[English]\nDear colleagues");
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
}
