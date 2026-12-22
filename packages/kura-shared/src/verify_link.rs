// 무서버 결제 검증 페이지(docs/verify/) 링크 조립기.
// 프래그먼트(#)에 담아 브라우저 밖(GitHub Pages 서버 등)으로 위임장·영수증이 전송되지 않게 한다.

use crate::{SignedNote, BASE_MAINNET_ID, BASE_SEPOLIA_ID};

/// GitHub Pages 무서버 결제 검증 페이지 주소.
pub const VERIFY_PAGE_URL: &str = "https://dinggi5.github.io/kura/verify/";

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// RFC 4648 base64url(패딩 없음). 외부 크레이트 없이 순수 바이트 연산으로 인코딩한다.
pub fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64URL[((n >> 18) & 0x3f) as usize] as char);
        out.push(B64URL[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64URL[((n >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL[(n & 0x3f) as usize] as char);
        }
    }
    out
}

fn chain_slug(chain_id: u64) -> Option<&'static str> {
    match chain_id {
        BASE_MAINNET_ID => Some("mainnet"),
        BASE_SEPOLIA_ID => Some("sepolia"),
        _ => None,
    }
}

fn normalize_tx_hash(raw: &str) -> Option<String> {
    let s = raw.trim();
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some(format!("0x{}", hex.to_ascii_lowercase()))
}

/// Base 거래 해시와 선택 위임장·조달 영수증을 담은 검증 링크(`#v=1&...`)를 만든다.
/// 미지원 체인이거나 유효한 32바이트 거래 해시가 아니면 `None`을 반환한다.
pub fn build_verify_link(
    chain_id: u64,
    tx: &str,
    mandate: Option<&SignedNote>,
    receipt: Option<&SignedNote>,
) -> Option<String> {
    let net = chain_slug(chain_id)?;
    let tx = normalize_tx_hash(tx)?;
    let mut out = format!("{VERIFY_PAGE_URL}#v=1&net={net}&tx={tx}");
    if let Some(note) = mandate {
        let json = serde_json::to_vec(note).ok()?;
        out.push_str("&m=");
        out.push_str(&base64url_encode(&json));
    }
    if let Some(note) = receipt {
        let json = serde_json::to_vec(note).ok()?;
        out.push_str("&r=");
        out.push_str(&base64url_encode(&json));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_matches_rfc4648_vectors() {
        assert_eq!(base64url_encode(b""), "");
        assert_eq!(base64url_encode(b"f"), "Zg");
        assert_eq!(base64url_encode(b"fo"), "Zm8");
        assert_eq!(base64url_encode(b"foo"), "Zm9v");
        assert_eq!(base64url_encode(b"foob"), "Zm9vYg");
        assert_eq!(base64url_encode(b"fooba"), "Zm9vYmE");
        assert_eq!(base64url_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64url_encode(&[0xfb, 0xff, 0xfe]), "-__-");
    }

    #[test]
    fn build_verify_link_validates_chain_and_tx_hash() {
        let tx = format!("0x{}", "AB".repeat(32));
        let link = build_verify_link(BASE_MAINNET_ID, &tx, None, None).unwrap();
        assert_eq!(
            link,
            format!("{VERIFY_PAGE_URL}#v=1&net=mainnet&tx=0x{}", "ab".repeat(32))
        );
        let sep = build_verify_link(BASE_SEPOLIA_ID, &tx, None, None).unwrap();
        assert!(sep.contains("#v=1&net=sepolia&tx=0x"));
        assert!(build_verify_link(1, &tx, None, None).is_none());
        assert!(build_verify_link(BASE_MAINNET_ID, "0x1234", None, None).is_none());
        assert!(build_verify_link(BASE_MAINNET_ID, "", None, None).is_none());
    }

    #[test]
    fn build_verify_link_encodes_notes_in_fragment() {
        let tx = format!("0x{}", "11".repeat(32));
        let note = SignedNote {
            message: r#"{"v":1}"#.into(),
            signer: "0x1111111111111111111111111111111111111111".into(),
            sig: format!("0x{}", "22".repeat(65)),
        };
        let link = build_verify_link(BASE_MAINNET_ID, &tx, Some(&note), Some(&note)).unwrap();
        assert!(link.contains("&m="));
        assert!(link.contains("&r="));
        assert!(!link.contains('?'));
        for part in link.split('#').nth(1).unwrap().split('&') {
            if let Some(val) = part.strip_prefix("m=").or_else(|| part.strip_prefix("r=")) {
                assert!(!val.contains('='), "base64url padding must be omitted");
            }
        }
    }
}
