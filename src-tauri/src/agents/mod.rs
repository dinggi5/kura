// AI 에이전트 키 발급·회수, 봉인된 등록부, 위임장(AI 예산) 서명·검증과 요청 판정.
#![allow(dead_code)] // 배선 전 계약 단계라 호출자가 아직 없다.

use crate::ipc::PaymentRequest;
use crate::policy::{MandateBody, WalletOwner};

/// 결제 요청의 에이전트 서명 판정.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// 서명 없음(키 없는 연결·구버전). 위임장·프로젝트 예산 대상이 아니다.
    Keyless,
    /// 서명이 맞지 않거나 계정이 각인되지 않았다. 창 없이 거절한다.
    BadSig,
    /// 서명은 맞지만 등록부의 키와 다르다.
    Unregistered { id: String },
    Registered { id: String, address: String },
}

pub(crate) fn verdict(_req: &PaymentRequest) -> Verdict {
    Verdict::Keyless
}

/// 현재 유효한 위임장 판.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveMandate {
    /// 최신 판 id.
    pub(crate) id: String,
    /// 해지 이후 처음 발급된 판 id. 사용액은 이 줄기 단위로 센다.
    pub(crate) stem: String,
    pub(crate) body: MandateBody,
    /// 등록 키가 바뀌어 더 이상 쓸 수 없는 판.
    pub(crate) stale: bool,
}

/// 봉인된 등록부의 `mandate_heads[chain_id]`와 맞는 최신 판을 돌려준다(해지·없음은 None).
pub(crate) fn mandate_for(
    _agent: &str,
    _chain_id: u64,
    _owner: &WalletOwner,
) -> Result<Option<ActiveMandate>, String> {
    Ok(None)
}

/// 봉인된 등록부의 에이전트 주소.
pub(crate) fn registered_address(_id: &str) -> Option<String> {
    None
}

/// 키가 없으면 만들고 등록부에 올린다(봉인 변경). 잠금 상태면 `SEAL_NEEDS_UNLOCK`.
pub(crate) fn ensure_key(_id: &str, _password: Option<String>) -> Result<String, String> {
    Err("SEAL_NEEDS_UNLOCK".into())
}
