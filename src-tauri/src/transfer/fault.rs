/// raw tx 제출 오류 분류.
#[derive(Debug, PartialEq)]
pub(super) enum SendFault {
    /// 노드가 명시적으로 거절했거나 전송 전 로컬에서 실패(미전송 확정).
    Rejected,
    /// 노드가 이미 동일 tx 를 보유 중(전송 성공과 동등).
    AlreadyKnown,
    /// 노드 도달·처리 여부를 알 수 없음(연결 끊김·5xx·중계 타임아웃 등).
    Unknown,
}

/// 전송 오류를 `Rejected` / `AlreadyKnown` / `Unknown` 으로 분류한다.
/// 노드의 명시적 거절과 요청 처리 전 4xx 만 `Rejected` 로 보고, 게이트웨이 5xx·중계 타임아웃·
/// 전송 계층 오류는 보수적으로 `Unknown` 으로 분류한다.
pub(super) fn classify_send_error(e: &alloy::providers::transport::TransportError) -> SendFault {
    use alloy::providers::transport::{RpcError, TransportErrorKind};
    match e {
        RpcError::ErrorResp(p) => {
            let m = p.message.to_lowercase();
            // geth/reth/erigon "already known", nethermind "AlreadyKnown", besu "Known transaction".
            if m.contains("already known") || m.contains("alreadyknown") || known_tx_word(&m) {
                SendFault::AlreadyKnown
            } else if p.code == -32603 || ambiguous_error_text(&m) {
                // 중계 게이트웨이의 내부 오류(-32603)·타임아웃은 하위 노드에 tx 가 전달된 뒤일 수 있다.
                SendFault::Unknown
            } else {
                SendFault::Rejected
            }
        }
        RpcError::SerError(_) | RpcError::LocalUsageError(_) | RpcError::UnsupportedFeature(_) => {
            SendFault::Rejected
        }
        // 408(Request Timeout)·499(Client Closed)는 하위 노드 도달 여부를 알 수 없어 Unknown 처리.
        RpcError::Transport(TransportErrorKind::HttpError(h))
            if (400..500).contains(&h.status) && h.status != 408 && h.status != 499 =>
        {
            SendFault::Rejected
        }
        _ => SendFault::Unknown,
    }
}

/// "known transaction" 을 단어 경계로 매칭한다("unknown transaction" 오탐 방지).
fn known_tx_word(m: &str) -> bool {
    m.match_indices("known transaction").any(|(i, _)| {
        !m[..i]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric())
    })
}

/// 중계 타임아웃·내부 오류 등 전송 여부를 알 수 없는 에러 문구인지 검사한다.
fn ambiguous_error_text(m: &str) -> bool {
    [
        "timeout",
        "timed out",
        "internal error",
        "internal server",
        "upstream",
        "unavailable",
        "gateway",
    ]
    .iter()
    .any(|k| m.contains(k))
}
