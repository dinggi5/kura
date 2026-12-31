// AI 에이전트 키 발급·회수, 봉인된 등록부, 위임장(AI 예산) 서명·검증과 요청 판정.
//
// 위임장은 울타리다. 위임장이 있는 에이전트의 결제가 그 밖이면 창 없이 거절하고,
// 안이면 기존 규칙(승인 창·프로젝트 예산·자율 결제)을 그대로 따른다.
// 등록부와 위임장 머리는 설정 봉인에 묶여 있어 파일을 지우거나 되감으면 닫힌 쪽으로 판정한다.

mod issue;
pub(crate) mod keys;
mod mandate;
#[cfg(test)]
mod tests;
pub(crate) mod view;

pub(crate) use keys::ensure_key;
pub(crate) use mandate::{
    mandate_for, note_by_id as mandate_note_by_id, stem_members, MandateStore,
};

use crate::i18n::tf;
use crate::ipc::PaymentRequest;
use crate::policy::{
    agent_id_ok, normalize_evm_address, request_message, MandateBody, RequestFields, WalletOwner,
};
use alloy::primitives::{hex, Signature};
use std::sync::{Mutex, MutexGuard};

/// 결제 요청의 에이전트 서명 판정.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// 서명 없음(키 없는 연결·구버전). 위임장·프로젝트 예산 대상이 아니다.
    Keyless,
    /// 서명이 맞지 않거나 계정이 각인되지 않았다. 창 없이 거절한다.
    BadSig,
    /// 서명은 맞지만 등록부의 키와 다르다.
    Unregistered {
        id: String,
    },
    Registered {
        id: String,
        address: String,
    },
}

/// 이 계정·체인에 살아 있는 AI 예산이 하나라도 있는지. 확인하지 못하면 있다고 본다.
/// 있으면 키 없는·미등록 요청이 울타리를 피해 자율 결제로 가지 못하게 사람에게 넘긴다.
pub(crate) fn fence_active(chain_id: u64, owner: &WalletOwner) -> bool {
    let Ok(sealed) = crate::seal::gate::sealed_agents() else {
        return true;
    };
    let store = MandateStore::load(chain_id);
    sealed
        .agents
        .iter()
        .any(|(id, e)| !matches!(store.active_for(e, id, chain_id, owner), Ok(None)))
}

pub(crate) fn verdict(req: &PaymentRequest) -> Verdict {
    let Some(sig) = &req.agent_sig else {
        return Verdict::Keyless;
    };
    // 서명한 요청은 계정을 늘 각인한다. 빈 계정은 위임장 조회를 건너뛰게 하므로 위조로 본다.
    if req.from.trim().is_empty() || !agent_id_ok(&sig.id) || !request_signed(req) {
        return Verdict::BadSig;
    }
    match registered_address(&sig.id) {
        Some(address) if address == sig.address => Verdict::Registered {
            id: sig.id.clone(),
            address,
        },
        _ => Verdict::Unregistered { id: sig.id.clone() },
    }
}

fn request_signed(req: &PaymentRequest) -> bool {
    let Some(sig) = &req.agent_sig else {
        return false;
    };
    signed_by(&request_message(&fields(req)), &sig.sig, &sig.address)
}

/// 요청 서명 범위. 임대·결과 프로토콜·ERC-8004 대조 결과는 MCP가 정하지 않으므로 뺀다.
pub(crate) fn fields(req: &PaymentRequest) -> RequestFields<'_> {
    RequestFields {
        id: &req.id,
        created: req.created,
        kind: &req.kind,
        token: &req.token,
        to: &req.to,
        amount: &req.amount,
        memo: &req.memo,
        resource: &req.resource,
        chain_id: req.chain_id,
        account: req.account,
        from: &req.from,
        project: &req.project,
        taint: &req.taint,
        headless_auto_only: req.headless_auto_only,
    }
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

/// 봉인된 등록부의 에이전트 주소. 봉인을 검증하지 못하면 None이다.
pub(crate) fn registered_address(id: &str) -> Option<String> {
    let sealed = crate::seal::gate::sealed_agents().ok()?;
    sealed.agents.get(id).map(|a| a.address.clone())
}

/// EIP-191 서명(`0x` + 130자리 소문자 hex, v∈{27,28}, low-s)에서 서명자를 복원한다.
pub(crate) fn recover(message: &[u8], sig: &str) -> Option<[u8; 20]> {
    let raw = sig.strip_prefix("0x")?;
    if raw.len() != 130 || !raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let bytes = hex::decode(raw).ok()?;
    if !matches!(bytes[64], 27 | 28) {
        return None;
    }
    let sig = Signature::from_raw(&bytes).ok()?;
    if sig.normalize_s().is_some() {
        return None;
    }
    sig.recover_address_from_msg(message)
        .ok()
        .map(|a| a.into_array())
}

/// 소문자 정규 주소가 서명자일 때만 참이다.
pub(crate) fn signed_by(message: &[u8], sig: &str, address: &str) -> bool {
    normalize_evm_address(address).ok().as_deref() == Some(address)
        && recover(message, sig).is_some_and(|a| hex::encode_prefixed(a) == address)
}

/// 키 파일·등록부·위임장 쓰기는 한 번에 하나만 진행해 같은 판을 두 번 잇지 않게 한다.
static WRITE: Mutex<()> = Mutex::new(());

fn write_lock() -> MutexGuard<'static, ()> {
    WRITE.lock().unwrap_or_else(|e| e.into_inner())
}

fn unknown_agent(id: &str) -> String {
    tf!("모르는 AI입니다: {id}", "Unknown AI: {id}")
}

/// USDC 최소 단위 십진 문자열을 화면용 십진 문자열로 바꾼다.
pub(crate) fn usdc_display(units: &str) -> String {
    let n = format!("{units:0>7}");
    let (int, frac) = n.split_at(n.len() - 6);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        int.to_owned()
    } else {
        format!("{int}.{frac}")
    }
}
