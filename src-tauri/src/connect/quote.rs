// 사용자가 터미널에 붙여 넣을 명령의 인자 인용.

/// Unix 셸용 작은따옴표 인용(내부 `'`를 `'\''`로 치환).
#[cfg(any(not(windows), test))]
pub(super) fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// PowerShell과 명령 프롬프트가 함께 안전하게 해석할 수 있는 큰따옴표 인용.
/// 개행·제어문자·따옴표·확장 메타문자(`$`·`` ` ``·`%`)·끝 백슬래시는 명령 깨짐·인젝션을 막기 위해 거부한다.
#[cfg(any(windows, test))]
pub(super) fn windows_quote(s: &str) -> Option<String> {
    if s.bytes()
        .any(|b| b < 0x20 || b == 0x7f || matches!(b, b'"' | b'$' | b'`' | b'%'))
        || s.ends_with('\\')
    {
        return None;
    }
    Some(format!("\"{s}\""))
}

/// 현재 OS의 기본 터미널에 맞는 인용(안전하게 인용할 수 없으면 None).
pub(super) fn shell_quote(s: &str) -> Option<String> {
    #[cfg(windows)]
    return windows_quote(s);
    #[cfg(not(windows))]
    Some(shell_single_quote(s))
}
