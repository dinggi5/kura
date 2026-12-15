// GUI 앱과의 파일 기반 결제 승인 IPC(`~/.jigap`).
// 비밀번호·서명·전송·한도 강제는 GUI만 수행하며, 이 모듈은 요청 파일 작성과 결과 대기만 담당한다.
// 한 번에 대기 요청 1건만 허용한다(single-flight).

use crate::erc8004::AgentTrust;
use crate::wallet::jigap_dir;
use crate::{tf, ts};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// GUI 하트비트 유효 시간(초). 초과 시 앱 미실행으로 간주한다.
const ALIVE_SECS: u64 = 10;
/// 사용자 승인 대기 타임아웃(GUI 팝업 카운트다운과 동일한 5분).
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

/// 승인 대기 종료 시 GUI가 이미 전송 중일 때 추가로 대기하는 상한.
/// GUI 전송 단계 타임아웃 합계와 복호화·잔액 조회 시간을 덮으며, 초과 시 미응답이 아닌 `unknown`을 반환한다.
pub const LATE_SEND_WAIT: Duration = Duration::from_secs(150);

/// 에이전트가 GUI에 전달하는 결제 요청(비밀 정보 없음).
#[derive(Serialize, Deserialize, Clone)]
pub struct PaymentRequest {
    pub id: String,
    pub token: String,
    pub to: String,
    pub amount: String,
    pub memo: String,
    pub created: u64,
    /// 결제 방식(`"transfer"` | `"x402"`). 하위 호환을 위해 기본값은 `"transfer"`.
    #[serde(default = "default_kind")]
    pub kind: String,
    /// x402 결제 대상 리소스 URL(transfer일 때는 빈 문자열).
    #[serde(default)]
    pub resource: String,
    /// 요청 생성 시점 활성 체인 ID(GUI가 승인 시 현재 체인과 대조).
    #[serde(default)]
    pub chain_id: u64,
    /// 요청 생성 시점 활성 계정 파생 인덱스와 주소(GUI가 승인 시 대조 후 해당 계정으로 고정).
    #[serde(default)]
    pub account: u32,
    #[serde(default)]
    pub from: String,
    /// ERC-8004 대조 결과(`agent_id`가 전달된 경우에만 설정).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentTrust>,
    /// 요청 임대 갱신 여부. 대기 측이 주기적으로 mtime을 갱신하며,
    /// 프로세스 비정상 종료로 갱신이 멈추면 GUI가 `REQUEST_LEASE_SECS` 후 승인을 차단한다.
    #[serde(default)]
    pub lease: bool,
}

fn default_kind() -> String {
    crate::policy::KIND_TRANSFER.to_string()
}

/// GUI가 작성하는 승인 처리 결과.
#[derive(Deserialize)]
pub struct PaymentResult {
    pub id: String,
    pub status: String,
    pub tx_hash: String,
    pub detail: String,
    /// x402 승인 시 GUI가 서명한 결제 인가 페이로드(transfer일 때는 None).
    #[serde(default)]
    pub x402: Option<crate::x402::X402Payment>,
}

impl PaymentResult {
    /// 요청 회수 후 결과 파일이 없을 때 GUI의 시도 기록에서 결과를 복원한다.
    fn from_record(r: crate::policy::AttemptRecord) -> Self {
        PaymentResult {
            id: r.id,
            status: r.status,
            tx_hash: r.tx_hash,
            detail: r.detail,
            x402: r.x402.and_then(|v| serde_json::from_value(v).ok()),
        }
    }

    /// 추가 대기까지 초과했으나 GUI가 처리 중일 때 반환할 불명 결과.
    fn still_sending(id: &str, rec: Option<crate::policy::AttemptRecord>) -> Self {
        PaymentResult {
            id: id.to_string(),
            status: "unknown".into(),
            tx_hash: rec.map(|r| r.tx_hash).unwrap_or_default(),
            detail: ts!(
                "사용자가 승인해서 지갑이 결제를 처리하는 중이었는데, 끝나는 걸 기다리지 못했어요. 나갔을 수 있으니 다시 요청하기 전에 사용자에게 알리고 지갑 내역을 확인하세요.",
                "The user approved and the wallet was still processing the payment when this call stopped waiting. It may have gone through — tell the user and check the wallet history before asking again."
            )
            .into(),
            x402: None,
        }
    }
}

