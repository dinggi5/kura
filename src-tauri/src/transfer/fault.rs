#[derive(Debug, PartialEq)]
pub(super) enum SendFault {
    Rejected,
    Unknown,
}

// 중계 서버가 제출 뒤 오류를 반환할 수 있으므로 명시적인 거절만 환불한다.
pub(super) fn classify_send_error(e: &alloy::providers::transport::TransportError) -> SendFault {
    use alloy::providers::transport::RpcError;
    let RpcError::ErrorResp(p) = e else {
        return SendFault::Unknown;
    };
    let message = p.message.trim().to_ascii_lowercase();
    let rejected = [
        "nonce too low",
        "insufficient funds",
        "intrinsic gas too low",
        "gas limit exceeded",
        "exceeds block gas limit",
        "execution reverted",
        "max fee per gas less than block base fee",
        "invalid sender",
        "invalid signature",
        "replacement underpriced",
        "replacement transaction underpriced",
    ];
    if p.code != -32603
        && rejected.iter().any(|prefix| {
            message.strip_prefix(prefix).is_some_and(|tail| {
                tail.is_empty() || tail.starts_with(':') || tail.starts_with(" for ")
            })
        })
    {
        SendFault::Rejected
    } else {
        SendFault::Unknown
    }
}
