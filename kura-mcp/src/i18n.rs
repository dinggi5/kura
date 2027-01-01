// CLI용 다국어 선택(한국어·영어).
// MCP 도구 설명은 모델 대상 영어로 고정하고, CLI 출력은 GUI와 공유하는 `~/.kura/settings.json`의
// `lang` 필드를 따른다(미설정 시 시스템 언어).

use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ko,
    En,
}

/// 프로세스 수명 동안 한 번 결정되는 언어 캐시.
static LANG: OnceLock<Lang> = OnceLock::new();

pub fn lang() -> Lang {
    *LANG.get_or_init(resolve)
}

fn parse(code: &str) -> Lang {
    if code.trim().to_ascii_lowercase().starts_with("en") {
        Lang::En
    } else {
        Lang::Ko
    }
}

fn resolve() -> Lang {
    // 환경변수가 있으면 로컬 settings.json보다 우선한다.
    if let Ok(v) = std::env::var("KURA_LANG") {
        if !v.trim().is_empty() {
            return parse(&v);
        }
    }
    #[derive(serde::Deserialize)]
    struct LangSel {
        #[serde(default)]
        lang: Option<String>,
    }
    // `OnceLock` 초기화 중 재진입 데드락을 막기 위해 `ts!`/`tf!`를 호출하는 `wallet::data_dir()` 대신
    // 순수 경로 결합 함수 `policy::data_dir_in`을 직접 호출한다.
    let Some(dir) = dirs::home_dir().map(|h| crate::policy::data_dir_in(&h)) else {
        return Lang::Ko;
    };
    let chosen = std::fs::read_to_string(dir.join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<LangSel>(&t).ok())
        .and_then(|s| s.lang);
    match chosen.as_deref() {
        Some(c) if !c.trim().is_empty() => parse(c),
        // 미설정 시 GUI(`i18n::init`)와 동일하게 기존 지갑이 있으면 한국어, 신규는 시스템 언어를 사용한다.
        _ => {
            if crate::policy::wallet_exists_in(&dir) {
                Lang::Ko
            } else {
                detect_system()
            }
        }
    }
}

/// Windows 표시 언어를 읽는다.
#[cfg(windows)]
fn detect_system() -> Lang {
    if crate::policy::windows_ui_is_korean() {
        Lang::Ko
    } else {
        Lang::En
    }
}

/// macOS 선호 언어를 읽는다(조회 실패 시 한국어).
#[cfg(not(windows))]
fn detect_system() -> Lang {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            match text.split('"').nth(1) {
                Some(first) if !first.to_ascii_lowercase().starts_with("ko") => Lang::En,
                _ => Lang::Ko,
            }
        }
        _ => Lang::Ko,
    }
}

/// 현재 언어의 문자열을 반환한다.
#[macro_export]
macro_rules! ts {
    ($ko:expr, $en:expr $(,)?) => {
        match $crate::i18n::lang() {
            $crate::i18n::Lang::Ko => $ko,
            $crate::i18n::Lang::En => $en,
        }
    };
}

/// 현재 언어의 문자열을 `format!`한다.
#[macro_export]
macro_rules! tf {
    ($ko:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $crate::i18n::lang() {
            $crate::i18n::Lang::Ko => format!($ko $(, $arg)*),
            $crate::i18n::Lang::En => format!($en $(, $arg)*),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    // `resolve()`가 i18n 매크로를 재진입해 데드락되지 않는지 검증한다.
    #[test]
    fn resolve_does_not_reenter_i18n() {
        let _ = resolve();
    }

    #[test]
    fn parse_codes() {
        assert_eq!(parse("en"), Lang::En);
        assert_eq!(parse("en-GB"), Lang::En);
        assert_eq!(parse("ko-KR"), Lang::Ko);
        assert_eq!(parse(""), Lang::Ko);
        assert_eq!(parse("ja"), Lang::Ko);
    }
}
