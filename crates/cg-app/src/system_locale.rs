use cg_core::chinese::ChineseScript;

/// Maps a BCP-47/Windows locale name to the initial interface script. Only
/// explicit Simplified Chinese locales select Simplified; every other locale,
/// including Traditional Chinese and non-Chinese systems, keeps Traditional.
pub(crate) fn script_for_locale(locale: &str) -> ChineseScript {
    let normalized = locale
        .trim()
        .split('.')
        .next()
        .unwrap_or("")
        .replace('_', "-")
        .to_ascii_lowercase();
    let mut parts = normalized.split('-');
    if parts.next() != Some("zh") {
        return ChineseScript::Traditional;
    }
    let parts: Vec<&str> = parts.collect();
    if parts.contains(&"hans") {
        ChineseScript::Simplified
    } else if parts.contains(&"hant") {
        ChineseScript::Traditional
    } else if parts.iter().any(|part| matches!(*part, "cn" | "sg")) {
        ChineseScript::Simplified
    } else {
        ChineseScript::Traditional
    }
}

pub(crate) fn preferred_ui_script() -> ChineseScript {
    system_locale_tag()
        .as_deref()
        .map(script_for_locale)
        .unwrap_or(ChineseScript::Traditional)
}

#[cfg(windows)]
fn system_locale_tag() -> Option<String> {
    use windows_sys::Win32::Globalization::{GetUserDefaultLocaleName, GetUserDefaultUILanguage};

    // SAFETY: This Win32 query has no pointer arguments or preconditions.
    let language_id = unsafe { GetUserDefaultUILanguage() };
    if language_id != 0 && language_id & 0x03ff != 0x04 {
        return Some("non-chinese".to_owned());
    }
    match language_id {
        // zh-CN and zh-SG are the Simplified Chinese UI languages.
        0x0804 | 0x1004 => return Some("zh-CN".to_owned()),
        // Traditional Chinese UI languages.
        0x0404 | 0x0c04 | 0x1404 => return Some("zh-TW".to_owned()),
        _ => {}
    }

    // Neutral or newer Chinese language IDs may not have a fixed sublanguage;
    // their locale name can still carry Hans/Hant information.
    let mut buffer = [0_u16; 85];
    // SAFETY: `buffer` is a writable UTF-16 buffer and its length is passed in
    // characters. The API returns the number of characters written including
    // the terminator, or zero on failure.
    let length = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if length > 1 {
        let end = (length as usize - 1).min(buffer.len());
        let locale = String::from_utf16_lossy(&buffer[..end]);
        if !locale.trim().is_empty() {
            return Some(locale);
        }
    }
    None
}

#[cfg(not(windows))]
fn system_locale_tag() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok())
        .filter(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_simplified_chinese_locales_select_simplified() {
        for locale in [
            "zh-CN",
            "zh_CN",
            "zh_CN.UTF-8",
            "zh-SG",
            "zh-Hans",
            "zh-Hans-CN",
        ] {
            assert_eq!(
                script_for_locale(locale),
                ChineseScript::Simplified,
                "locale {locale}"
            );
        }
    }

    #[test]
    fn traditional_and_every_other_language_default_to_traditional() {
        for locale in [
            "zh-TW",
            "zh_HK.UTF-8",
            "zh-MO",
            "zh-Hant",
            "zh",
            "en-US",
            "ja-JP",
            "ko-KR",
            "",
        ] {
            assert_eq!(
                script_for_locale(locale),
                ChineseScript::Traditional,
                "locale {locale}"
            );
        }
    }
}
