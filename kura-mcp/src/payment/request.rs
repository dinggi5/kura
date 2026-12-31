// 결제 승인 요청 파일 작성과 single-flight 슬롯 획득.
// 활성 체인·계정을 요청에 각인하고 `hard_link`로 원자 등록해 동시 승인 경합을 막는다.

use crate::policy::{self, PaymentSlot};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::erc8004::AgentTrust;
use crate::{tf, ts};

use super::{now_secs, request_path, PaymentRequest};

/// 대기 중인 결제 요청 파일 존재 여부(single-flight 사전 검사).
pub fn has_pending() -> bool {
    request_path().map(|p| p.exists()).unwrap_or(false)
}

pub fn new_id() -> String {
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut bytes = [0u8; 16];
        if fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .is_ok()
        {
            return format!("{:032x}", u128::from_be_bytes(bytes));
        }
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        "{:016x}{:08x}{:08x}",
        nanos as u64,
        std::process::id(),
        n as u32
    )
}

#[derive(Debug)]
pub struct ClaimedRequest {
    pub id: String,
    /// 요청 작성 시점에 고정한 데이터 폴더(대기·정산·영수증·캐시가 같은 폴더를 보도록 유지).
    pub dir: PathBuf,
    pub agent: Option<AgentTrust>,
    pub root_owner: Option<String>,
    pub from: String,
    /// 요청에 서명한 에이전트 키 주소(키 없는 연결이면 None). 영수증은 같은 키일 때만 서명한다.
    pub agent_address: Option<String>,
    pub(crate) explorer: &'static str,
}

/// 프로젝트 이름을 각인하는 송금 요청을 작성하고 고정된 폴더 포함한 전체 정보를 반환한다.
pub(crate) fn write_transfer_request_with(
    token: &str,
    to: &str,
    amount: &str,
    memo: &str,
    agent: Option<AgentTrust>,
    project: &str,
) -> Result<ClaimedRequest, String> {
    write_request_kind(
        token,
        to,
        amount,
        memo,
        crate::policy::KIND_TRANSFER,
        "",
        agent,
        None,
        &[],
        X402RequestMeta {
            project,
            ..X402RequestMeta::default()
        },
    )
}

/// 온체인 송금 요청(`kind = "transfer"`)을 작성하고 `(id, 반영된 agent, 익스플로러 접두사)`를 반환한다.
pub fn write_request_agent(
    token: &str,
    to: &str,
    amount: &str,
    memo: &str,
    agent: Option<AgentTrust>,
) -> Result<(String, Option<AgentTrust>, &'static str), String> {
    write_request_agent_with(token, to, amount, memo, agent, "")
}

/// 프로젝트 이름을 함께 각인하는 송금 요청(빈 문자열은 프로젝트 없음).
pub fn write_request_agent_with(
    token: &str,
    to: &str,
    amount: &str,
    memo: &str,
    agent: Option<AgentTrust>,
    project: &str,
) -> Result<(String, Option<AgentTrust>, &'static str), String> {
    write_transfer_request_with(token, to, amount, memo, agent, project)
        .map(|r| (r.id, r.agent, r.explorer))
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
    let url =
        reqwest::Url::parse(resource).map_err(|_| ts!("URL을 확인하십시오.", "Check the URL."))?;
    write_x402_request_with_owner(to, amount, memo, resource, agent, picked_chain, &[url])
        .map(|r| (r.id, r.agent))
}

pub(crate) fn write_x402_request_with_owner(
    to: &str,
    amount: &str,
    memo: &str,
    resource: &str,
    agent: Option<AgentTrust>,
    picked_chain: u64,
    hops: &[reqwest::Url],
) -> Result<ClaimedRequest, String> {
    write_x402_request_with_project(to, amount, memo, resource, agent, picked_chain, hops, "")
}

