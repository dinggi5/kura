// 결제 승인 IPC + AI 연결 상태.
//
// MCP 서버가 ~/.jigap 에 결제 요청 파일을 쓰면, GUI 프로세스가 승인·서명 후 결과 파일을 기록한다.
// 비밀번호와 개인키 접근은 GUI 프로세스에만 머물며 잠금·한도·내역은 기존 송금 경로를 재사용한다.

use crate::i18n::{tf, ts};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::store::{jigap_dir, now_secs, write_json};
use crate::transfer::{send_eth_checked, send_usdc_checked};
use crate::x402::{sign_x402_payment, X402Payment};

/// AI 에이전트가 보낸 결제 요청 1건(비밀 정보 미포함).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct PaymentRequest {
    /// 요청 고유 ID(유닉스 나노초 문자열, 결과 매칭용).
    pub(crate) id: String,
    /// "USDC" | "ETH".
    pub(crate) token: String,
    /// 받는 주소.
    pub(crate) to: String,
    /// 금액(십진수 문자열).
    pub(crate) amount: String,
    /// 승인 창에 표시할 결제 메모.
    pub(crate) memo: String,
    /// 요청 생성 유닉스 초(카운트다운 및 만료 판정용).
    pub(crate) created: u64,
    /// "transfer"(온체인 송금, 기본) | "x402"(EIP-3009 오프체인 서명).
    #[serde(default = "default_kind")]
    pub(crate) kind: String,
    /// x402 결제 대상 리소스 URL(transfer 이면 빈 문자열).
    #[serde(default)]
    pub(crate) resource: String,
    /// 요청 생성 시점의 체인 ID(0 이면 미각인 하위 호환). 승인 시 현재 활성 체인과 다르면 거부한다.
    #[serde(default)]
    pub(crate) chain_id: u64,
    /// 요청 생성 시점의 활성 계정 인덱스와 주소(`from` 이 비어 있으면 계정 0 요청으로 간주).
    /// 승인 시 현재 활성 계정과 다르면 거부하고 승인 작업 전체를 이 계정으로 고정한다.
    #[serde(default)]
    pub(crate) account: u32,
    #[serde(default)]
    pub(crate) from: String,
    /// ERC-8004 에이전트 대조 결과(에이전트 번호가 포함된 x402 요청에만 설정).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) agent: Option<AgentTrust>,
    /// MCP 가 대기 중 요청 파일의 수정 시각(임대)을 갱신하는지 여부.
    /// true 인 요청은 갱신이 `REQUEST_LEASE_SECS` 이상 끊기면 비활성으로 간주한다.
    #[serde(default)]
    pub(crate) lease: bool,
}

/// MCP 가 온체인 ERC-8004 레지스트리에서 대조한 사실(`kura-mcp` 의 `erc8004::AgentTrust` 와 JSON 계약 공유).
/// `wallet_check` = match | differs | unset | unknown, `domain_check` = match | differs | unknown.
/// 무허가 레지스트리이므로 안전 판정이 아닌 일치·불일치·미확인 사실만 전달한다.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct AgentTrust {
    pub(crate) agent_id: u64,
    pub(crate) chain_id: u64,
    pub(crate) registered: bool,
    pub(crate) wallet: String,
    pub(crate) wallet_check: String,
    pub(crate) uri_domain: String,
    pub(crate) resource_domain: String,
    pub(crate) domain_check: String,
    /// `None` 은 조회 불가(0 과 구분).
    pub(crate) feedback_clients: Option<u32>,
}

fn default_kind() -> String {
    crate::policy::KIND_TRANSFER.to_string()
}

/// 에이전트 신원 주장이 온체인 정보와 모순되는지 판별한다.
/// 모순이 있으면 자율 승인을 차단해 사용자가 승인 창에서 경고를 직접 확인하도록 돌린다(`None` 은 통과).
pub(crate) fn agent_contradicts(agent: Option<&AgentTrust>) -> bool {
    match agent {
        None => false,
        Some(a) => !a.registered || a.wallet_check == "differs" || a.domain_check == "differs",
    }
}

/// 요청에 각인된 체인이 현재 활성 체인과 일치하는지 검증한다(`chain_id == 0` 은 하위 호환으로 통과).
pub(crate) fn ensure_request_chain(req: &PaymentRequest) -> Result<(), String> {
    if req.chain_id != 0 && req.chain_id != crate::chain::active_chain().chain_id {
        return Err(
            ts!("결제 요청이 만들어진 네트워크와 현재 네트워크가 달라요 — 네트워크를 확인하고 다시 요청하세요.", "This request was made on a different network than the one you're on now — check the network and ask again.")
                .into(),
        );
    }
    Ok(())
}

/// 요청에 각인된 계정이 현재 활성 계정과 일치하는지 검증한다(승인·자율 경로 공용).
pub(crate) fn ensure_request_account(req: &PaymentRequest) -> Result<(), String> {
    if req.from.is_empty() {
        // 미각인 요청(구버전 MCP)은 계정 0 기준이므로 현재 활성이 계정 0 일 때만 허용한다.
        if let Ok(w) = crate::wallet::read_encrypted() {
            if w.active_account().index != 0 {
                return Err(ts!(
                    "이 결제 요청엔 계정 정보가 없어요(옛 AI 연결). 계정 1로 바꾸거나, AI 연결을 다시 한 뒤 요청하세요.",
                    "This request carries no account (an older AI connection made it). Switch to Account 1, or reconnect the AI and ask again."
                )
                .into());
            }
        }
        return Ok(());
    }
    let active = crate::wallet::active_account()?;
    if active.index != req.account || !active.address.eq_ignore_ascii_case(&req.from) {
        return Err(ts!(
            "결제 요청이 만들어진 계정과 지금 계정이 달라요 — 계정을 확인하고 다시 요청하세요.",
            "This request was made for a different account than the one that's active now — check the account and ask again."
        )
        .into());
    }
    Ok(())
}

/// 승인 작업을 고정할 계정 인덱스(미각인 요청은 계정 0).
pub(crate) fn request_account_index(req: &PaymentRequest) -> u32 {
    if req.from.is_empty() {
        0
    } else {
        req.account
    }
}

/// 결제 요청 처리 결과(GUI 기록, MCP 읽기).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct PaymentResult {
    pub(crate) id: String,
    /// "approved" | "rejected" | "failed" | "unknown".
    pub(crate) status: String,
    /// transfer 승인·불명 시 tx 해시, 그 외 빈 문자열.
    pub(crate) tx_hash: String,
    /// rejected/failed/unknown 사유.
    pub(crate) detail: String,
    /// x402 승인 시 서명된 결제 인가 페이로드.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) x402: Option<X402Payment>,
}

/// GUI 생존 하트비트. MCP 는 이 파일이 신선할 때만 결제 요청을 생성한다.
#[derive(Serialize, Deserialize)]
struct Heartbeat {
    ts: u64,
    /// WebView 가 실제로 승인 창을 띄울 수 있는 상태인지 여부(하위 호환 기본 true).
    /// 창을 여러 번 깨워도 프론트 폴링이 복구되지 않으면 false 로 내려 MCP 가 즉시 거절하게 한다.
    #[serde(default = "ui_ok_default")]
    ui_ok: bool,
    /// 앱이 지원하는 결제 방식 목록(하트비트 공지와 승인 처리 분기를 `policy::kinds_supported` 로 통일).
    #[serde(default = "kinds_default")]
    kinds: Vec<String>,
}

fn ui_ok_default() -> bool {
    true
}

/// `kinds` 필드가 없는 구버전 하트비트 호환 기본값.
fn kinds_default() -> Vec<String> {
    crate::policy::kinds_legacy()
}

/// 앱이 처리할 수 있는 결제 방식 목록(`approve_payment`·`auto_approve_payment` 와 일치).
fn supported_kinds() -> Vec<String> {
    crate::policy::kinds_supported()
}

fn request_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("payment_request.json"))
}

fn result_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("payment_result.json"))
}

fn heartbeat_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("app_alive.json"))
}

