//! Target language code mappings across all supported translation backends.

use crate::TargetLanguage;

/// Returns the Google Translate language code (source is always Vietnamese `vi`).
pub fn to_google(lang: TargetLanguage) -> &'static str {
    match lang {
        TargetLanguage::English => "en",
        TargetLanguage::Chinese => "zh-CN",
        TargetLanguage::Japanese => "ja",
        TargetLanguage::Korean => "ko",
        TargetLanguage::French => "fr",
        TargetLanguage::Spanish => "es",
        TargetLanguage::German => "de",
        TargetLanguage::Russian => "ru",
        TargetLanguage::Portuguese => "pt",
        TargetLanguage::Thai => "th",
    }
}

/// Returns the Microsoft Cognitive / Bing Translator language code.
pub fn to_microsoft(lang: TargetLanguage) -> &'static str {
    match lang {
        TargetLanguage::English => "en",
        TargetLanguage::Chinese => "zh-Hans",
        TargetLanguage::Japanese => "ja",
        TargetLanguage::Korean => "ko",
        TargetLanguage::French => "fr",
        TargetLanguage::Spanish => "es",
        TargetLanguage::German => "de",
        TargetLanguage::Russian => "ru",
        TargetLanguage::Portuguese => "pt",
        TargetLanguage::Thai => "th",
    }
}

/// Returns the Yandex Browser Translate target language code.
pub fn to_yandex(lang: TargetLanguage) -> &'static str {
    match lang {
        TargetLanguage::English => "en",
        TargetLanguage::Chinese => "zh",
        TargetLanguage::Japanese => "ja",
        TargetLanguage::Korean => "ko",
        TargetLanguage::French => "fr",
        TargetLanguage::Spanish => "es",
        TargetLanguage::German => "de",
        TargetLanguage::Russian => "ru",
        TargetLanguage::Portuguese => "pt",
        TargetLanguage::Thai => "th",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_ten_languages_consistently() {
        assert_eq!(to_google(TargetLanguage::Chinese), "zh-CN");
        assert_eq!(to_microsoft(TargetLanguage::Chinese), "zh-Hans");
        assert_eq!(to_yandex(TargetLanguage::Chinese), "zh");
        for &lang in TargetLanguage::ALL {
            assert!(!to_google(lang).is_empty());
            assert!(!to_microsoft(lang).is_empty());
            assert!(!to_yandex(lang).is_empty());
        }
    }
}