/// 프로젝트 이름을 함께 각인하는 x402 서명 요청(빈 문자열은 프로젝트 없음).
#[allow(clippy::too_many_arguments)]
pub fn write_x402_request_with_project(
    to: &str,
    amount: &str,
    memo: &str,
    resource: &str,
    agent: Option<AgentTrust>,
    picked_chain: u64,
    hops: &[reqwest::Url],
    project: &str,
) -> Result<ClaimedRequest, String> {
    let meta = X402RequestMeta {
        project,
        ..X402RequestMeta::default()
    };
    write_x402_request_with_options(to, amount, memo, resource, agent, picked_chain, hops, meta)
}

/// 요청에 각인하는 부가 선택지.
#[derive(Clone, Copy, Debug, Default)]
pub struct X402RequestMeta<'a> {
    /// 프로젝트 이름(빈 문자열은 없음).
    pub project: &'a str,
    /// 참이면 앱은 승인 창 없이 자율 승인만 시도한다. 서명 키가 반드시 있어야 한다.
    pub headless_auto_only: bool,
    /// `KURA_AGENT` 대신 쓸 에이전트 id(워커). 지정하면 키 없는 연결을 허용하지 않는다.
    pub agent_override: Option<&'a str>,
}

/// 무인·에이전트 지정 선택지까지 받는 x402 서명 요청.
#[allow(clippy::too_many_arguments)]
pub fn write_x402_request_with_options(
    to: &str,
    amount: &str,
    memo: &str,
    resource: &str,
    agent: Option<AgentTrust>,
    picked_chain: u64,
    hops: &[reqwest::Url],
    meta: X402RequestMeta<'_>,
) -> Result<ClaimedRequest, String> {
    write_request_kind(
        "USDC",
        to,
        amount,
        memo,
        crate::policy::KIND_X402,
        resource,
        agent,
        Some(picked_chain),
        hops,
        meta,
    )
}

/// 빈 이름은 프로젝트 없음이고, 그 밖에는 공용 규칙(`project_ok`)을 지켜야 한다.
pub fn check_project(project: &str) -> Result<(), String> {
    if project.is_empty() || crate::policy::project_ok(project) {
        return Ok(());
    }
    Err(tf!(
        "프로젝트 이름은 앞뒤 공백·제어 문자 없이 {}자 이내여야 합니다. 아무것도 결제하지 않았습니다.",
        "A project name must be at most {} characters, without leading or trailing spaces or control characters. Nothing was paid.",
        crate::policy::PROJECT_MAX_CHARS
    ))
}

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
    hops: &[reqwest::Url],
    meta: X402RequestMeta<'_>,
) -> Result<ClaimedRequest, String> {
    let project = meta.project;
    check_project(project)?;
    let dir = crate::wallet::data_dir()?;
    let id = new_id();
    let chain = crate::chain::active_chain_in(&dir);
    let chain_id = chain.chain_id;
    // x402는 요구 선택 시점 체인(`pin`)과 각인 시점 체인이 단일 읽기에서 일치해야 한다.
    if pin.is_some_and(|p| p != chain_id) {
        return Err(ts!(
            "결제를 준비하는 사이 네트워크가 바뀌었습니다. 아무것도 결제하지 않았습니다 — 다시 시도하십시오.",
            "The network changed while this payment was being prepared. Nothing was paid — try again."
        )
        .into());
    }
    // 대기 중 지갑을 교체해도 서명 계정과 소유자는 같은 시점의 정보를 쓴다.
    let wallet = crate::wallet::wallet_status_in(&dir)?;
    let account = wallet
        .accounts
        .iter()
        .find(|a| a.index == wallet.account)
        .ok_or(ts!(
            "현재 계정을 찾지 못했습니다.",
            "Couldn't find the active account"
        ))?;
    let root_owner = wallet
        .accounts
        .iter()
        .find(|a| a.index == 0)
        .map(|a| a.address.clone())
        .filter(|a| !a.is_empty());
    // 조회와 요청 작성 사이에 네트워크가 바뀌었으면 다른 체인의 대조 결과를 버린다.
    let agent = agent.filter(|a| a.chain_id == chain_id);
    let taint = crate::taint::evaluate_payment_taint_in(&dir, root_owner.as_deref(), hops, to);
    super::heartbeat::require_taint_in(&dir)?;
    if meta.headless_auto_only {
        super::heartbeat::require_headless_auto_in(&dir)?;
    }
    let mut req = PaymentRequest {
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
        from: account.address.clone(),
        agent: agent.clone(),
        lease: true,
        result_protocol: 2,
        taint,
        project: project.to_string(),
        agent_sig: None,
        headless_auto_only: meta.headless_auto_only,
    };
    // 출처 추적까지 확정한 최종 필드에 서명해 GUI가 같은 값을 그대로 검증하게 한다.
    req.agent_sig =
        crate::agent::sign_request_for_in(&dir, &request_fields(&req), meta.agent_override)?;
    // 무인 요청은 서명으로만 출처를 증명하므로 서명 없이는 쓰지 않는다.
    if meta.headless_auto_only && req.agent_sig.is_none() {
        return Err(ts!(
            "무인 결제 요청에 서명할 키가 없습니다. 아무것도 결제하지 않았습니다.",
            "No key to sign this unattended payment request. Nothing was paid."
        )
        .into());
    }
    let agent_address = req.agent_sig.as_ref().map(|s| s.address.clone());
    let json = serde_json::to_string_pretty(&req)
        .map_err(|e| tf!("요청을 직렬화하지 못했습니다: {e}", "Couldn't serialize the request: {e}"))?;

    claim_request_file(&dir, &id, json.as_bytes())?;
    if let Some(address) = &agent_address {
        super::handoff::remember(&id, address);
    }
    Ok(ClaimedRequest {
        id,
        dir,
        agent,
        root_owner,
        from: req.from,
        agent_address,
        explorer: chain.explorer_tx_prefix,
    })
}