/// 대기 중인 결제 요청을 읽는다(없거나 파싱 실패 시 None).
pub(crate) fn read_request() -> Option<PaymentRequest> {
    request_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
}

/// MCP 승인 대기 제한 시간(초, `kura-mcp` 의 `APPROVAL_TIMEOUT` 과 동일).
const APPROVAL_WINDOW_SECS: u64 = 300;
/// GUI 가 MCP 보다 먼저 요청을 포기하지 않도록 두는 만료 유예(초).
const STALE_GRACE_SECS: u64 = 60;

/// 만료됐거나 벽시계 역전으로 유예 이상 미래인 요청인지 판별한다.
/// MCP 비정상 종료로 남은 고아 파일이나 미래 시각 파일이 팝오버를 영구 고정하는 것을 막는다.
fn is_stale(req: &PaymentRequest) -> bool {
    let now = now_secs();
    if req.created > now.saturating_add(STALE_GRACE_SECS) {
        return true;
    }
    now.saturating_sub(req.created) > APPROVAL_WINDOW_SECS + STALE_GRACE_SECS
}

/// 요청의 남은 승인 시간(초, 프론트 카운트다운과 동일한 5분 기준).
pub(crate) fn secs_left(req: &PaymentRequest, now: u64) -> u64 {
    APPROVAL_WINDOW_SECS.saturating_sub(now.saturating_sub(req.created))
}

/// 현재 유효한 대기 결제 요청을 반환한다. 팝오버 고정(tray)과 승인 모달이 같은 단일 기준을 쓴다.
pub(crate) fn live_request() -> Option<PaymentRequest> {
    read_request().filter(|r| !is_stale(r) && !lease_lapsed(r))
}

