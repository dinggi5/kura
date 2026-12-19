// 결제 흐름의 단계 사이에서 영수증에 필요한 값을 프로세스 안에서만 짧게 인계한다.
// 요청 서명 키 주소는 요청 id → 결제 인가 nonce로, 서명한 영수증의 본문 해시는 정산 tx로 찾는다.

use std::sync::Mutex;

use super::PaymentResult;

/// 대기가 중도 취소된 요청이 남아도 메모리가 자라지 않게 하는 상한.
const MAX_ENTRIES: usize = 16;

#[derive(PartialEq, Eq)]
enum Key {
    Request(String),
    Nonce(String),
    SettleTx(String),
}

type Slots = Mutex<Vec<(Key, String)>>;

static SIGNERS: Slots = Mutex::new(Vec::new());
static DIGESTS: Slots = Mutex::new(Vec::new());

fn with<T>(slots: &Slots, f: impl FnOnce(&mut Vec<(Key, String)>) -> T) -> T {
    let mut list = slots.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut list)
}

fn take_from(slots: &Slots, key: Key) -> Option<String> {
    with(slots, |list| {
        let i = list.iter().position(|(k, _)| *k == key)?;
        Some(list.remove(i).1)
    })
}

fn push(list: &mut Vec<(Key, String)>, key: Key, value: &str) {
    list.retain(|(k, _)| *k != key);
    if list.len() >= MAX_ENTRIES {
        list.remove(0);
    }
    list.push((key, value.to_string()));
}

/// 요청 파일을 올린 직후 서명 키 주소를 기억한다.
pub(super) fn remember(id: &str, address: &str) {
    with(&SIGNERS, |list| {
        push(list, Key::Request(id.to_string()), address)
    });
}

/// 승인 결과가 나오면 요청 id 대신 결제 인가 nonce로 옮긴다(승인되지 않았으면 버린다).
pub(super) fn bind(id: &str, result: Option<&PaymentResult>) {
    let Some(address) = take_from(&SIGNERS, Key::Request(id.to_string())) else {
        return;
    };
    let nonce = result
        .filter(|r| r.status == "approved" && r.id == id)
        .and_then(|r| r.x402.as_ref())
        .map(|p| p.authorization.nonce.to_ascii_lowercase());
    if let Some(nonce) = nonce.filter(|n| !n.is_empty()) {
        with(&SIGNERS, |list| push(list, Key::Nonce(nonce), &address));
    }
}

/// 정산 단계에서 요청 서명 키 주소를 한 번만 꺼낸다.
pub(crate) fn take_signer(nonce: &str) -> Option<String> {
    take_from(&SIGNERS, Key::Nonce(nonce.to_ascii_lowercase()))
}

/// 영수증을 서명해 기록했으면 본문 해시를 결과 응답에 보이도록 남긴다.
pub(crate) fn note_receipt(settle_tx: &str, sha256: &str) {
    let key = Key::SettleTx(settle_tx.to_ascii_lowercase());
    with(&DIGESTS, |list| push(list, key, sha256));
}

/// 결과 응답을 만들 때 한 번만 꺼낸다.
pub fn take_receipt_sha256(settle_tx: &str) -> Option<String> {
    take_from(&DIGESTS, Key::SettleTx(settle_tx.to_ascii_lowercase()))
}

/// 승인 대기 없이 정산 단계만 검증하는 테스트용 인계.
#[cfg(test)]
pub(crate) fn remember_nonce(nonce: &str, address: &str) {
    let key = Key::Nonce(nonce.to_ascii_lowercase());
    with(&SIGNERS, |list| push(list, key, address));
}