/// 요청 서명 범위(임대·결과 프로토콜·ERC-8004 대조 결과 제외).
pub(super) fn request_fields(req: &PaymentRequest) -> crate::policy::RequestFields<'_> {
    crate::policy::RequestFields {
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

pub(super) fn claim_request_file(dir: &Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let tmp = dir.join(format!(
        ".payment_request.{}.{}.tmp",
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
    let mut file = opts.open(&tmp).map_err(|e| {
        tf!(
            "요청 파일을 저장하지 못했습니다: {e}",
            "Couldn't write the request file: {e}"
        )
    })?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(tf!(
            "요청 파일을 저장하지 못했습니다: {e}",
            "Couldn't write the request file: {e}"
        ));
    }
    let linked = claim_prepared(dir, id, &tmp);
    let _ = fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(ts!(
            "승인 대기 중인 결제가 있습니다. 먼저 처리한 뒤 다시 요청하십시오.",
            "A payment is already waiting for approval. Let the user handle it, then ask again."
        )
        .into()),
        Err(e) => Err(tf!(
            "요청 파일을 만들지 못했습니다: {e}",
            "Couldn't create the request file: {e}"
        )),
    }
}

fn claim_prepared(dir: &Path, id: &str, tmp: &Path) -> std::io::Result<()> {
    use std::io::ErrorKind;
    let attempt = policy::attempt_path(dir, id).ok_or(ErrorKind::InvalidInput)?;
    let result = policy::result_file_path(dir, id).ok_or(ErrorKind::InvalidInput)?;
    let slot = PaymentSlot::acquire_timeout(dir, std::time::Duration::from_millis(500))
        .map_err(std::io::Error::other)?;
    if slot.request_path().try_exists()? || attempt.try_exists()? || result.try_exists()? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    match fs::read(dir.join("payment_result.json")) {
        Ok(raw) => {
            if serde_json::from_slice::<serde_json::Value>(&raw).is_ok_and(|v| v["id"] == id) {
                return Err(ErrorKind::AlreadyExists.into());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    slot.claim(tmp)
}
