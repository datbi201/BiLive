pub mod config;
pub mod engine;
pub mod formatter;
pub mod providers;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TargetLanguage {
    English,
    Japanese,
    Korean,
    Chinese,
    French,
}

impl TargetLanguage {
    pub const ALL: &'static [TargetLanguage] = &[
        TargetLanguage::English,
        TargetLanguage::Japanese,
        TargetLanguage::Korean,
        TargetLanguage::Chinese,
        TargetLanguage::French,
    ];

    pub fn code(&self) -> &'static str {
        match self {
            Self::English => "EN",
            Self::Japanese => "JA",
            Self::Korean => "KO",
            Self::Chinese => "ZH",
            Self::French => "FR",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::English => "English (EN)",
            Self::Japanese => "Japanese (JA)",
            Self::Korean => "Korean (KO)",
            Self::Chinese => "Chinese (ZH)",
            Self::French => "French (FR)",
        }
    }

    pub fn prompt_name(&self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Japanese => "Japanese",
            Self::Korean => "Korean",
            Self::Chinese => "Simplified Chinese",
            Self::French => "French",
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
    ChatSlash,
    EmailBlock,
}

impl OutputMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::ChatNewline => "Chat (xuống dòng)",
            Self::ChatSlash => "Chat (cùng dòng /)",
            Self::EmailBlock => "Email (tách khối)",
        }
    }
}
