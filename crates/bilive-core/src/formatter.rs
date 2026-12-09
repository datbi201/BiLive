use crate::{OutputMode, TargetLanguage};

pub fn format_bilingual(
    vietnamese: &str,
    translated: &str,
    lang: TargetLanguage,
    mode: OutputMode,
) -> String {
    let vi = vietnamese.trim();
    let tr = translated.trim();
    if vi.is_empty() {
        return String::new();
    }
    if tr.is_empty() {
        return vi.to_string();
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
        );
        assert_eq!(out, "Chào anh chị\n\n---\n[English]\nDear colleagues");
    }

    #[test]
    fn supports_ten_popular_languages() {
        assert_eq!(TargetLanguage::ALL.len(), 10);
    }
}