/// 임대 갱신(`lease = true`)이 끊긴 요청인지 판별한다.
/// 절전 복귀 등으로 갱신이 재개될 수 있으므로 여기서 파일을 삭제하지 않고 표시·승인만 차단한다.
fn lease_lapsed(req: &PaymentRequest) -> bool {
    let age = request_path()
        .ok()
        .and_then(|p| fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
        .map(|d| d.as_secs());
    crate::policy::lease_lapsed(req.lease, age)
}

/// 유효한 승인 대기 요청 존재 여부(프론트 신호 대신 백엔드 상태에서 직접 파생해 경합을 차단).
pub(crate) fn has_pending() -> bool {
    live_request().is_some()
}

/// 처리 결과를 기록하고 해당 대기 요청 파일을 제거한다(single-flight 해제).
/// 결과 파일은 단일 슬롯이므로 이 결과의 요청 ID 가 현재 대기 중일 때만 결과·요청 파일을 건드려
/// 늦게 끝난 승인이 후속 요청의 결과나 파일을 덮어쓰는 것을 막는다.
pub(crate) fn resolve_request(result: &PaymentResult) -> Result<(), String> {
    let pending = read_request().map(|r| r.id);
    if !owns_pending(pending.as_deref(), &result.id) {
        return Ok(());
    }
    write_json(result_path()?, result)?;
    // 판정 직후 다른 요청으로 교체됐으면 지우지 않도록 ID 일치 시에만 삭제한다.
    if let Ok(p) = request_path() {
        crate::policy::remove_request_if_mine(&p, &result.id);
    }
    Ok(())
}

/// 결과가 현재 대기 중인 요청의 것인지 확인한다.
fn owns_pending(pending_id: Option<&str>, result_id: &str) -> bool {
    pending_id == Some(result_id)
}

/// 현재 진행 중인 승인 수(실제 동시 실행은 `begin_approval` 이 1건으로 제한, RAII Drop 대칭용 카운터).
static APPROVALS_IN_FLIGHT: AtomicU64 = AtomicU64::new(0);

/// 승인 시작, 거부, 감시 스레드의 실패 처리 간 순서 역전(이중 결제)을 막는 직렬화 잠금.
static APPROVAL_ARBITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 승인 처리 구간을 표시하는 RAII 가드(조기 반환 시 Drop 이 카운터를 복원).
pub(crate) struct ApprovalGuard;

impl ApprovalGuard {
    /// `begin_approval` 잠금 내부에서만 호출한다.
    fn acquire() -> Self {
        APPROVALS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ApprovalGuard {
    fn drop(&mut self) {
        APPROVALS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 승인 처리를 시작하고 RAII 가드를 반환한다.
/// 이미 진행 중인 승인이 있거나, 업데이트 설치 중이거나, 요청이 취소·만료·중복 처리 대상이면 거절한다.
/// 순차 재시도(이전 승인이 끝난 뒤의 새 요청)는 한도·신뢰 주소·중복 결제 감지가 담당한다.
pub(crate) fn begin_approval(req: &PaymentRequest) -> Result<ApprovalGuard, String> {
    let _lock = APPROVAL_ARBITER.lock().map_err(|_| {
        ts!(
            "승인을 시작할 수 없어요. 앱을 다시 시작해 주세요.",
            "Couldn't start the approval. Please restart the app."
        )
    })?;
    // 진행 중인 승인의 시도 기록을 덮어쓰지 않도록 기록 접근 전에 겹침을 먼저 거절한다.
    if approval_in_flight() {
        return Err(in_flight_message());
    }
    // 업데이트 설치로 곧 재시작하므로 새 승인을 시작하지 않는다.
    if crate::update::installing() {
        return Err(ts!(
            "업데이트를 설치하는 중이에요. 앱이 다시 켜진 뒤 승인하세요.",
            "An update is installing. Approve once the app has restarted."
        )
        .into());
    }
    // 프로세스 간 잠금이 없으므로 순서 규약(GUI: 시도 기록 쓰기 -> 요청 확인, MCP: 요청 삭제 -> 시도 기록 읽기)을
    // 지켜 전송 시작을 MCP 가 놓치지 않게 한다. 기존 기록을 읽지 못하면 이중 결제 방지를 위해 거부한다.
    let Ok(prev) = read_attempt(&req.id) else {
        return Err(ts!(
            "이 결제의 처리 기록을 읽지 못했어요. 이미 나갔을 수 있어 다시 승인하지 않습니다 — 내역을 확인하세요.",
            "Couldn't read this payment's processing record. It may already have gone out, so it won't be approved again — check the history."
        )
        .into());
    };
    if !crate::policy::attempt_allows_retry(prev.as_ref()) {
        return Err(ts!(
            "이 결제는 이미 처리됐거나, 나갔는지 확인하지 못한 상태예요. 다시 승인하지 않습니다 — 내역을 확인하세요.",
            "This payment was already processed, or its outcome couldn't be confirmed. It won't be approved again — check the history."
        )
        .into());
    }
    let now = now_secs();
    write_attempt(&crate::policy::AttemptRecord {
        v: 1,
        id: req.id.clone(),
        state: crate::policy::ATTEMPT_SENDING.into(),
        kind: req.kind.clone(),
        chain_id: req.chain_id,
        started: now,
        updated: now,
        status: String::new(),
        tx_hash: String::new(),
        detail: String::new(),
        x402: None,
    })?;
    // 임대가 만료되지 않은 요청이 여전히 대기 중인지 파일에서 재확인한다.
    let pending = read_request().filter(|r| !lease_lapsed(r)).map(|r| r.id);
    if let Err(e) = admit_approval(pending.as_deref(), &req.id, false) {
        // 그사이 요청이 취소됐으면 기록한 sending 상태를 원복한다.
        restore_attempt(&req.id, prev.as_ref());
        return Err(e);
    }
    Ok(ApprovalGuard::acquire())
}

/// 동시 승인 거절 문구.
fn in_flight_message() -> String {
    ts!(
        "결제를 아직 처리하는 중이에요. 끝난 뒤 다시 시도하세요. 한참 이대로면 앱을 다시 시작해 주세요.",
        "A payment is still being processed. Try again once it finishes — and if it stays this way, restart the app."
    )
    .into()
}

/// 승인 결과를 시도 기록에 먼저 저장한 뒤 대기 요청의 결과 파일을 쓴다.
/// MCP 가 시간 초과로 요청을 거둔 뒤에도 시도 기록에서 최종 결과를 확인할 수 있어야 한다.
/// - Ok(approved) -> done, Ok(unknown) -> unknown(요청 소비)
/// - Err(NEEDS_PASSWORD) -> handed(사람 승인 전환), 그 외 Err -> failed(요청 유지)
pub(crate) fn finish_approval(
    req: &PaymentRequest,
    outcome: Result<PaymentResult, String>,
) -> Result<PaymentResult, String> {
    let started = read_attempt(&req.id)
        .ok()
        .flatten()
        .map(|r| r.started)
        .unwrap_or_else(now_secs);
    let mut rec = crate::policy::AttemptRecord {
        v: 1,
        id: req.id.clone(),
        state: String::new(),
        kind: req.kind.clone(),
        chain_id: req.chain_id,
        started,
        updated: now_secs(),
        status: String::new(),
        tx_hash: String::new(),
        detail: String::new(),
        x402: None,
    };
    match outcome {
        Ok(r) => {
            rec.state = if r.status == "unknown" {
                crate::policy::ATTEMPT_UNKNOWN
            } else {
                crate::policy::ATTEMPT_DONE
            }
            .into();
            rec.status = r.status.clone();
            rec.tx_hash = r.tx_hash.clone();
            rec.detail = r.detail.clone();
            rec.x402 = r.x402.as_ref().and_then(|p| serde_json::to_value(p).ok());
            let _ = write_attempt(&rec);
            // 결제는 완료됐으므로 결과 파일 쓰기 실패로 전체를 실패 반환하지 않는다(MCP 는 시도 기록에서 확인).
            if let Err(e) = resolve_request(&r) {
                eprintln!("[ipc] 결과 파일을 못 씀: {e}");
            }
            Ok(r)
        }
        // 자율 승인이 비밀번호 입력으로 넘어간 경우는 실패가 아닌 handed 로 기록한다.
        Err(e) if e == crate::session::NEEDS_PASSWORD => {
            rec.state = crate::policy::ATTEMPT_HANDED.into();
            let _ = write_attempt(&rec);
            Err(e)
        }
        Err(e) => {
            rec.state = crate::policy::ATTEMPT_FAILED.into();
            rec.status = "failed".into();
            rec.detail = e.clone();
            let _ = write_attempt(&rec);
            Err(e)
        }
    }
}

/// 송금 결과를 승인 결과로 변환한다. 불명(`SendError::Unknown`)은 요청을 소비하도록 `Ok(unknown)` 으로 매핑한다.
pub(crate) fn result_from_send(
    id: &str,
    sent: Result<String, crate::transfer::SendError>,
) -> Result<PaymentResult, String> {
    use crate::transfer::SendError;
    match sent {
        Ok(hash) => Ok(PaymentResult {
            id: id.to_string(),
            status: "approved".into(),
            tx_hash: hash,
            detail: String::new(),
            x402: None,
        }),
        Err(SendError::Unknown { hash, msg }) => Ok(PaymentResult {
            id: id.to_string(),
            status: "unknown".into(),
            tx_hash: hash,
            detail: msg,
            x402: None,
        }),
        Err(SendError::Failed(m)) => Err(m),
    }
}

/// 거부·감시 실패 처리 전 이미 끝난 결제(done·unknown)가 있는지 시도 기록을 확인한다.
/// 결말이 있으면 그 결과를 반환해 재전달하고, 전송 중이거나 기록 읽기 실패 시 `Err(())` 로 덮어쓰기를 막는다.
fn settled_attempt_result(id: &str) -> Result<Option<PaymentResult>, ()> {
    let Some(rec) = read_attempt(id)? else {
        return Ok(None);
    };
    if crate::policy::attempt_allows_retry(Some(&rec)) {
        return Ok(None);
    }
    if rec.state != crate::policy::ATTEMPT_DONE && rec.state != crate::policy::ATTEMPT_UNKNOWN {
        return Err(());
    }
    Ok(Some(PaymentResult {
        id: rec.id,
        status: rec.status,
        tx_hash: rec.tx_hash,
        detail: rec.detail,
        x402: rec.x402.and_then(|v| serde_json::from_value(v).ok()),
    }))
}

/// WebView 무응답 시 감시 스레드가 대기 요청에 기록할 결과를 판정한다.
/// 반환의 bool 은 사용자 OS 알림 여부(미착수 요청의 실패만 true).
fn dead_window_result(id: String) -> Option<(PaymentResult, bool)> {
    match settled_attempt_result(&id) {
        Ok(Some(r)) => Some((r, false)),
        Err(()) => None,
        Ok(None) => Some((
            PaymentResult {
                id,
                status: "failed".into(),
                tx_hash: String::new(),
                detail: ts!(
                    "지갑 앱 화면이 응답하지 않아 승인 창을 띄우지 못했어요. 앱을 다시 시작한 뒤 다시 요청하세요.",
                    "The wallet app's window isn't responding, so the approval prompt couldn't be shown. Restart the app and try again."
                )
                .into(),
                x402: None,
            },
            true,
        )),
    }
}

/// 결제 시도 기록을 읽는다(없으면 Ok(None), 읽기·파싱 실패 시 Err).
fn read_attempt(id: &str) -> Result<Option<crate::policy::AttemptRecord>, ()> {
    crate::policy::read_attempt_at(&jigap_dir().map_err(|_| ())?, id).map_err(|_| ())
}

fn write_attempt(rec: &crate::policy::AttemptRecord) -> Result<(), String> {
    let path = crate::policy::attempt_path(&jigap_dir()?, &rec.id).ok_or(ts!(
        "결제 요청 번호가 올바르지 않아요.",
        "That payment request id isn't valid."
    ))?;
    write_json(path, rec)
}

/// 승인 진입 실패 시 직전 시도 기록으로 복원하거나 삭제한다.
fn restore_attempt(id: &str, prev: Option<&crate::policy::AttemptRecord>) {
    match prev {
        Some(r) => {
            let _ = write_attempt(r);
        }
        None => {
            if let Some(p) = jigap_dir()
                .ok()
                .and_then(|d| crate::policy::attempt_path(&d, id))
            {
                let _ = fs::remove_file(p);
            }
        }
    }
}

/// 보존 기간을 넘긴 오래된 결제 시도 기록을 정리한다(감시 스레드가 1시간마다 호출).
fn prune_attempts() {
    let Some(dir) = jigap_dir()
        .ok()
        .map(|d| d.join(crate::policy::APPROVALS_DIR))
    else {
        return;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for e in entries.flatten() {
        let age = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs());
        if age.is_some_and(crate::policy::attempt_prunable) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// `begin_approval` 의 진입 가능 여부 판정(`APPROVAL_ARBITER` 잠금 안에서 호출).
fn admit_approval(pending_id: Option<&str>, id: &str, in_flight: bool) -> Result<(), String> {
    if pending_id != Some(id) {
        return Err(ts!(
            "결제 요청이 이미 취소됐거나 시간이 지났어요.",
            "That payment request was already cancelled or timed out."
        )
        .into());
    }
    if in_flight {
        return Err(in_flight_message());
    }
    Ok(())
}

pub(crate) fn approval_in_flight() -> bool {
    APPROVALS_IN_FLIGHT.load(Ordering::SeqCst) > 0
}

// --- 생존 감시 ---
// 메뉴바 상주 앱은 창이 숨겨진 동안 WebView 타이머가 억제돼 프론트 폴링이 멈출 수 있다.
// 러스트 감시 스레드가 하트비트를 독립 기록하고, 프론트 폴링이 끊긴 상태에서 요청이 오면 창을 깨운다.

/// 하트비트 기록 주기(초, MCP 신선도 기준 10초의 1/5).
const HEARTBEAT_SECS: u64 = 2;

/// 프론트 폴링이 이 시간(초) 이상 끊기면 WebView 가 잠든 상태로 간주한다.
const FRONT_STALE_SECS: u64 = 3;

/// 잠든 프론트를 깨우기 위해 창을 다시 표시하는 최소 간격(초).
const WAKE_RETRY_SECS: u64 = 15;

/// 창을 이 횟수만큼 깨워도 폴링이 복구되지 않으면 WebView 무응답으로 판정한다(3회 ≈ 45초).
const DEAD_WAKES: u32 = 3;

/// 프론트(`main` 팝오버)의 마지막 폴링 시각(초). 0 은 아직 없음.
static LAST_POLL: AtomicU64 = AtomicU64::new(0);

/// 승인 창 시간 + 유예를 초과해 버려진 요청인지 판별한다.
/// `is_stale` 과 달리 미래 시각(시계 역전)은 MCP 가 아직 대기 중일 수 있으므로 삭제 대상에서 제외한다.
fn is_abandoned(req: &PaymentRequest) -> bool {
    let now = now_secs();
    if req.created > now.saturating_add(STALE_GRACE_SECS) {
        return false;
    }
    now.saturating_sub(req.created) > APPROVAL_WINDOW_SECS + STALE_GRACE_SECS
}

/// 고아 요청 파일을 삭제해도 되는지 판별한다(버려진 요청이며 진행 중인 승인이 없을 때만).
fn should_clear_request(req: Option<&PaymentRequest>, in_flight: bool) -> bool {
    match req {
        Some(r) => !in_flight && is_abandoned(r),
        None => false,
    }
}

/// 버려졌거나 오래된 손상 요청 파일을 `APPROVAL_ARBITER` 잠금 안에서 정리한다.
fn clear_dead_request() {
    let Ok(_lock) = APPROVAL_ARBITER.lock() else {
        return;
    };
    let req = read_request();
    // 파싱 불가 요청 파일도 만료 유예가 지났으면 격리해 single-flight 영구 차단을 푼다.
    if req.is_none() {
        if let Ok(p) = request_path() {
            set_aside_if_stale_unreadable(&p);
        }
    }
    if should_clear_request(req.as_ref(), approval_in_flight()) {
        if let (Ok(p), Some(r)) = (request_path(), req) {
            // 판정 후 새 요청으로 교체됐을 수 있으므로 ID 일치 시에만 삭제한다.
            crate::policy::remove_request_if_mine(&p, &r.id);
        }
    }
}

/// 파싱 불가한 요청 파일이 만료 유예보다 오래됐으면 `.broken.<초>` 로 이름 변경한다.
fn set_aside_if_stale_unreadable(path: &std::path::Path) {
    // 잘못된 UTF-8 파일도 격리할 수 있도록 바이트 단위로 읽는다.
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    if serde_json::from_slice::<PaymentRequest>(&bytes).is_ok() {
        return;
    }
    let old = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() > APPROVAL_WINDOW_SECS + STALE_GRACE_SECS);
    if old {
        let name = path
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let _ = fs::rename(path, path.with_file_name(format!("{name}.broken.{}", now_secs())));
    }
}

/// 하트비트 기록, 고아 요청 정리, 잠든 WebView 깨우기 및 무응답 복구를 수행하는 상주 스레드.
/// 프론트가 깨어 있으면 창을 건드리지 않아 자율 결제가 창 표시 없이 완료되도록 유지하며,
/// AppKit 창 조작은 모두 메인 스레드에서 실행한다.
fn watchdog(app: tauri::AppHandle) {
    let mut st = WatchState::default();
    let mut last_prune = 0u64;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let now = now_secs();
        if now.saturating_sub(last_prune) >= 3600 {
            last_prune = now;
            prune_attempts();
        }
        // 프론트 생존 여부와 무관하게 루프 선두에서 고아 요청 파일을 정리해 single-flight 영구 차단을 막는다.
        clear_dead_request();
        let live = live_request();
        let dismissal = live
            .as_ref()
            .map(|r| crate::tray::dismissal_for(&app, &r.id, secs_left(r, now)))
            .unwrap_or(crate::tray::Dismissal::No);
        let out = watch_tick(
            &mut st,
            TickIn {
                now,
                front_alive: now.saturating_sub(LAST_POLL.load(Ordering::Relaxed))
                    <= FRONT_STALE_SECS,
                live: live.is_some(),
                dismissal,
                can_beat: !crate::wallet::needs_setup(),
            },
        );
        if let Some(ui_ok) = out.beat {
            let _ = write_json(
                heartbeat_path().unwrap_or_default(),
                &Heartbeat {
                    ts: now,
                    ui_ok,
                    kinds: supported_kinds(),
                },
            );
        }
        if out.remind {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || crate::tray::show(&handle));
        }
        // WebView 무응답 판정 시 진행 중인 승인이 없을 때만 잠금 안에서 대기 요청을 실패 처리한다.
        let mut told_dead = false;
        if out.resolve_dead {
            if let Ok(_lock) = APPROVAL_ARBITER.lock() {
                if !approval_in_flight() {
                    if let Some(req) = live_request() {
                        if let Some((r, failed)) = dead_window_result(req.id) {
                            told_dead = failed;
                            let _ = resolve_request(&r);
                        }
                    }
                }
            }
        }
        if told_dead {
            crate::notify::show_notification(
                ts!("지갑 화면이 응답하지 않아요", "The wallet window isn't responding"),
                ts!(
                    "결제 승인 창을 띄우지 못했어요. 앱을 완전히 종료했다 다시 켜 주세요.",
                    "A payment approval prompt couldn't be shown. Quit the app completely and open it again."
                ),
            );
        }
        if let Some(pinned) = out.set_pinned {
            let wake = out.wake;
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                crate::tray::set_pinned(&handle, pinned);
                if wake {
                    crate::tray::show(&handle);
                }
            });
        }
    }
}

/// 감시 스레드 루프 상태.
#[derive(Default, Debug)]
struct WatchState {
    last_beat: u64,
    /// 마지막으로 창을 깨운 시각(0 이면 미시도).
    last_wake: u64,
    /// 감시 스레드가 마지막으로 적용한 "항상 위" 값(프론트 활성 시 None).
    last_pinned: Option<bool>,
    /// 창을 깨운 뒤 폴링이 돌아오지 않은 연속 횟수(폴링 시 0 으로 초기화).
    wakes_without_poll: u32,
}

/// 감시 틱 입력 스냅샷.
struct TickIn {
    now: u64,
    front_alive: bool,
    live: bool,
    dismissal: crate::tray::Dismissal,
    can_beat: bool,
}

/// 감시 틱 출력 지시.
#[derive(Debug, PartialEq, Default)]
struct TickOut {
    /// 하트비트 기록 여부 및 `ui_ok` 값.
    beat: Option<bool>,
    /// 닫아 둔 승인 창 만료 직전 1회 재표시.
    remind: bool,
    /// WebView 무응답으로 대기 요청 실패 처리 필요 여부.
    resolve_dead: bool,
    /// "항상 위" 고정 적용값.
    set_pinned: Option<bool>,
    /// 잠든 프론트를 깨우기 위해 창 표시 여부.
    wake: bool,
}

/// 감시 스레드 1틱의 순수 판정 함수.
/// 프론트가 깨어 있으면 하트비트·만료 알림만 처리해 자율 결제가 창 없이 실행되도록 둔다.
fn watch_tick(st: &mut WatchState, i: TickIn) -> TickOut {
    use crate::tray::Dismissal;
    let mut out = TickOut::default();
    if i.front_alive {
        st.wakes_without_poll = 0;
    }
    // 마지막 깨움에도 폴링 복구 유예(`WAKE_RETRY_SECS`)를 준 뒤 WebView 무응답으로 판정한다.
    let ui_ok =
        st.wakes_without_poll < DEAD_WAKES || i.now.saturating_sub(st.last_wake) < WAKE_RETRY_SECS;
    // 지갑 설정이 완료돼 승인 창을 띄울 수 있는 상태일 때만 하트비트를 기록한다.
    if i.now.saturating_sub(st.last_beat) >= HEARTBEAT_SECS && i.can_beat {
        st.last_beat = i.now;
        out.beat = Some(ui_ok);
    }
    // 닫아 둔 승인 창의 만료 직전 재표시는 프론트 생사와 무관하게 처리한다.
    if i.dismissal == Dismissal::Remind {
        st.last_wake = i.now;
        out.remind = true;
    }
    if i.front_alive {
        st.last_pinned = None;
        return out;
    }
    let pinned = i.live;
    if !pinned {
        st.last_wake = 0;
    }
    // 사용자가 닫아 둔 요청(Hold·Remind)은 깨우지 않으며 무응답 카운터도 올리지 않는다.
    let wake = pinned
        && i.dismissal == Dismissal::No
        && i.now.saturating_sub(st.last_wake) >= WAKE_RETRY_SECS;
    if wake {
        st.last_wake = i.now;
        st.wakes_without_poll = st.wakes_without_poll.saturating_add(1);
    }
    out.resolve_dead = !ui_ok;
    if pinned || st.last_pinned == Some(true) || wake {
        st.last_pinned = Some(pinned);
        out.set_pinned = Some(pinned);
        out.wake = wake;
    }
    out
}

/// 감시 스레드를 시작한다(앱 setup 에서 1회 호출).
pub(crate) fn spawn_watchdog(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || watchdog(app));
}

/// 프론트 1초 폴링 커맨드. 유효한 대기 요청을 반환하고 "항상 위" 고정을 동기화한다.
/// `LAST_POLL` 은 실제 승인을 담당하는 팝오버(`main`) 호출 시에만 갱신해,
/// 보조 창 폴링이 잠든 팝오버를 깨어 있는 것으로 오판하게 만드는 것을 막는다.
#[tauri::command]
pub(crate) fn get_pending_request(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Option<PaymentRequest> {
    if window.label() != "main" {
        return live_request();
    }
    LAST_POLL.store(now_secs(), Ordering::Relaxed);
    // 단일 읽기로 모달 표시와 "항상 위" 고정 기준을 일치시킨다.
    let pending = live_request();
    crate::tray::set_pinned(&app, pending.is_some());
    pending
}

/// 결제 요청을 비밀번호로 승인해 송금·서명을 실행하고 결과를 기록한다.
/// 비밀번호 오류·잠금·한도 초과 등 확실한 실패 시에는 요청 파일을 유지해 재시도·거부를 허용한다.
#[tauri::command]
pub(crate) async fn approve_payment(id: String, password: String) -> Result<PaymentResult, String> {
    let req = read_request().ok_or(ts!(
        "대기 중인 결제 요청이 없습니다",
        "There's no payment request waiting"
    ))?;
    if req.id != id {
        return Err(ts!(
            "요청 ID가 일치하지 않습니다",
            "That request ID doesn't match"
        )
        .into());
    }
    ensure_request_chain(&req)?;
    ensure_request_account(&req)?;

    // 검증 시점의 체인과 계정을 작업 전체에 고정해 복호화·RPC 대기 중 설정 전환의 영향을 차단한다.
    let chain = if req.chain_id != 0 {
        req.chain_id
    } else {
        crate::chain::active_chain().chain_id
    };
    let pinned = request_account_index(&req);
    crate::chain::with_pinned_chain(
        chain,
        crate::wallet::with_pinned_account(pinned, approve_pinned(req, password)),
    )
    .await
}

/// 체인·계정이 고정된 상태에서 승인 처리 구간을 실행한다.
async fn approve_pinned(req: PaymentRequest, password: String) -> Result<PaymentResult, String> {
    let _in_flight = begin_approval(&req)?;
    let outcome = approve_kind(&req, password).await;
    finish_approval(&req, outcome)
}

/// 결제 방식(`kind`)별 승인 실행. 알 수 없는 방식은 거절한다.
async fn approve_kind(req: &PaymentRequest, password: String) -> Result<PaymentResult, String> {
    use crate::policy::{KIND_TRANSFER, KIND_X402};
    match req.kind.as_str() {
        KIND_X402 => {
            let payment = sign_x402_payment(password, req.to.clone(), req.amount.clone()).await?;
            Ok(PaymentResult {
                id: req.id.clone(),
                status: "approved".into(),
                tx_hash: String::new(),
                detail: String::new(),
                x402: Some(payment),
            })
        }
        KIND_TRANSFER => {
            let sent = match req.token.as_str() {
                "USDC" => send_usdc_checked(password, req.to.clone(), req.amount.clone()).await,
                "ETH" => send_eth_checked(password, req.to.clone(), req.amount.clone()).await,
                other => Err(crate::transfer::SendError::Failed(tf!(
                    "지원하지 않는 토큰: {other}",
                    "Unsupported token: {other}"
                ))),
            };
            result_from_send(&req.id, sent)
        }
        other => Err(tf!(
            "이 앱이 모르는 결제 방식이에요({other}). 지갑 앱을 최신 버전으로 업데이트해 주세요.",
            "This app doesn't know that payment kind ({other}). Please update the wallet app."
        )),
    }
}

/// 결제 요청을 거부하고 대기 요청을 제거한다.
/// 진행 중인 승인이나 이미 처리된 결제가 "rejected" 로 덮이지 않도록 `APPROVAL_ARBITER` 잠금 안에서 판정·기록한다.
#[tauri::command]
pub(crate) fn reject_payment(id: String, reason: Option<String>) -> Result<(), String> {
    let req = read_request().ok_or(ts!(
        "대기 중인 결제 요청이 없습니다",
        "There's no payment request waiting"
    ))?;
    if req.id != id {
        return Err(ts!(
            "요청 ID가 일치하지 않습니다",
            "That request ID doesn't match"
        )
        .into());
    }
    let _lock = APPROVAL_ARBITER.lock().map_err(|_| {
        ts!(
            "거부를 처리할 수 없어요. 앱을 다시 시작해 주세요.",
            "Couldn't process the rejection. Please restart the app."
        )
    })?;
    if approval_in_flight() {
        return Err(ts!(
            "결제를 처리하는 중이라 지금은 거부할 수 없어요. 한참 이대로면 앱을 다시 시작해 주세요.",
            "That payment is being processed right now, so it can't be rejected — and if it stays this way, restart the app."
        )
        .into());
    }
    match settled_attempt_result(&req.id) {
        Ok(None) => {}
        Ok(Some(r)) => {
            resolve_request(&r)?;
            return Err(ts!(
                "이 결제는 이미 처리돼서 거부할 수 없어요. 처리 결과를 AI 에게 다시 전했어요 — 내역을 확인하세요.",
                "This payment was already processed, so it can't be rejected. Its result was passed to the AI again — check the history."
            )
            .into());
        }
        Err(()) => {
            return Err(ts!(
                "이 결제는 나갔는지 확인하지 못한 상태라 거부할 수 없어요 — 내역을 확인하세요.",
                "This payment's outcome couldn't be confirmed, so it can't be rejected — check the history."
            )
            .into());
        }
    }
    resolve_request(&PaymentResult {
        id: req.id,
        status: "rejected".into(),
        tx_hash: String::new(),
        detail: reason
            .unwrap_or_else(|| ts!("사용자가 거부했습니다", "Rejected by the user").into()),
        x402: None,
    })
}

/// MCP 서버의 생존 하트비트.
#[derive(Deserialize)]
struct McpAlive {
    ts: u64,
    #[serde(default)]
    client: String,
}

/// 프론트 배지용 AI 연결 상태.
#[derive(Serialize)]
pub(crate) struct AgentStatus {
    connected: bool,
    /// 연결된 클라이언트 이름(모르면 빈 문자열).
    client: String,
}

fn mcp_alive_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("mcp_alive.json"))
}