#[derive(Deserialize)]
struct Heartbeat {
    ts: u64,
    /// WebView가 정상 응답해 승인 창을 띄울 수 있는지 여부(하위 호환 기본값 true).
    #[serde(default = "ui_ok_default")]
    ui_ok: bool,
}

fn ui_ok_default() -> bool {
    true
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

fn mcp_alive_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("mcp_alive.json"))
}

/// 결제 시점 `chain_id`에 해당하는 정산 기록 파일 경로.
fn settlements_path(chain_id: u64) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(crate::policy::chain_file_name(chain_id, "x402_settlements")))
}

/// x402 정산 결과 1건(GUI가 읽어 내역의 `"signed"` 항목을 nonce로 매칭해 갱신).
#[derive(Serialize, Deserialize)]
struct Settlement {
    nonce: String,
    tx: String,
    success: bool,
}

/// 원자 쓰기용 고유 임시 파일 경로(PID + 프로세스 내 원자 순번).
/// 동시 작성자가 같은 임시 파일을 덮어써 내용이 섞이는 경합을 방지한다.
fn unique_tmp(path: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()))
}

/// 임시 파일에 쓴 뒤 rename으로 원자 교체한다(별도 프로세스의 부분 읽기 방지).
/// 디렉터리 0700 / 파일 0600 권한으로 GUI의 `store::write_atomic`과 일치시킨다.
fn write_atomic(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)
            .map_err(|e| tf!("디렉터리 생성 실패: {e}", "Couldn't create the folder: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = unique_tmp(path);
    write_file_private(&tmp, bytes)?;
    fs::rename(&tmp, path).map_err(|e| tf!("파일 교체 실패: {e}", "Couldn't replace the file: {e}"))
}

/// 파일을 0600으로 생성해 기록한다(생성 후 chmod 사이의 권한 노출 창 제거).
#[cfg(unix)]
fn write_file_private(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}"))?;
    let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    f.write_all(bytes)
        .map_err(|e| tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}"))
}

#[cfg(not(unix))]
fn write_file_private(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}"))
}

/// x402 정산 결과를 체인별 `x402_settlements` 파일에 추가한다(nonce로 GUI 내역과 매칭).
pub fn record_settlement(chain_id: u64, nonce: &str, tx: &str, success: bool) -> Result<(), String> {
    let path = settlements_path(chain_id)?;
    // 다중 MCP 프로세스의 동시 정산 기록 유실을 막기 위해 OS 파일 잠금으로 읽기-수정-쓰기를 직렬화한다.
    let lock_path = path.with_extension("lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|e| {
            tf!(
                "정산 기록 잠금 실패: {e}",
                "Couldn't lock the settlement record: {e}"
            )
        })?;
    lock.lock().map_err(|e| {
        tf!(
            "정산 기록 잠금 실패: {e}",
            "Couldn't lock the settlement record: {e}"
        )
    })?;
    // 손상·읽기 실패 파일을 빈 목록으로 덮어쓰면 미수거 정산 기록이 유실되므로 별도 이름으로 옮긴 뒤 새로 쓴다.
    let mut list: Vec<Settlement> = match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                set_aside(&path)?;
                Vec::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => {
            set_aside(&path)?;
            Vec::new()
        }
    };
    list.push(Settlement {
        nonce: nonce.to_string(),
        tx: tx.to_string(),
        success,
    });
    let json = serde_json::to_string(&list).map_err(|e| {
        tf!(
            "정산 기록 직렬화 실패: {e}",
            "Couldn't serialize the settlement record: {e}"
        )
    })?;
    write_atomic(&path, json.as_bytes())
}

