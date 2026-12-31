// 사용자가 터미널에 붙여 넣을 명령의 인자 인용.

/// Unix 셸용 작은따옴표 인용(내부 `'`를 `'\''`로 치환).
pub(super) fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// PowerShell과 명령 프롬프트가 함께 알아듣는 큰따옴표 인용.
#[cfg(any(windows, test))]
pub(super) fn windows_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

/// 현재 OS의 기본 터미널에 맞는 인용.
pub(super) fn shell_quote(s: &str) -> String {
    #[cfg(windows)]
    return windows_quote(s);
    #[cfg(not(windows))]
    shell_single_quote(s)
}
