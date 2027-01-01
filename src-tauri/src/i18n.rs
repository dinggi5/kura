// 다국어(한국어·영어) 지원 — GUI 문자열을 호출부에서 두 언어로 함께 선언한다.
// 번역 누락을 컴파일 오류로 잡고, 결제·보안 문구를 코드와 함께 검토할 수 있게 한다.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lang {
    Ko,
    En,
}

const KO: u8 = 0;
const EN: u8 = 1;

/// 현재 언어(원자값). `init()` 경로의 오류 문구도 `ts!`를 사용하므로
/// 재진입 데드락을 피하기 위해 `OnceLock` 대신 기본값(한국어)이 있는 `AtomicU8`을 쓴다.
static CURRENT: AtomicU8 = AtomicU8::new(KO);

pub(crate) fn lang() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == EN {
        Lang::En
    } else {
        Lang::Ko
    }
}

pub(crate) fn set(l: Lang) {
    CURRENT.store(if l == Lang::En { EN } else { KO }, Ordering::Relaxed);
}

/// 언어 코드를 파싱한다. 미지원·빈 값은 한국어로 폴백한다.
pub(crate) fn parse(code: &str) -> Lang {
    if code.trim().to_ascii_lowercase().starts_with("en") {
        Lang::En
    } else {
        Lang::Ko
    }
}

/// 언어를 설정·프론트엔드용 코드 문자열로 변환한다.
pub(crate) fn code(l: Lang) -> &'static str {
    match l {
        Lang::Ko => "ko",
        Lang::En => "en",
    }
}

/// macOS 시스템 선호 언어(`AppleLanguages`)를 읽는다.
/// 지역(`AppleLocale`)과 언어가 다른 경우를 위해 선호 언어 순서를 보며, 실패 시 한국어로 폴백한다.
#[cfg(not(windows))]
fn detect_system() -> Lang {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            // plist 배열 출력에서 첫 번째 언어 코드를 추출한다.
            match text.split('"').nth(1) {
                Some(first) if first.to_ascii_lowercase().starts_with("ko") => Lang::Ko,
                Some(_) => Lang::En,
                None => Lang::Ko,
            }
        }
        _ => Lang::Ko,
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

/// 시작 시 언어를 결정한다. 설정에 언어가 없으면 기존 지갑 보유자는 한국어,
/// 신규 사용자는 시스템 언어를 선택해 설정 파일에 고정한다(이후 실행에서 언어가 바뀌지 않게 함).
pub(crate) fn init() {
    if let Some(code) = crate::settings::read_settings().lang {
        if !code.trim().is_empty() {
            set(parse(&code));
            return;
        }
    }
    let chosen = if crate::settings::wallet_exists() {
        Lang::Ko
    } else {
        detect_system()
    };
    set(chosen);
    let Ok(_seal) = crate::seal::gate::managed_guard() else {
        return;
    };
    let _guard = crate::settings::settings_guard();
    if let Some(mut s) = crate::settings::read_settings_for_update() {
        s.lang = Some(code(chosen).to_string());
        let _ = crate::settings::save_settings(&s);
    }
}

/// 지정된 언어에 따라 두 값 중 하나를 선택한다.
/// 병렬 테스트가 전역 언어 상태를 변경하지 않고 선택 규칙을 검증할 수 있도록 분리했다.
pub(crate) fn pick<T>(l: Lang, ko: T, en: T) -> T {
    match l {
        Lang::Ko => ko,
        Lang::En => en,
    }
}

/// 현재 언어의 문자열을 선택한다(포맷 인자 없음).
///
/// ```ignore
/// ts!("보내기", "Send")
/// ```
macro_rules! ts {
    ($ko:expr, $en:expr $(,)?) => {
        $crate::i18n::pick($crate::i18n::lang(), $ko, $en)
    };
}

/// 현재 언어의 문자열을 `format!`으로 포맷한다(두 언어에 동일한 인자를 전달한다).
///
/// ```ignore
/// tf!("{}개 남음", "{} left", n)
/// ```
macro_rules! tf {
    ($ko:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $crate::i18n::lang() {
            $crate::i18n::Lang::Ko => format!($ko $(, $arg)*),
            $crate::i18n::Lang::En => format!($en $(, $arg)*),
        }
    };
}

pub(crate) use {tf, ts};

#[cfg(test)]
mod tests {
    use super::*;

    // 언어 코드와 지역 태그 파싱 및 미지원 코드 폴백을 검증한다.
    #[test]
    fn parse_codes() {
        assert_eq!(parse("en"), Lang::En);
        assert_eq!(parse("en-US"), Lang::En);
        assert_eq!(parse("EN"), Lang::En);
        assert_eq!(parse("ko"), Lang::Ko);
        assert_eq!(parse("ko-KR"), Lang::Ko);
        assert_eq!(parse(""), Lang::Ko);
        assert_eq!(parse("fr"), Lang::Ko);
        assert_eq!(code(Lang::En), "en");
        assert_eq!(code(Lang::Ko), "ko");
    }

    // 전역 상태 없이 언어 선택 규칙을 검증한다.
    #[test]
    fn pick_follows_lang() {
        assert_eq!(pick(Lang::Ko, "보내기", "Send"), "보내기");
        assert_eq!(pick(Lang::En, "보내기", "Send"), "Send");
        assert_eq!(pick(Lang::Ko, 1, 2), 1);
    }

    // 기본 언어가 한국어인지 검증한다.
    #[test]
    fn default_is_korean() {
        assert_eq!(lang(), Lang::Ko);
    }
}
