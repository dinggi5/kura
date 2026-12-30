// OS 알림 — 비밀번호 없이 실행된 자율 결제를 사후 통지한다.

use crate::i18n::{tf, ts};

/// OS 알림을 표시한다.
/// macOS는 구형 NSUserNotificationCenter가 최신 버전에서 무시되므로 osascript를 사용한다.
#[cfg(target_os = "macos")]
pub(crate) fn show_notification(title: &str, body: &str) {
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        applescript_escape(body),
        applescript_escape(title)
    );
    match std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .spawn()
    {
        // 결제 경로를 차단하지 않고 좀비 프로세스를 방지하기 위해 별도 스레드에서 wait한다.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("자율 결제 알림 실패: {e}"),
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn show_notification(_title: &str, _body: &str) {}

/// AppleScript 문자열 이스케이프. 외부 입력(x402 리소스 URL)의 스크립트 주입을 차단한다.
#[cfg(any(target_os = "macos", test))]
fn applescript_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 자율 결제 알림의 `(title, body)`를 생성한다.
/// `hide_amount`가 참이면 잠금 화면·화면 공유 노출을 줄이기 위해 제목에서 금액을 생략하고,
/// 사후 인지를 위해 결제 대상은 본문에 유지한다.
pub(crate) fn auto_pay_notice(
    kind: &str,
    token: &str,
    amount: &str,
    to: &str,
    resource: &str,
    hide_amount: bool,
) -> (String, String) {
    let title = if hide_amount {
        ts!("자율 결제", "Autopay").to_string()
    } else {
        tf!("자율 결제 {amount} {token}", "Autopay {amount} {token}")
    };
    let body = if kind == crate::policy::KIND_X402 {
        let target = if resource.is_empty() { to } else { resource };
        tf!("x402 서명 · {target}", "x402 signature · {target}")
    } else {
        tf!("송금 · {}", "Transfer · {}", short_addr(to))
    };
    (title, body)
}

/// 주소를 축약 표시한다(ASCII hex이므로 바이트 슬라이스 안전).
fn short_addr(a: &str) -> String {
    if a.len() > 12 {
        format!("{}…{}", &a[..8], &a[a.len() - 4..])
    } else {
        a.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // x402는 리소스 URL(부재 시 주소), 송금은 축약 주소로 알림을 구성한다.
    #[test]
    fn auto_pay_notice_formats() {
        let (t, b) = auto_pay_notice(
            "x402",
            "USDC",
            "0.01",
            "0x209693Bc6afc0C5328bA36FaF03C514EF312287C",
            "https://www.x402.org/protected",
            false,
        );
        assert_eq!(t, "자율 결제 0.01 USDC");
        assert_eq!(b, "x402 서명 · https://www.x402.org/protected");

        let (_, b) = auto_pay_notice("x402", "USDC", "0.01", "0xABCD", "", false);
        assert_eq!(b, "x402 서명 · 0xABCD");

        let (t, b) = auto_pay_notice(
            "transfer",
            "USDC",
            "1.5",
            "0x8b7ba5077d261739f5FeBB31B10167671e590161",
            "",
            false,
        );
        assert_eq!(t, "자율 결제 1.5 USDC");
        assert_eq!(b, "송금 · 0x8b7ba5…0161");
    }

    // 금액 숨김 옵션은 제목의 금액만 제거하고 본문의 대상 정보는 유지한다.
    #[test]
    fn auto_pay_notice_hides_amount() {
        let (t, b) = auto_pay_notice(
            "x402",
            "USDC",
            "0.01",
            "0xABCD",
            "https://www.x402.org/protected",
            true,
        );
        assert_eq!(t, "자율 결제");
        assert!(!t.contains("0.01") && !t.contains("USDC"));
        assert_eq!(b, "x402 서명 · https://www.x402.org/protected");

        let (t, b) = auto_pay_notice(
            "transfer",
            "USDC",
            "1.5",
            "0x8b7ba5077d261739f5FeBB31B10167671e590161",
            "",
            true,
        );
        assert_eq!(t, "자율 결제");
        assert_eq!(b, "송금 · 0x8b7ba5…0161");
    }

    // 따옴표와 백슬래시를 이스케이프해 AppleScript 주입을 차단한다.
    #[test]
    fn applescript_escape_blocks_injection() {
        assert_eq!(
            applescript_escape(r#"a" & (do shell script "rm") & ""#),
            r#"a\" & (do shell script \"rm\") & \""#
        );
        assert_eq!(applescript_escape(r"back\slash"), r"back\\slash");
        assert_eq!(applescript_escape("평범한 문장"), "평범한 문장");
    }
}