/// MCP 하트비트(5초 주기)가 15초 이내인지 확인해 AI 연결 상태를 반환한다.
#[tauri::command]
pub(crate) fn get_agent_status() -> AgentStatus {
    let alive = mcp_alive_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<McpAlive>(&s).ok());
    match alive {
        Some(a) if now_secs().saturating_sub(a.ts) <= 15 => AgentStatus {
            connected: true,
            client: a.client,
        },
        _ => AgentStatus {
            connected: false,
            client: String::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 파싱 불가 요청 파일은 만료 유예가 지난 경우에만 `.broken.` 으로 격리한다.
    #[test]
    fn stale_unreadable_request_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("kura-req-aside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("payment_request.json");
        fs::write(&p, "{\"id\":").unwrap();
        set_aside_if_stale_unreadable(&p);
        assert!(p.exists(), "새것은 아직 쓰는 중일 수 있다");
        let old = std::time::SystemTime::now()
            - std::time::Duration::from_secs(APPROVAL_WINDOW_SECS + STALE_GRACE_SECS + 5);
        fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap();
        set_aside_if_stale_unreadable(&p);
        assert!(!p.exists(), "늙은 반쪽은 치운다");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "지우지 않고 옆에 남긴다");
        fs::write(&p, [0xff, 0xfe, b'{']).unwrap();
        fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap();
        set_aside_if_stale_unreadable(&p);
        assert!(!p.exists(), "깨진 UTF-8 도 치운다");
        let _ = fs::remove_dir_all(&dir);
    }

    fn tick_in(now: u64, front_alive: bool, live: bool) -> TickIn {
        TickIn {
            now,
            front_alive,
            live,
            dismissal: crate::tray::Dismissal::No,
            can_beat: true,
        }
    }

    // 감시 틱의 하트비트·잠든 프론트 깨우기·3회 실패 후 무응답 판정·고정 해제 타임라인을 검증한다.
    #[test]
    fn watch_tick_timeline() {
        let mut st = WatchState::default();
        let o = watch_tick(&mut st, tick_in(100, true, true));
        assert_eq!(
            o,
            TickOut {
                beat: Some(true),
                ..Default::default()
            }
        );
        assert_eq!(watch_tick(&mut st, tick_in(101, true, true)).beat, None);
        let o = watch_tick(&mut st, tick_in(103, false, true));
        assert_eq!(
            (o.set_pinned, o.wake, o.resolve_dead),
            (Some(true), true, false)
        );
        let o = watch_tick(&mut st, tick_in(110, false, true));
        assert_eq!((o.set_pinned, o.wake), (Some(true), false));
        assert!(watch_tick(&mut st, tick_in(118, false, true)).wake);
        assert!(watch_tick(&mut st, tick_in(133, false, true)).wake);
        assert_eq!(st.wakes_without_poll, 3);
        // 3회째 깨움 뒤 유예 기간 안에는 아직 무응답으로 판정하지 않는다.
        let o = watch_tick(&mut st, tick_in(140, false, true));
        assert!(!o.resolve_dead);
        let o = watch_tick(&mut st, tick_in(148, false, true));
        assert!(o.resolve_dead);
        assert_eq!(o.beat, Some(false));
        // 폴링이 복구되면 카운터와 고정 소유권이 초기화된다.
        watch_tick(&mut st, tick_in(149, true, true));
        assert_eq!((st.wakes_without_poll, st.last_pinned), (0, None));

        // 요청이 사라지면 고정을 한 번 해제하고 이후에는 다시 건드리지 않는다.
        let mut st = WatchState::default();
        watch_tick(&mut st, tick_in(200, false, true));
        let o = watch_tick(&mut st, tick_in(201, false, false));
        assert_eq!((o.set_pinned, o.wake), (Some(false), false));
        let o = watch_tick(&mut st, tick_in(202, false, false));
        assert_eq!(o.set_pinned, None);
    }

    // 닫아 둔 요청(Hold)은 깨우지 않고, 만료 임박(Remind) 시 재표시하며, 지갑 미설정 시 하트비트를 생략한다.
    #[test]
    fn watch_tick_respects_dismissal_and_setup() {
        let mut st = WatchState::default();
        let mut i = tick_in(300, false, true);
        i.dismissal = crate::tray::Dismissal::Hold;
        let o = watch_tick(&mut st, i);
        assert!(!o.wake && !o.remind);
        assert_eq!(st.wakes_without_poll, 0);
        let mut i = tick_in(301, true, true);
        i.dismissal = crate::tray::Dismissal::Remind;
        assert!(watch_tick(&mut st, i).remind);
        let mut i = tick_in(400, true, false);
        i.can_beat = false;
        assert_eq!(watch_tick(&mut st, i).beat, None);
    }

    // 하트비트가 지원하는 결제 방식(`transfer`, `x402`)만 정확히 공지한다.
    #[test]
    fn heartbeat_advertises_every_kind_we_handle() {
        let kinds = supported_kinds();
        assert_eq!(kinds, vec!["transfer".to_string(), "x402".to_string()]);
        assert!(!kinds.iter().any(|k| k == "x402-direct"));
        let json = serde_json::to_string(&Heartbeat {
            ts: 1,
            ui_ok: true,
            kinds: supported_kinds(),
        })
        .unwrap();
        assert!(json.contains("\"x402\""), "{json}");
        assert!(!json.contains("x402-direct"), "{json}");
    }

    // --- 임시 지갑 디렉터리 통합 경로 ---

    fn rec(id: &str, state: &str, status: &str, tx: &str) -> crate::policy::AttemptRecord {
        crate::policy::AttemptRecord {
            v: 1,
            id: id.into(),
            state: state.into(),
            kind: "transfer".into(),
            chain_id: 8453,
            started: 1,
            updated: 1,
            status: status.into(),
            tx_hash: tx.into(),
            detail: String::new(),
            x402: None,
        }
    }

    fn put_request(id: &str) {
        let mut r = req_created(now_secs());
        r.id = id.into();
        write_json(request_path().unwrap(), &r).unwrap();
    }

    fn written_result() -> Option<PaymentResult> {
        fs::read_to_string(result_path().unwrap())
            .ok()
            .map(|s| serde_json::from_str(&s).unwrap())
    }

    // 시도 기록 상태별(없음·실패·넘김·전송 중·완료·불명·손상) 덮어쓰기 허용 여부를 검증한다.
    #[test]
    fn settled_attempt_result_reads_the_record() {
        let _d = crate::store::test_dir::use_temp("settled");
        assert!(matches!(settled_attempt_result("11"), Ok(None)), "기록 없음");
        for st in [crate::policy::ATTEMPT_FAILED, crate::policy::ATTEMPT_HANDED] {
            write_attempt(&rec("11", st, "", "")).unwrap();
            assert!(matches!(settled_attempt_result("11"), Ok(None)), "{st} 는 다시 승인·거부해도 된다");
        }
        write_attempt(&rec("11", crate::policy::ATTEMPT_SENDING, "", "")).unwrap();
        assert!(matches!(settled_attempt_result("11"), Err(())), "나가는 중");
        write_attempt(&rec("11", crate::policy::ATTEMPT_DONE, "approved", "0xA")).unwrap();
        let r = settled_attempt_result("11").unwrap().expect("끝난 결제");
        assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("approved", "0xA"));
        write_attempt(&rec("11", crate::policy::ATTEMPT_UNKNOWN, "unknown", "0xB")).unwrap();
        let r = settled_attempt_result("11").unwrap().expect("나갔을 수 있는 결제");
        assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("unknown", "0xB"));
        let p = crate::policy::attempt_path(&jigap_dir().unwrap(), "11").unwrap();
        fs::write(&p, "{\"v\":").unwrap();
        assert!(matches!(settled_attempt_result("11"), Err(())), "깨진 기록");
    }

    // 거부 요청이 이미 처리됐거나 진행 중인 결제를 "rejected" 로 덮어쓰지 않는다.
    #[test]
    fn reject_never_overwrites_a_settled_payment() {
        let _g = globals();
        let _d = crate::store::test_dir::use_temp("reject");

        put_request("21");
        write_attempt(&rec("21", crate::policy::ATTEMPT_DONE, "approved", "0xA")).unwrap();
        let e = reject_payment("21".into(), None).unwrap_err();
        assert!(e.contains("이미 처리") || e.contains("already processed"), "{e}");
        let r = written_result().expect("진짜 결과를 다시 전한다");
        assert_eq!((r.id.as_str(), r.status.as_str(), r.tx_hash.as_str()), ("21", "approved", "0xA"));
        assert!(read_request().is_none(), "결과를 전했으니 요청은 치운다");

        let _ = fs::remove_file(result_path().unwrap());
        put_request("22");
        write_attempt(&rec("22", crate::policy::ATTEMPT_SENDING, "", "")).unwrap();
        let e = reject_payment("22".into(), None).unwrap_err();
        assert!(e.contains("확인하지 못한") || e.contains("couldn't be confirmed"), "{e}");
        assert!(written_result().is_none(), "나가는 중이면 결과 칸을 안 쓴다");
        assert_eq!(read_request().map(|r| r.id).as_deref(), Some("22"), "요청도 그대로");

        put_request("23");
        reject_payment("23".into(), Some("싫어요".into())).unwrap();
        let r = written_result().expect("거부됨");
        assert_eq!((r.id.as_str(), r.status.as_str(), r.detail.as_str()), ("23", "rejected", "싫어요"));
        assert!(read_request().is_none());

        put_request("24");
        let _ = fs::remove_file(result_path().unwrap());
        {
            let _a = ApprovalGuard::acquire();
            assert!(reject_payment("24".into(), None).is_err());
        }
        assert!(written_result().is_none());
    }

    // WebView 무응답 시 미착수 요청만 실패(알림) 처리하고, 완료 건은 재전달하며 전송 중은 건드리지 않는다.
    #[test]
    fn dead_window_keeps_settled_and_sending_payments() {
        let _d = crate::store::test_dir::use_temp("dead");
        let (r, notify) = dead_window_result("31".into()).expect("기록 없음 → 실패");
        assert_eq!((r.status.as_str(), notify), ("failed", true));
        write_attempt(&rec("32", crate::policy::ATTEMPT_UNKNOWN, "unknown", "0xC")).unwrap();
        let (r, notify) = dead_window_result("32".into()).expect("불명 → 그 결과");
        assert_eq!((r.status.as_str(), r.tx_hash.as_str(), notify), ("unknown", "0xC", false));
        write_attempt(&rec("33", crate::policy::ATTEMPT_SENDING, "", "")).unwrap();
        assert!(dead_window_result("33".into()).is_none(), "나가는 중 → 손대지 않는다");
    }

    // 지원하지 않는 결제 방식은 송금으로 폴백하지 않고 즉시 거절한다.
    #[tokio::test]
    async fn unknown_kind_is_rejected() {
        for kind in ["x402-direct", "unknown-future-kind"] {
            let mut req = req_created(now_secs());
            req.kind = kind.into();
            let err = approve_kind(&req, String::new())
                .await
                .err()
                .expect("알 수 없는 kind 가 통과했다");
            assert!(err.contains(kind), "{err}");
        }
    }

    use crate::x402::X402Authorization;

    fn req_created(created: u64) -> PaymentRequest {
        PaymentRequest {
            id: "1".into(),
            token: "USDC".into(),
            to: "0x0".into(),
            amount: "1".into(),
            memo: String::new(),
            created,
            kind: "transfer".into(),
            resource: String::new(),
            chain_id: 0,
            account: 0,
            from: String::new(),
            agent: None,
            lease: false,
        }
    }

    // 결과 기록은 현재 대기 중인 동일 ID 요청에만 허용된다.
    #[test]
    fn resolve_only_touches_its_own_request() {
        assert!(owns_pending(Some("A"), "A"), "같은 요청이면 기록한다");
        assert!(!owns_pending(Some("B"), "A"), "남의 요청은 건드리지 않는다");
        assert!(
            !owns_pending(None, "A"),
            "이미 거둬간 요청이면 남길 것도 없다"
        );
    }

    // 송금 결과 매핑: 성공은 approved, 불명은 요청 소비용 Ok(unknown), 확실한 실패만 Err.
    #[test]
    fn send_outcomes_map_to_results() {
        use crate::transfer::SendError;
        let ok = result_from_send("1", Ok("0xA".into())).unwrap();
        assert_eq!(
            (ok.status.as_str(), ok.tx_hash.as_str()),
            ("approved", "0xA")
        );
        let unk = result_from_send(
            "1",
            Err(SendError::Unknown {
                hash: "0xB".into(),
                msg: "m".into(),
            }),
        )
        .expect("불명은 Ok(결과)여야 요청이 소비된다");
        assert_eq!(
            (
                unk.status.as_str(),
                unk.tx_hash.as_str(),
                unk.detail.as_str()
            ),
            ("unknown", "0xB", "m")
        );
        assert_eq!(
            result_from_send("1", Err(SendError::Failed("no".into())))
                .err()
                .as_deref(),
            Some("no")
        );
    }

    // 전역 승인 카운터를 공유하는 테스트 간 직렬화 잠금.
    static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn globals() -> std::sync::MutexGuard<'static, ()> {
        GLOBALS.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ApprovalGuard 의 획득과 중첩 Drop 이 진행 중 카운터를 정확히 복원한다.
    #[test]
    fn approval_guard_marks_in_flight() {
        let _g = globals();
        assert!(!approval_in_flight());
        {
            let _g = ApprovalGuard::acquire();
            assert!(approval_in_flight());
            {
                let _g2 = ApprovalGuard::acquire();
                assert!(approval_in_flight());
            }
            assert!(approval_in_flight(), "안쪽 하나가 끝나도 바깥은 진행 중");
        }
        assert!(!approval_in_flight());
    }

    // 진행 중 승인이 있거나 요청이 사라진 경우 중복 진입을 거절한다.
    #[test]
    fn admit_approval_refuses_overlap() {
        assert!(
            admit_approval(Some("A"), "A", false).is_ok(),
            "대기 중이고 아무도 처리 안 함"
        );
        let same = admit_approval(Some("A"), "A", true).unwrap_err();
        assert!(
            same.contains("처리하는 중") || same.contains("still being processed"),
            "{same}"
        );
        let other = admit_approval(Some("B"), "B", true).unwrap_err();
        assert_eq!(other, same, "다른 요청이어도 진행 중이면 같은 이유로 거절");
        let gone = admit_approval(None, "A", false).unwrap_err();
        assert!(
            gone.contains("취소됐거나") || gone.contains("cancelled"),
            "{gone}"
        );
        let swapped = admit_approval(Some("B"), "A", false).unwrap_err();
        assert_eq!(
            swapped, gone,
            "남의 요청이 대기 중이면 내 요청은 이미 없는 것"
        );
        assert_eq!(admit_approval(None, "A", true).unwrap_err(), gone);
    }

    // 고아 요청 파일 삭제는 만료됐고 진행 중 승인이 없을 때만 수행한다(미래 시각은 삭제 제외).
    #[test]
    fn clears_only_dead_requests_when_nothing_in_flight() {
        let dead = req_created(now_secs() - (APPROVAL_WINDOW_SECS + STALE_GRACE_SECS + 10));
        let alive = req_created(now_secs());
        assert!(
            should_clear_request(Some(&dead), false),
            "죽은 요청은 치운다"
        );
        assert!(
            !should_clear_request(Some(&dead), true),
            "승인 진행 중이면 죽은 요청도 안 건드린다"
        );
        assert!(
            !should_clear_request(Some(&alive), false),
            "살아 있는 요청은 사람이 승인할 것이다"
        );
        assert!(!should_clear_request(None, false), "없으면 치울 것도 없다");
        let future = req_created(now_secs() + STALE_GRACE_SECS + 10);
        assert!(is_stale(&future), "미래 시각은 화면에서 감춘다");
        assert!(
            !should_clear_request(Some(&future), false),
            "미래 시각 요청은 늙은 게 아니라 안 지운다"
        );
    }

    // 방금 생성된 요청은 만료되지 않는다.
    #[test]
    fn fresh_request_is_not_stale() {
        assert!(!is_stale(&req_created(now_secs())));
    }

    // 승인 창(5분) 이내의 요청은 유효하다.
    #[test]
    fn request_within_window_is_not_stale() {
        assert!(!is_stale(&req_created(
            now_secs() - (APPROVAL_WINDOW_SECS - 10)
        )));
    }

    // 남은 승인 시간이 5분에서 0초까지 카운트다운된다.
    #[test]
    fn secs_left_counts_down_from_five_minutes() {
        let r = req_created(1_000);
        assert_eq!(secs_left(&r, 1_000), 300);
        assert_eq!(secs_left(&r, 1_240), 60);
        assert_eq!(secs_left(&r, 1_300), 0);
        assert_eq!(secs_left(&r, 1_350), 0);
        assert_eq!(secs_left(&r, 900), 300);
    }

    // 승인 창과 유예를 모두 초과한 요청은 만료로 판정한다.
    #[test]
    fn long_expired_request_is_stale() {
        let old = now_secs() - (APPROVAL_WINDOW_SECS + STALE_GRACE_SECS + 10);
        assert!(is_stale(&req_created(old)));
    }

    // 유예 범위 내의 경미한 미래 시각(시계 오차)은 유효로 본다.
    #[test]
    fn slightly_future_created_is_not_stale() {
        assert!(!is_stale(&req_created(now_secs() + STALE_GRACE_SECS / 2)));
    }

    // 유예를 크게 넘는 미래 시각은 만료로 판정한다.
    #[test]
    fn far_future_created_is_stale() {
        assert!(is_stale(&req_created(now_secs() + 10_000)));
    }

    // kura-mcp 가 기록한 `agent` 필드 JSON 계약을 역직렬화해 검증한다.
    #[test]
    fn request_carries_agent_trust_from_mcp() {
        let json = r#"{"id":"1","token":"USDC","to":"0xB0b","amount":"0.01","memo":"",
          "created":1,"kind":"x402","resource":"https://api.example.com/x","chain_id":8453,
          "agent":{"agent_id":123,"chain_id":8453,"registered":true,
          "wallet":"0xB0b","wallet_check":"match","uri_domain":"api.example.com",
          "resource_domain":"api.example.com","domain_check":"match","feedback_clients":20}}"#;
        let r: PaymentRequest = serde_json::from_str(json).unwrap();
        let a = r.agent.expect("agent 필드");
        assert_eq!(a.agent_id, 123);
        assert!(a.registered);
        assert_eq!(a.wallet_check, "match");
        assert_eq!(a.domain_check, "match");
        assert_eq!(a.uri_domain, "api.example.com");
        assert_eq!(a.feedback_clients, Some(20));
    }

    // `agent` 필드가 없는 요청은 None 으로 역직렬화된다.
    #[test]
    fn request_without_agent_is_none() {
        let json = r#"{"id":"1","token":"USDC","to":"0xabc","amount":"1","memo":"","created":1}"#;
        let r: PaymentRequest = serde_json::from_str(json).unwrap();
        assert!(r.agent.is_none());
    }

    fn trust(registered: bool, wallet: &str, domain: &str) -> AgentTrust {
        AgentTrust {
            agent_id: 1,
            chain_id: 8453,
            registered,
            wallet: "0xB0b".into(),
            wallet_check: wallet.into(),
            uri_domain: "api.example.com".into(),
            resource_domain: "api.example.com".into(),
            domain_check: domain.into(),
            feedback_clients: None,
        }
    }

    // 자율 승인 차단 조건: 온체인 모순이 확인된 경우에만 true 를 반환한다.
    #[test]
    fn agent_contradiction_blocks_only_when_contradicted() {
        assert!(!agent_contradicts(None));
        assert!(!agent_contradicts(Some(&trust(true, "match", "match"))));
        assert!(!agent_contradicts(Some(&trust(true, "unset", "unknown"))));
        assert!(!agent_contradicts(Some(&trust(true, "unknown", "unknown"))));
        assert!(agent_contradicts(Some(&trust(true, "differs", "match"))));
        assert!(agent_contradicts(Some(&trust(true, "match", "differs"))));
        assert!(agent_contradicts(Some(&trust(false, "unknown", "unknown"))));
    }

    // 결제 요청 JSON 직렬화·역직렬화 왕복을 검증한다.
    #[test]
    fn payment_request_roundtrip() {
        let r = PaymentRequest {
            id: "1780623842000000000".into(),
            token: "USDC".into(),
            to: "0xabc".into(),
            amount: "1.5".into(),
            memo: "데이터 API 1회 호출".into(),
            created: 1780623842,
            kind: "transfer".into(),
            resource: String::new(),
            chain_id: 84_532,
            account: 2,
            from: "0xF39f".into(),
            agent: None,
            lease: false,
        };
        let json = serde_json::to_string(&r).unwrap();
        let back: PaymentRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, "1780623842000000000");
        assert_eq!((back.account, back.from.as_str()), (2, "0xF39f"));
        assert_eq!(back.token, "USDC");
        assert_eq!(back.memo, "데이터 API 1회 호출");
        assert_eq!(back.created, 1780623842);
        assert_eq!(back.kind, "transfer");
    }

    // 선택 필드가 없는 구버전 요청 파일이 하위 호환 기본값으로 로드된다.
    #[test]
    fn legacy_payment_request_defaults() {
        let json = r#"{"id":"1","token":"USDC","to":"0xabc","amount":"1","memo":"","created":1}"#;
        let r: PaymentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(r.kind, "transfer");
        assert!(r.resource.is_empty());
        assert_eq!(r.chain_id, 0);
        assert!(r.from.is_empty());
        assert_eq!(r.account, 0);
    }

    // 각인된 요청은 해당 계정을, 미각인 요청은 고정 계정과 무관하게 0 을 반환한다.
    #[tokio::test]
    async fn request_account_index_stamp_or_zero() {
        let mut r = req_created(1);
        r.account = 3;
        r.from = "0xabc".into();
        assert_eq!(request_account_index(&r), 3);
        let legacy = req_created(1);
        assert_eq!(request_account_index(&legacy), 0);
        let got =
            crate::wallet::with_pinned_account(7, async { request_account_index(&legacy) }).await;
        assert_eq!(got, 0);
    }

    // transfer 결제 결과 JSON 왕복 시 x402 필드가 생략된다.
    #[test]
    fn payment_result_roundtrip() {
        let r = PaymentResult {
            id: "1".into(),
            status: "approved".into(),
            tx_hash: "0xdeadbeef".into(),
            detail: String::new(),
            x402: None,
        };
        let json = serde_json::to_string(&r).unwrap();
        let back: PaymentResult = serde_json::from_str(&json).unwrap();
        assert_eq!(back.status, "approved");
        assert_eq!(back.tx_hash, "0xdeadbeef");
        assert!(back.detail.is_empty());
        assert!(!json.contains("x402"));
    }

    // x402 결제 결과 JSON 왕복 시 서명 페이로드가 보존된다.
    #[test]
    fn x402_payment_result_roundtrip() {
        let r = PaymentResult {
            id: "1".into(),
            status: "approved".into(),
            tx_hash: String::new(),
            detail: String::new(),
            x402: Some(X402Payment {
                signature: "0xsig".into(),
                authorization: X402Authorization {
                    from: "0xa".into(),
                    to: "0xb".into(),
                    value: "10000".into(),
                    valid_after: "0".into(),
                    valid_before: "99".into(),
                    nonce: "0x1".into(),
                },
            }),
        };
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("\"x402\""));
        let back: PaymentResult = serde_json::from_str(&json).unwrap();
        let p = back.x402.expect("x402 페이로드");
        assert_eq!(p.signature, "0xsig");
        assert_eq!(p.authorization.value, "10000");
    }

    // MCP 하트비트 JSON 파싱 시 client 필드 유무 모두 처리된다.
    #[test]
    fn mcp_alive_parses() {
        let a: McpAlive =
            serde_json::from_str(r#"{"ts":1780775675,"client":"claude-code"}"#).unwrap();
        assert_eq!(a.ts, 1780775675);
        assert_eq!(a.client, "claude-code");
        let b: McpAlive = serde_json::from_str(r#"{"ts":1}"#).unwrap();
        assert!(b.client.is_empty());
    }
}