/// 읽지 못한 정산 파일을 `<이름>.broken.<초>.<pid>`로 격리한다.
fn set_aside(path: &Path) -> Result<(), String> {
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let aside = path.with_file_name(format!("{name}.broken.{}.{}", now_secs(), std::process::id()));
    fs::rename(path, aside).map_err(|e| {
        tf!(
            "정산 기록을 읽지 못했고 옆으로 치우지도 못했어요: {e}",
            "Couldn't read the settlement record or set it aside: {e}"
        )
    })
}

/// MCP 클라이언트 생존 하트비트를 기록한다(GUI 연결 상태 표시용).
pub fn write_mcp_heartbeat(client: &str) -> Result<(), String> {
    let body = serde_json::json!({ "ts": now_secs(), "client": client });
    write_atomic(&mcp_alive_path()?, body.to_string().as_bytes())
}

/// MCP 종료 시 하트비트 파일을 삭제한다.
pub fn clear_mcp_heartbeat() {
    if let Ok(p) = mcp_alive_path() {
        let _ = fs::remove_file(p);
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 하트비트 신선도 판별(순수 함수).
fn is_fresh(now: u64, beat: u64) -> bool {
    now.saturating_sub(beat) <= ALIVE_SECS
}

/// GUI 앱이 살아 있고 승인 창을 띄울 수 있는 상태(`ui_ok`)인지 판별한다.
pub fn app_alive() -> bool {
    read_heartbeat().is_some_and(|h| h.ui_ok)
}

/// 신선한 하트비트를 읽는다(없거나 만료 시 None).
fn read_heartbeat() -> Option<Heartbeat> {
    let h: Heartbeat = heartbeat_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())?;
    is_fresh(now_secs(), h.ts).then_some(h)
}

/// 앱 프로세스는 실행 중이나 WebView가 무응답(`ui_ok == false`)인지 판별한다.
pub fn ui_stalled() -> bool {
    read_heartbeat().is_some_and(|h| !h.ui_ok)
}

/// 현재 실행 파일이 macOS `.app` 번들 내부에 있으면 해당 번들 경로를 반환한다.
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension().is_some_and(|e| e == "app");
    is_bundle.then(|| app.to_path_buf())
}

/// 앱 번들 실행 후 하트비트 수신 대기 상한.
const WAKE_WAIT: Duration = Duration::from_secs(20);

/// GUI 앱이 꺼져 있으면 현재 바이너리가 속한 `.app` 번들을 백그라운드(`open -g`)로 실행하고 하트비트를 기다린다.
/// 이미 실행 중이거나 WebView 무응답, 지갑 미생성·평문 상태, 번들 외부 실행이면 실행하지 않는다.
pub async fn ensure_app_alive() -> bool {
    if app_alive() {
        return true;
    }
    if ui_stalled() {
        return false;
    }
    if !crate::wallet::wallet_status().is_ok_and(|s| s.state == "encrypted") {
        return false;
    }
    let Some(app) = std::env::current_exe().ok().as_deref().and_then(bundle_of) else {
        return false;
    };
    // PATH 변조 방지를 위해 절대경로를 사용하고, MCP stdio 채널 보호를 위해 표준 입출력을 분리한다.
    let spawned = std::process::Command::new("/usr/bin/open")
        .arg("-g")
        .arg(&app)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !spawned {
        return false;
    }
    eprintln!("[kura] 지갑 앱이 꺼져 있어 깨웠어요: {}", app.display());
    let deadline = std::time::Instant::now() + WAKE_WAIT;
    while std::time::Instant::now() < deadline {
        if app_alive() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    app_alive()
}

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
fn write_request_kind(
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
fn claim_request_file(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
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

/// `id`가 일치할 때만 요청 파일 삭제를 시도한다(`policy::remove_request_if_mine`).
/// 다른 요청을 원복하기 전에 새 요청이 등록되면 새 파일을 보존하며, 원복하지 못한 요청은 대기 측에서 시간 초과로 처리된다.
fn cancel_request_at(path: &Path, id: &str) {
    crate::policy::remove_request_if_mine(path, id);
}

/// 대기 future가 취소(프로세스 종료 등)되면 내 요청 파일을 회수하는 드롭 가드.
///
/// 대기 측이 사라졌는데 요청이 남으면 응답을 받을 상대 없는 승인 창이 남아 이중 결제를 유발할 수 있다.
/// GUI가 이미 승인을 시작했더라도 `begin_approval`이 동시 진행을 막고,
/// SIGKILL로 Drop이 돌지 못하면 임대 만료·GUI 감시 스레드가 고아 요청을 정리한다.
struct CancelOnDrop<'a> {
    id: &'a str,
    path: &'a Path,
    /// 정상 종료(결과 수신·타임아웃 처리 완료) 시 해제한다.
    armed: bool,
}

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        if self.armed {
            cancel_request_at(self.path, self.id);
        }
    }
}

