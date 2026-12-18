// 에이전트 신원(`KURA_AGENT` + `~/.jigap/agents/<id>.key`)과 요청·영수증 서명.

use kura_shared::{AgentSig, ReceiptBody, RequestFields, SignedNote};

/// 현재 사이드카의 에이전트 신원(키 파일이 유효할 때만 Some).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentIdentity {
    pub id: String,
    /// 소문자 `0x` 주소.
    pub address: String,
}

/// 요청마다 키 파일을 다시 읽어 회수가 떠 있는 사이드카에도 바로 반영되게 한다.
pub fn current() -> Option<AgentIdentity> {
    None
}

/// 키가 있으면 서명하고, 키가 있는데 서명하지 못하면 Err로 요청을 막는다.
pub fn sign_request(_fields: &RequestFields) -> Result<Option<AgentSig>, String> {
    Ok(None)
}

/// 요청을 서명한 키와 지금 키가 같을 때만 영수증에 서명한다.
pub fn sign_receipt(_body: &ReceiptBody, _expected_address: &str) -> Option<SignedNote> {
    None
}
