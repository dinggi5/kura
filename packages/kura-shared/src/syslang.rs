// 운영체제 표시 언어 판정 — GUI(src-tauri)와 MCP·CLI(kura-mcp) 공용.

/// Windows LANGID의 하위 10비트가 기본 언어다. 지역이 달라도 한국어면 참이다.
#[cfg(any(windows, test))]
fn is_korean_langid(id: u16) -> bool {
    const LANG_KOREAN: u16 = 0x12;
    id & 0x3ff == LANG_KOREAN
}

/// 사용자의 Windows 표시 언어가 한국어인지 확인한다.
#[cfg(windows)]
pub fn windows_ui_is_korean() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: 인자 없이 현재 사용자의 표시 언어 ID만 돌려주는 호출이다.
    is_korean_langid(unsafe { GetUserDefaultUILanguage() })
}

#[cfg(test)]
mod tests {
    use super::is_korean_langid;

    #[test]
    fn korean_is_matched_by_primary_language() {
        assert!(is_korean_langid(0x0412));
        for other in [0x0409, 0x0809, 0x0411, 0x0804, 0] {
            assert!(!is_korean_langid(other));
        }
    }
}