/// 결제 결과를 `timeout`까지 폴링한다. 결과 수신 시 `Some`, 시도 기록상 미진행 타임아웃 시 `None`.
///
/// 타임아웃 시 경합 규약(`shared/policy.rs`):
/// 1) 요청 파일 회수를 먼저 시도하고,
/// 2) GUI의 시도 기록을 확인해 진행 중(`sending`)이면 `LATE_SEND_WAIT`까지 추가 대기 후
///    완료 결과 또는 `status = "unknown"`을 반환한다.
///
/// future가 중도 drop되면 `CancelOnDrop`이 요청 파일 회수를 시도한다.
pub async fn await_result(id: &str, timeout: Duration) -> Option<PaymentResult> {
    // 홈 디렉터리를 못 찾으면 요청도 쓰지 못한 상태이므로 빈 경로로 위임한다.
    let dir = jigap_dir().unwrap_or_default();
    await_result_in(&dir, id, timeout, LATE_SEND_WAIT).await
}

/// 지정 디렉터리에서 결과를 폴링하는 내부 구현(테스트 격리용).
async fn await_result_in(
    dir: &Path,
    id: &str,
    timeout: Duration,
    late_wait: Duration,
) -> Option<PaymentResult> {
    let req_path = dir.join("payment_request.json");
    let res_path = dir.join("payment_result.json");
    let mut guard = CancelOnDrop {
        id,
        path: &req_path,
        armed: true,
    };
    let start = SystemTime::now();
    let mut last_touch = start;
    loop {
        if let Some(r) = take_result(&res_path, id) {
            guard.armed = false;
            return Some(r);
        }
        let elapsed = SystemTime::now().duration_since(start).unwrap_or(timeout);
        if elapsed >= timeout {
            break;
        }
        // 요청 파일의 mtime을 주기적으로 갱신해 임대(`policy::lease_lapsed`)를 유지한다.
        let since_touch = SystemTime::now()
            .duration_since(last_touch)
            .unwrap_or_default();
        if since_touch >= Duration::from_secs(crate::policy::LEASE_TOUCH_SECS) {
            last_touch = SystemTime::now();
            touch_if_mine(&req_path, id);
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    // 1) 요청 파일 회수 시도(정상 회수 시 이후 GUI의 신규 승인 시작 차단).
    cancel_request_at(&req_path, id);
    guard.armed = false;
    // MCP stdout 오염 방지를 위해 로그는 stderr로 출력한다.
    eprintln!("[kura] 요청 {id}: 승인 대기 시간이 다 됐다 — 거두고 결제 시도 기록을 본다");
    // 2) 회수 직전 도착한 결과 파일과 시도 기록을 함께 확인한다.
    let late_start = SystemTime::now();
    loop {
        if let Some(r) = take_result(&res_path, id) {
            eprintln!("[kura] 요청 {id}: 거두기 직전에 온 결과 파일로 끝남");
            return Some(r);
        }
        // 시도 기록 읽기·파싱 실패는 미전송으로 단정하지 않고 처리 중으로 취급한다.
        let (rec, verdict) = match crate::policy::read_attempt_at(dir, id) {
            Ok(rec) => {
                let v = crate::policy::after_timeout(rec.as_ref());
                (rec, v)
            }
            Err(_) => (None, crate::policy::AfterTimeout::StillSending),
        };
        match verdict {
            crate::policy::AfterTimeout::NothingSent => {
                eprintln!("[kura] 요청 {id}: 아무것도 안 나감으로 끝남");
                return None;
            }
            crate::policy::AfterTimeout::Finished => {
                eprintln!("[kura] 요청 {id}: 결제 시도 기록에서 결말을 받음(늦은 전송 갈래)");
                return rec.map(PaymentResult::from_record);
            }
            crate::policy::AfterTimeout::StillSending => {
                let waited = SystemTime::now()
                    .duration_since(late_start)
                    .unwrap_or(late_wait);
                if waited >= late_wait {
                    eprintln!("[kura] 요청 {id}: 늦은 전송을 기다리다 끝남 — 불명");
                    return Some(PaymentResult::still_sending(id, rec));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
}

/// `id`가 일치하는 기존 요청 파일의 mtime만 갱신한다(이미 삭제된 요청을 재생성하지 않음).
fn touch_if_mine(path: &Path, id: &str) {
    let mine = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<PaymentRequest>(&s).ok())
        .is_some_and(|r| r.id == id);
    if mine {
        if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
            let _ = f.set_modified(SystemTime::now());
        }
    }
}

/// `id`가 일치하는 결과 파일을 읽고 삭제한다.
fn take_result(path: &Path, id: &str) -> Option<PaymentResult> {
    let r = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<PaymentResult>(&s).ok())
        .filter(|r| r.id == id)?;
    let _ = fs::remove_file(path);
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `.app/Contents/MacOS/` 내부 바이너리만 앱 번들 경로를 반환한다.
    #[test]
    fn bundle_of_only_inside_an_app_bundle() {
        assert_eq!(
            bundle_of(Path::new("/Applications/Kura.app/Contents/MacOS/kura-mcp")),
            Some(PathBuf::from("/Applications/Kura.app"))
        );
        assert_eq!(
            bundle_of(Path::new("/Users/a/Applications/Kura 2.app/Contents/MacOS/kura-mcp")),
            Some(PathBuf::from("/Users/a/Applications/Kura 2.app"))
        );
        assert_eq!(bundle_of(Path::new("/Users/a/src/kura/target/debug/kura-mcp")), None);
        assert_eq!(bundle_of(Path::new("/Applications/Kura/Contents/MacOS/kura-mcp")), None);
        assert_eq!(bundle_of(Path::new("/Applications/Kura.app/Contents/Resources/kura-mcp")), None);
        assert_eq!(bundle_of(Path::new("/kura-mcp")), None);
    }

    /// 고정 체인(`pin`)과 활성 체인이 다르면 요청 파일을 쓰기 전에 거절한다.
    #[test]
    fn x402_request_refuses_when_chain_moved() {
        let err = write_request_kind(
            "USDC",
            "0xabc",
            "0.01",
            "",
            crate::policy::KIND_X402,
            "",
            None,
            Some(0),
        )
        .expect_err("체인이 다르면 거절");
        assert!(err.contains("네트워크") || err.contains("network"), "{err}");
    }

    /// `PaymentRequest` JSON 왕복 직렬화를 검증한다.
    #[test]
    fn payment_request_roundtrip() {
        let r = PaymentRequest {
            id: "123".into(),
            token: "USDC".into(),
            to: "0xabc".into(),
            amount: "1.5".into(),
            memo: "데이터 API 호출".into(),
            created: 100,
            kind: "transfer".into(),
            resource: String::new(),
            chain_id: 84_532,
            account: 1,
            from: "0xOne".into(),
            agent: None,
            lease: false,
        };
        let json = serde_json::to_string(&r).unwrap();
        let back: PaymentRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, "123");
        assert_eq!((back.account, back.from.as_str()), (1, "0xOne"));
        assert_eq!(back.token, "USDC");
        assert_eq!(back.memo, "데이터 API 호출");
        assert_eq!(back.kind, "transfer");
    }

    /// `ui_ok`가 없는 구버전 하트비트는 기본값 `true`로 역직렬화된다.
    #[test]
    fn heartbeat_without_ui_ok_is_alive() {
        let h: Heartbeat = serde_json::from_str(r#"{"ts":100}"#).unwrap();
        assert!(h.ui_ok, "옛 하트비트는 「띄울 수 있다」로 읽혀야 한다");
        let h: Heartbeat = serde_json::from_str(r#"{"ts":100,"ui_ok":false}"#).unwrap();
        assert!(!h.ui_ok);
    }

    /// `kind`/`resource`가 없는 구버전 요청 파일의 기본값을 검증한다.
    #[test]
    fn legacy_request_defaults_to_transfer() {
        let json = r#"{"id":"1","token":"USDC","to":"0xabc","amount":"1","memo":"","created":1}"#;
        let r: PaymentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(r.kind, "transfer");
        assert_eq!(r.resource, "");
        assert!(r.agent.is_none());
    }

    /// `agent`가 `None`이면 직렬화된 JSON에서 키를 생략한다.
    #[test]
    fn agent_field_is_omitted_when_absent() {
        let r = PaymentRequest {
            id: "1".into(),
            token: "USDC".into(),
            to: "0xabc".into(),
            amount: "1".into(),
            memo: String::new(),
            created: 1,
            kind: "x402".into(),
            resource: "https://api.example.com/x".into(),
            chain_id: 8453,
            account: 0,
            from: String::new(),
            agent: None,
            lease: false,
        };
        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains("agent"), "{json}");
    }

    /// `x402` 필드가 없는 구버전 `PaymentResult` 역직렬화를 검증한다.
    #[test]
    fn payment_result_parses() {
        let json = r#"{"id":"1","status":"approved","tx_hash":"0xhash","detail":""}"#;
        let r: PaymentResult = serde_json::from_str(json).unwrap();
        assert_eq!(r.status, "approved");
        assert_eq!(r.tx_hash, "0xhash");
        assert!(r.x402.is_none());
    }

    /// x402 `PaymentResult`가 서명 페이로드를 역직렬화하는지 검증한다.
    #[test]
    fn x402_result_carries_payment() {
        let json = r#"{"id":"1","status":"approved","tx_hash":"","detail":"",
          "x402":{"signature":"0xsig","authorization":{"from":"0xa","to":"0xb",
          "value":"10000","validAfter":"0","validBefore":"99","nonce":"0x1"}}}"#;
        let r: PaymentResult = serde_json::from_str(json).unwrap();
        let p = r.x402.expect("x402 페이로드");
        assert_eq!(p.signature, "0xsig");
        assert_eq!(p.authorization.value, "10000");
    }

    /// 활성 체인과 `chain_id`가 다른 에이전트 대조 결과는 필터링된다.
    #[test]
    fn agent_from_another_chain_is_dropped() {
        let here = crate::chain::active_chain().chain_id;
        let mk = |chain_id: u64| AgentTrust {
            agent_id: 1,
            chain_id,
            registered: true,
            wallet: "0xB0b".into(),
            wallet_check: "match".into(),
            uri_domain: "api.example.com".into(),
            resource_domain: "api.example.com".into(),
            domain_check: "match".into(),
            feedback_clients: None,
        };
        assert!(Some(mk(here)).filter(|a| a.chain_id == here).is_some());
        assert!(Some(mk(here + 1)).filter(|a| a.chain_id == here).is_none());
    }

    /// 하트비트 신선도 경계(10초 및 시계 역전)를 검증한다.
    #[test]
    fn heartbeat_freshness() {
        assert!(is_fresh(1000, 1000));
        assert!(is_fresh(1010, 1000));
        assert!(!is_fresh(1011, 1000));
        assert!(is_fresh(1000, 2000));
    }

    #[test]
    fn new_id_is_nonempty() {
        assert!(!new_id().is_empty());
    }

    /// `claim_request_file`의 single-flight 보장과 임시 파일 미잔류를 검증한다.
    #[test]
    fn claim_request_is_single_flight() {
        let dir = std::env::temp_dir().join(format!("kura-mcp-claim-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("payment_request.json");
        let _ = fs::remove_file(&path);

        assert!(claim_request_file(&path, b"first").is_ok());
        assert!(claim_request_file(&path, b"second").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");

        let _ = fs::remove_file(&path);
        assert!(claim_request_file(&path, b"third").is_ok());
        assert!(claim_request_file(&path, b"fourth").is_err());
        let left: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 1, "{left:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    fn write_req(path: &Path, id: &str) {
        let r = PaymentRequest {
            id: id.into(),
            token: "USDC".into(),
            to: "0x0".into(),
            amount: "1".into(),
            memo: String::new(),
            created: 0,
            kind: "transfer".into(),
            resource: String::new(),
            chain_id: 0,
            account: 0,
            from: String::new(),
            agent: None,
            lease: false,
        };
        fs::write(path, serde_json::to_string(&r).unwrap()).unwrap();
    }

    /// `cancel_request_at`은 `id`가 일치하는 요청 파일만 삭제한다.
    #[test]
    fn cancel_only_removes_my_request() {
        let dir = std::env::temp_dir().join(format!("kura-mcp-cancel-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("payment_request.json");

        write_req(&path, "A");
        cancel_request_at(&path, "B");
        assert!(path.exists(), "다른 id 의 요청은 남아야 한다");
        cancel_request_at(&path, "A");
        assert!(!path.exists(), "내 요청은 거둬야 한다");

        cancel_request_at(&path, "A");
        let _ = fs::remove_dir_all(&dir);
    }

    /// `CancelOnDrop`은 대기 중 drop 시 요청을 삭제하고 정상 반환 시에는 유지한다.
    #[test]
    fn drop_while_waiting_cancels_but_normal_return_does_not() {
        let dir = std::env::temp_dir().join(format!("kura-mcp-drop-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("payment_request.json");

        write_req(&path, "A");
        {
            let _g = CancelOnDrop {
                id: "A",
                path: &path,
                armed: true,
            };
        }
        assert!(!path.exists(), "대기 중 버려지면 요청을 거둔다");

        write_req(&path, "A");
        {
            let mut g = CancelOnDrop {
                id: "A",
                path: &path,
                armed: true,
            };
            g.armed = false;
        }
        assert!(path.exists(), "정상 반환이면 거두지 않는다");
        let _ = fs::remove_dir_all(&dir);
    }

    // --- 시간 초과 처리 ---

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kura-mcp-late-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// 테스트용 결제 시도 기록을 작성한다.
    fn write_attempt(dir: &Path, id: &str, state: &str, status: &str, tx: &str) {
        let rec = crate::policy::AttemptRecord {
            v: 1,
            id: id.into(),
            state: state.into(),
            kind: "transfer".into(),
            chain_id: 84_532,
            started: 1,
            updated: 1,
            status: status.into(),
            tx_hash: tx.into(),
            detail: String::new(),
            x402: None,
        };
        let path = crate::policy::attempt_path(dir, id).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_string(&rec).unwrap()).unwrap();
    }

    /// 승인이 시작되지 않은 타임아웃은 요청을 회수하고 `None`을 반환한다.
    #[tokio::test]
    async fn timeout_with_nothing_started_is_none_and_withdraws() {
        let dir = tmp_dir("none");
        let req = dir.join("payment_request.json");
        write_req(&req, "A");
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(5)).await;
        assert!(r.is_none());
        assert!(!req.exists(), "시간 초과면 요청을 거둔다");
        let _ = fs::remove_dir_all(&dir);
    }

    /// 미전송 확정 실패(`ATTEMPT_FAILED`) 기록은 타임아웃 시 `None`을 반환한다.
    #[tokio::test]
    async fn failed_record_means_nothing_left() {
        let dir = tmp_dir("failed");
        write_req(&dir.join("payment_request.json"), "A");
        write_attempt(&dir, "A", crate::policy::ATTEMPT_FAILED, "failed", "");
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(5)).await;
        assert!(r.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 타임아웃 시점에 GUI가 전송 중(`sending`)이면 완료를 기다려 시도 기록의 결과를 반환한다.
    #[tokio::test]
    async fn timeout_while_gui_is_sending_returns_its_outcome() {
        let dir = tmp_dir("sending");
        let req = dir.join("payment_request.json");
        write_req(&req, "A");
        write_attempt(&dir, "A", crate::policy::ATTEMPT_SENDING, "", "");
        let d2 = dir.clone();
        let gui = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            write_attempt(&d2, "A", crate::policy::ATTEMPT_DONE, "approved", "0xT");
        });
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(10))
            .await
            .expect("전송 중이던 승인은 None(응답 없음)이 아니다");
        assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("approved", "0xT"));
        assert!(
            !req.exists(),
            "요청은 먼저 거둔다 — 새 승인이 시작되지 않게"
        );
        gui.await.unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    /// 추가 대기(`late_wait`)까지 초과해도 `sending`이면 `status = "unknown"`을 반환한다.
    #[tokio::test]
    async fn still_sending_after_the_late_wait_is_unknown() {
        let dir = tmp_dir("stuck");
        write_req(&dir.join("payment_request.json"), "A");
        write_attempt(&dir, "A", crate::policy::ATTEMPT_SENDING, "", "");
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_millis(800))
            .await
            .expect("불명은 None 이 아니다");
        assert_eq!(r.status, "unknown");
        assert!(!r.detail.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 타임아웃 후 시도 기록이 손상되어 있으면 `None`이 아니라 `status = "unknown"`을 반환한다.
    #[tokio::test]
    async fn broken_attempt_after_timeout_is_unknown() {
        let dir = tmp_dir("broken-attempt");
        write_req(&dir.join("payment_request.json"), "A");
        write_attempt(&dir, "A", crate::policy::ATTEMPT_SENDING, "", "");
        fs::write(crate::policy::attempt_path(&dir, "A").unwrap(), "{\"v\":1,").unwrap();
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_millis(800))
            .await
            .expect("못 읽는 기록은 「안 나감」(None)이 아니다");
        assert_eq!(r.status, "unknown");
        let _ = fs::remove_dir_all(&dir);
    }

    /// `ATTEMPT_UNKNOWN` 시도 기록의 `tx_hash`가 그대로 전달되는지 검증한다.
    #[tokio::test]
    async fn unknown_record_carries_its_tx() {
        let dir = tmp_dir("unknown");
        write_req(&dir.join("payment_request.json"), "A");
        write_attempt(&dir, "A", crate::policy::ATTEMPT_UNKNOWN, "unknown", "0xU");
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("unknown", "0xU"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// 타임아웃 직전 도착한 내 `id`의 결과 파일은 수거하고 타 `id` 결과는 무시한다.
    #[tokio::test]
    async fn result_that_raced_the_timeout_is_kept() {
        let dir = tmp_dir("raced");
        write_req(&dir.join("payment_request.json"), "A");
        let res = dir.join("payment_result.json");
        fs::write(
            &res,
            r#"{"id":"B","status":"approved","tx_hash":"0xB","detail":""}"#,
        )
        .unwrap();
        assert!(
            await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(1))
                .await
                .is_none(),
            "남의 결과는 내 것이 아니다"
        );
        assert!(res.exists(), "남의 결과 파일은 건드리지 않는다");
        fs::write(
            &res,
            r#"{"id":"A","status":"approved","tx_hash":"0xA","detail":""}"#,
        )
        .unwrap();
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(r.tx_hash, "0xA");
        let _ = fs::remove_dir_all(&dir);
    }

    /// `touch_if_mine`은 내 `id`의 기존 요청 파일 mtime만 갱신한다.
    #[test]
    fn touch_only_refreshes_my_existing_request() {
        let dir = tmp_dir("touch");
        let path = dir.join("payment_request.json");
        touch_if_mine(&path, "A");
        assert!(!path.exists(), "없는 요청을 되살리면 안 된다");
        write_req(&path, "A");
        let old = SystemTime::now() - Duration::from_secs(600);
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        touch_if_mine(&path, "B");
        let m = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
        assert!(
            m(&path) <= old + Duration::from_secs(1),
            "남의 id 로는 안 바뀐다"
        );
        touch_if_mine(&path, "A");
        assert!(m(&path) > old + Duration::from_secs(500));
        let _ = fs::remove_dir_all(&dir);
    }
}
