// 결제 승인 요청 파일 작성과 single-flight 슬롯 획득.
// 활성 체인·계정을 요청에 각인하고 `hard_link`로 원자 등록해 동시 승인 경합을 막는다.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::erc8004::AgentTrust;
use crate::{tf, ts};

use super::{now_secs, request_path, result_path, PaymentRequest};

/// 대기 중인 결제 요청 파일 존재 여부(single-flight 사전 검사).
pub fn has_pending() -> bool {
    request_path().map(|p| p.exists()).unwrap_or(false)
}

/// 유닉스 나노초 기반 요청 ID.
pub fn new_id() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        .to_string()
}

/// 온체인 송금 요청(`kind = "transfer"`)을 작성하고 `(id, 반영된 agent, 익스플로러 접두사)`를 반환한다.
pub fn write_request_agent(
    token: &str,
    to: &str,
    amount: &str,
    memo: &str,
    agent: Option<AgentTrust>,
) -> Result<(String, Option<AgentTrust>, &'static str), String> {
    write_request_kind(
        token,
        to,
        amount,
        memo,
        crate::policy::KIND_TRANSFER,
        "",
        agent,
        None,
    )
}

/// x402 서명 요청(`kind = "x402"`, USDC)을 작성하고 `(id, 반영된 agent)`를 반환한다.
pub fn write_x402_request(
    to: &str,
    amount: &str,
    memo: &str,
    resource: &str,
    agent: Option<AgentTrust>,
    picked_chain: u64,
) -> Result<(String, Option<AgentTrust>), String> {
    write_request_kind(
        "USDC",
        to,
        amount,
        memo,
        crate::policy::KIND_X402,
        resource,
        agent,
        Some(picked_chain),
    )
    .map(|(id, agent, _)| (id, agent))
}

/// 결제 요청 공통 작성기. 반환: `(요청 id, 체인 필터 후 agent, 각인한 체인의 익스플로러 접두사)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn write_request_kind(
    token: &str,
    to: &str,
    amount: &str,
    memo: &str,
    kind: &str,
    resource: &str,
    agent: Option<AgentTrust>,
    pin: Option<u64>,
) -> Result<(String, Option<AgentTrust>, &'static str), String> {
    let id = new_id();
    let chain = crate::chain::active_chain();
    let chain_id = chain.chain_id;
    // x402는 요구 선택 시점 체인(`pin`)과 각인 시점 체인이 단일 읽기에서 일치해야 한다.
    if pin.is_some_and(|p| p != chain_id) {
        return Err(ts!(
            "결제를 준비하는 사이 네트워크가 바뀌었어요. 아무것도 결제하지 않았습니다 — 다시 시도하세요.",
            "The network changed while this payment was being prepared. Nothing was paid — try again."
        )
        .into());
    }
    // 활성 계정을 읽지 못하면 출금 계정이 불명확하므로 요청을 생성하지 않는다.
    let account = crate::wallet::active_account()?;
    // 조회와 요청 작성 사이에 네트워크가 바뀌었으면 다른 체인의 대조 결과를 버린다.
    let agent = agent.filter(|a| a.chain_id == chain_id);
    let req = PaymentRequest {
        id: id.clone(),
        token: token.to_string(),
        to: to.to_string(),
        amount: amount.to_string(),
        memo: memo.to_string(),
        created: now_secs(),
        kind: kind.to_string(),
        resource: resource.to_string(),
        chain_id,               // 요청 시점 활성 체인 각인(승인 시 GUI가 대조)
        account: account.index, // 요청 시점 활성 계정 각인(승인 시 GUI가 대조)
        from: account.address,
        agent: agent.clone(),
        lease: true,
    };
    let json = serde_json::to_string_pretty(&req)
        .map_err(|e| tf!("직렬화 실패: {e}", "Couldn't serialize the request: {e}"))?;

    // 원자적 single-flight 획득(이미 요청이 대기 중이면 실패).
    claim_request_file(&request_path()?, json.as_bytes())?;

    // 슬롯 획득 후 이전 요청의 잔여 결과 파일을 정리한다.
    if let Ok(p) = result_path() {
        let _ = fs::remove_file(p);
    }
    Ok((id, agent, chain.explorer_tx_prefix))
}

/// 임시 파일에 전체 내용을 쓰고 `sync_all`한 뒤 `hard_link`로 원자 등록해 single-flight를 획득한다.
/// 중간 종료 시 반쪽 파일이 남지 않으며, 이미 요청이 있으면 `AlreadyExists`로 거절된다.
pub(super) fn claim_request_file(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let tmp = path.with_file_name(format!(
        ".{}.{}.{}.tmp",
        path.file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id(),
        new_id()
    ));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = opts.open(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(tf!(
            "요청 파일 저장 실패: {e}",
            "Couldn't write the request file: {e}"
        ));
    }
    let linked = fs::hard_link(&tmp, path);
    let _ = fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(ts!("이미 승인 대기 중인 결제가 있어요. 먼저 처리한 뒤 다시 요청하세요.", "A payment is already waiting for approval. Let the user handle it, then ask again.").into())
        }
        Err(e) => Err(tf!(
            "요청 파일 생성 실패: {e}",
            "Couldn't create the request file: {e}"
        )),
    }
}
