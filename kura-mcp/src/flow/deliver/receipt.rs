// 조달 영수증: 정산이 확인되고 본문을 끝까지 받은 결제에만 요청 서명 키로 서명해 정산 기록에 붙인다.
// 지갑 앱은 등록부 주소로 서명을 검증해 내역에 붙이고, 구버전 앱은 모르는 칸이라 무시한다.

use crate::fetch::FetchedBody;
use crate::payment::{self, SettlementRecord};
use kura_shared::{ReceiptBody, SignedNote, RECEIPT_KIND};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 받은 원본 바이트를 그대로 되살릴 수 있을 때만 `(SHA-256, 크기)`를 낸다.
pub(super) fn content_digest(body: &FetchedBody) -> Option<(String, u64)> {
    if body.incomplete || body.save_failed {
        return None;
    }
    let bytes: &[u8] = match &body.image {
        Some(image) => &image.data,
        // 자르지도 파일로 넘기지도 않은 텍스트는 손실 없는 UTF-8 변환일 때 원본과 같다.
        None if body.saved_file.is_empty()
            && body.saving_file.is_empty()
            && !body.text.contains(char::REPLACEMENT_CHARACTER) =>
        {
            body.text.as_bytes()
        }
        None => return None,
    };
    (bytes.len() == body.bytes).then(|| (sha256_hex(bytes), body.bytes as u64))
}

/// 쿼리·조각·인증정보를 지운 리소스 URL(영수증에 비밀 토큰이 남지 않게).
pub(super) fn receipt_url(resource: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(resource) else {
        return String::new();
    };
    url.set_query(None);
    url.set_fragment(None);
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.to_string()
}

/// 영수증 본문에 들어갈 결제·응답 정보.
pub(super) struct ReceiptInput<'a> {
    pub(super) record: &'a SettlementRecord,
    pub(super) pay_to: &'a str,
    pub(super) amount: &'a str,
    pub(super) method: &'a str,
    pub(super) resource: &'a str,
    pub(super) project: &'a str,
    pub(super) content_type: &'a str,
    /// `content_digest` 결과(없으면 영수증을 만들지 않는다).
    pub(super) digest: Option<(String, u64)>,
}

pub(super) fn receipt_body(input: &ReceiptInput<'_>, agent: &str, now: u64) -> Option<ReceiptBody> {
    let (sha256, bytes) = input.digest.clone()?;
    input.record.success.then(|| ReceiptBody {
        v: 1,
        kind: RECEIPT_KIND.into(),
        chain_id: input.record.chain_id,
        nonce: input.record.nonce.clone(),
        settle_tx: input.record.tx.clone(),
        pay_to: input.pay_to.into(),
        amount: input.amount.into(),
        method: input.method.into(),
        url: receipt_url(input.resource),
        received_at: now,
        sha256,
        bytes,
        content_type: input.content_type.into(),
        project: input.project.into(),
        agent: agent.into(),
    })
}

/// 요청을 서명한 키(`signer`)가 지금도 같을 때만 서명한 영수증과 본문 해시를 낸다.
/// `agent_override`가 있으면 환경변수 대신 그 id의 키로 서명한다(폴더 미지정 시 현재 데이터 폴더).
pub(super) fn sign_in(
    dir: Option<&Path>,
    input: &ReceiptInput<'_>,
    signer: &str,
    agent_override: Option<&str>,
) -> Option<(SignedNote, String)> {
    let owned;
    let dir = match (dir, agent_override) {
        (Some(d), _) => Some(d),
        (None, Some(_)) => {
            owned = crate::wallet::data_dir().ok()?;
            Some(owned.as_path())
        }
        (None, None) => None,
    };
    let me = dir
        .map(|d| crate::agent::current_for_in(d, agent_override))
        .unwrap_or_else(crate::agent::current)?;
    let body = receipt_body(input, &me.id, payment::now_secs())?;
    let note = dir
        .map(|d| crate::agent::sign_receipt_for_in(d, &body, signer, agent_override))
        .unwrap_or_else(|| crate::agent::sign_receipt(&body, signer))?;
    Some((note, body.sha256))
}

pub(super) fn write_in(
    dir: Option<&Path>,
    record: &SettlementRecord,
    receipt: Option<SignedNote>,
) -> bool {
    let res = match dir {
        Some(d) => payment::record_settlement_receipt_in(d, record, receipt),
        None => payment::record_settlement_receipt(record, receipt),
    };
    match res {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[kura] 정산 기록 실패: {e}");
            false
        }
    }
}

/// 본문을 받는 동안 흐름이 취소돼도 정산 결과는 남도록, 미룬 기록은 드롭될 때 영수증 없이 쓴다.
pub(super) struct Deferred {
    dir: Option<PathBuf>,
    record: Option<SettlementRecord>,
}

impl Deferred {
    pub(super) fn new(dir: Option<PathBuf>, record: SettlementRecord) -> Self {
        Self {
            dir,
            record: Some(record),
        }
    }

    pub(super) fn record(&self) -> Option<&SettlementRecord> {
        self.record.as_ref()
    }

    /// 영수증과 함께 한 건으로 기록하고, 기록했으면 본문 해시를 결과 응답에 넘긴다.
    pub(super) fn finish(mut self, signed: Option<(SignedNote, String)>) {
        let Some(record) = self.record.take() else {
            return;
        };
        let (receipt, sha256) = signed.unzip();
        if write_in(self.dir.as_deref(), &record, receipt) {
            if let Some(sha256) = sha256 {
                payment::note_receipt(&record.tx, &sha256);
            }
        }
    }
}

impl Drop for Deferred {
    fn drop(&mut self) {
        if let Some(record) = self.record.take() {
            write_in(self.dir.as_deref(), &record, None);
        }
    }
}
