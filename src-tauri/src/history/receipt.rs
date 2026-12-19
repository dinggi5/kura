// 조달 영수증 검증 — 등록 에이전트 키 서명과 본문이 내역 항목과 모두 맞을 때만 붙인다.

use super::HistoryEntry;
use crate::policy::{receipt_signing_bytes, ReceiptBody, SignedNote, RECEIPT_KIND};
use alloy::primitives::{hex, Signature};

/// 영수증 메시지 상한(바이트).
const RECEIPT_MAX_BYTES: usize = 8 * 1024;

fn signer_of(note: &SignedNote, message: &[u8]) -> Option<String> {
    let bytes = hex::decode_to_array::<_, 65>(&note.sig).ok()?;
    if !matches!(bytes[64], 27 | 28) {
        return None;
    }
    let sig = Signature::from_raw(&bytes).ok()?;
    if sig.normalize_s().is_some() {
        return None;
    }
    let addr = sig.recover_address_from_msg(message).ok()?;
    Some(addr.to_string().to_ascii_lowercase())
}

/// 서명자가 `expected` 중 하나이고 본문이 항목(nonce·받는 곳·금액·체인·에이전트·프로젝트)과 맞는지 본다.
pub(crate) fn verify(
    e: &HistoryEntry,
    note: &SignedNote,
    expected: &[String],
    chain_id: u64,
) -> bool {
    if e.agent.is_empty() || note.message.len() > RECEIPT_MAX_BYTES {
        return false;
    }
    let Ok(body) = serde_json::from_str::<ReceiptBody>(&note.message) else {
        return false;
    };
    let same = |a: &str, b: &str| !a.is_empty() && a.trim().eq_ignore_ascii_case(b.trim());
    let body_ok = body.v == 1
        && body.kind == RECEIPT_KIND
        && body.chain_id == chain_id
        && same(&body.nonce, &e.detail)
        && same(&body.pay_to, &e.to)
        && body.amount.trim() == e.amount.trim()
        && body.agent == e.agent
        && body.project == e.project
        && body.sha256.len() == 64
        && body
            .sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !body_ok {
        return false;
    }
    let Some(signer) = signer_of(note, &receipt_signing_bytes(&note.message)) else {
        return false;
    };
    signer.eq_ignore_ascii_case(note.signer.trim())
        && expected
            .iter()
            .any(|a| a.trim().eq_ignore_ascii_case(&signer))
}

/// 이 항목의 영수증에 서명할 수 있는 주소(등록부의 현재 키, 덮은 위임장 판의 발급 키).
fn expected_signers(e: &HistoryEntry) -> Vec<String> {
    let mut out: Vec<String> = crate::agents::registered_address(&e.agent)
        .into_iter()
        .collect();
    if !e.mandate.is_empty() {
        let chain_id = crate::chain::active_chain().chain_id;
        if let Ok(owner) = crate::wallet::identity::current_root_owner() {
            if let Ok(Some(m)) = crate::agents::mandate_for(&e.agent, chain_id, &owner) {
                if m.id == e.mandate {
                    out.push(m.body.agent_address);
                }
            }
        }
    }
    out
}

/// 정산 성공 보고에 실린 영수증을 검증해 붙인다. 맞지 않으면 버리고 기록만 남긴다.
pub(super) fn attach(e: &mut HistoryEntry, note: Option<&SignedNote>) {
    let Some(note) = note else { return };
    if e.agent.is_empty() {
        return;
    }
    let chain_id = crate::chain::active_chain().chain_id;
    if verify(e, note, &expected_signers(e), chain_id) {
        e.receipt = Some(note.clone());
    } else {
        eprintln!("[history] 영수증 검증 실패로 버림: {}", e.id);
    }
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
