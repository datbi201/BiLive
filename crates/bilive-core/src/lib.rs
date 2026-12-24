pub mod config;
pub mod diag_log;
pub mod engine;
pub mod failover;
pub mod formatter;
pub mod history;
pub mod http;
pub mod lang;
pub mod providers;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TargetLanguage {
    English,
    Chinese,
    Japanese,
    Korean,
    French,
    Spanish,
    German,
    Russian,
    Portuguese,
    Thai,
}

impl TargetLanguage {
    /// 10 most popular target languages for international workplace chat and email.
    pub const ALL: &'static [TargetLanguage] = &[
        TargetLanguage::English,
        TargetLanguage::Chinese,
        TargetLanguage::Japanese,
        TargetLanguage::Korean,
        TargetLanguage::French,
        TargetLanguage::Spanish,
        TargetLanguage::German,
        TargetLanguage::Russian,
        TargetLanguage::Portuguese,
        TargetLanguage::Thai,
    ];

    pub fn code(&self) -> &'static str {
        match self {
            Self::English => "EN",
            Self::Chinese => "ZH",
            Self::Japanese => "JA",
            Self::Korean => "KO",
            Self::French => "FR",
            Self::Spanish => "ES",
            Self::German => "DE",
            Self::Russian => "RU",
            Self::Portuguese => "PT",
            Self::Thai => "TH",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::English => "English (EN)",
            Self::Chinese => "Chinese (ZH)",
            Self::Japanese => "Japanese (JA)",
            Self::Korean => "Korean (KO)",
            Self::French => "French (FR)",
            Self::Spanish => "Spanish (ES)",
            Self::German => "German (DE)",
            Self::Russian => "Russian (RU)",
            Self::Portuguese => "Portuguese (PT)",
            Self::Thai => "Thai (TH)",
        }
    }

    pub fn prompt_name(&self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Chinese => "Simplified Chinese",
            Self::Japanese => "Japanese",
            Self::Korean => "Korean",
            Self::French => "French",
            Self::Spanish => "Spanish",
            Self::German => "German",
            Self::Russian => "Russian",
            Self::Portuguese => "Portuguese",
            Self::Thai => "Thai",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tone {
    Casual,
    Formal,
}

impl Tone {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Casual => "Thân mật",
            Self::Formal => "Lịch sự",
        }
    }

    pub fn prompt_instruction(&self) -> &'static str {
        match self {
            Self::Casual => "natural, concise workplace chat tone",
            Self::Formal => "polite, professional business email tone",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputMode {
    ChatNewline,
    ChatCompact,
    ChatSlash,
    EmailBlock,
}

impl OutputMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::ChatNewline => "Chat (dòng kẻ ---)",
            Self::ChatCompact => "Chat (xuống dòng gọn)",
            Self::ChatSlash => "Chat (cùng dòng /)",
            Self::EmailBlock => "Email (tách khối)",
        }
    }
}
