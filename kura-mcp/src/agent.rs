// 에이전트 신원(`KURA_AGENT` + `~/.kura/agents/<id>.key`)과 요청·영수증 서명.
// 이 키는 돈을 옮기지 못한다. 결제 서명은 지갑 앱의 계정 키만 하고, 여기서는 요청 출처만 밝힌다.

use alloy::primitives::{hex, B256};
use alloy::signers::{local::PrivateKeySigner, SignerSync};
use kura_shared::{
    agent_id_ok, agent_key_path, receipt_signing_bytes, request_message, AgentKeyFile, AgentSig,
    ReceiptBody, RequestFields, SignedNote, AGENTS_DIR, AGENT_ENV, AGENT_KEY_MAX_BYTES,
    AGENT_KEY_VERSION,
};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::ts;

static LAST_AGENT_ALIVE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// 현재 사이드카의 에이전트 신원(키 파일이 유효할 때만 Some).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentIdentity {
    pub id: String,
    /// 소문자 `0x` 주소.
    pub address: String,
}

/// 캐시 격리용 에이전트 슬롯. 오타·손상·심볼릭 링크 키 파일은 Err로 차단한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentSlot {
    Keyed(AgentIdentity),
    /// `id`는 미설정이면 빈 문자열, 설정됐고 키 파일이 없으면 정규화(`trim`)된 에이전트 id.
    Keyless(String),
}

impl AgentSlot {
    pub fn cache_pair(self) -> (String, String) {
        match self {
            Self::Keyed(a) => (a.address.to_ascii_lowercase(), a.id),
            Self::Keyless(id) => (format!("keyless:{id}"), id),
        }
    }
}

struct Loaded {
    id: String,
    signer: PrivateKeySigner,
}

impl Loaded {
    fn address(&self) -> String {
        format!("0x{}", hex::encode(self.signer.address().as_slice()))
    }

    fn sign(&self, bytes: &[u8]) -> Result<String, String> {
        let sig = self
            .signer
            .sign_message_sync(bytes)
            .map_err(|_| String::from(broken_key()))?;
        Ok(format!("0x{}", hex::encode(sig.as_bytes())))
    }
}

fn broken_key() -> &'static str {
    ts!(
        "이 AI 의 키를 읽지 못했습니다. 아무것도 결제하지 않았습니다 — 지갑 앱의 AI 연결 화면에서 다시 연결하십시오.",
        "Couldn't read this AI's key. Nothing was paid — reconnect it from the wallet app's AI connections screen."
    )
}

// 크레이트를 늘리지 않으려고 플랫폼 상수를 직접 둔다(macOS 0x0100, Linux 0o400000).
#[cfg(target_vendor = "apple")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(unix, not(target_vendor = "apple")))]
const O_NOFOLLOW: i32 = 0o400000;

fn open_nofollow(path: &Path) -> std::io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "not a regular file",
            ))
        }
    }
    opts.open(path)
}

// 비밀이 담긴 임시 버퍼를 최선을 다해 지운다.
fn wipe(buf: &mut [u8]) {
    buf.fill(0);
    std::hint::black_box(buf);
}

fn parse_secret(secret: &str) -> Option<PrivateKeySigner> {
    let digits = secret.strip_prefix("0x")?;
    if digits.len() != 64
        || !digits
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let mut key = [0u8; 32];
    let signer = hex::decode_to_slice(digits, &mut key)
        .ok()
        .and_then(|()| PrivateKeySigner::from_bytes(&B256::from_slice(&key)).ok());
    wipe(&mut key);
    signer
}

/// 환경변수 원문에서 에이전트 id를 고른다. 비었으면 None, 목록 밖이면 Err.
fn wanted_id(raw: Option<&str>) -> Result<Option<&str>, String> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(id) if agent_id_ok(id) => Ok(Some(id)),
        Some(_) => Err(ts!(
            "KURA_AGENT 가 알 수 없는 AI 이름입니다. 아무것도 결제하지 않았습니다 — 지갑 앱에서 다시 연결하십시오.",
            "KURA_AGENT names an unknown AI. Nothing was paid — reconnect it from the wallet app."
        )
        .into()),
    }
}

/// 키 파일이 없으면 키 없는 연결(Ok(None))이고, 있는데 쓸 수 없으면 Err로 요청을 막는다.
fn load_in(dir: &Path, raw: Option<&str>) -> Result<Option<Loaded>, String> {
    let Some(id) = wanted_id(raw)? else {
        return Ok(None);
    };
    let path = agent_key_path(dir, id).ok_or(broken_key())?;
    let file = match open_nofollow(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(broken_key().into()),
    };
    let meta = file.metadata().map_err(|_| broken_key())?;
    if !meta.is_file() || meta.len() > AGENT_KEY_MAX_BYTES {
        return Err(broken_key().into());
    }
    let mut buf = Vec::new();
    let read = file.take(AGENT_KEY_MAX_BYTES + 1).read_to_end(&mut buf);
    let parsed = match read {
        Ok(n) if n as u64 <= AGENT_KEY_MAX_BYTES => {
            serde_json::from_slice::<AgentKeyFile>(&buf).ok()
        }
        _ => None,
    };
    wipe(&mut buf);
    let Some(kf) = parsed else {
        return Err(broken_key().into());
    };
    let signer = (kf.v == AGENT_KEY_VERSION && kf.id == id)
        .then(|| parse_secret(&kf.secret))
        .flatten();
    let mut secret = kf.secret.into_bytes();
    wipe(&mut secret);
    signer
        .map(|signer| {
            Some(Loaded {
                id: id.to_string(),
                signer,
            })
        })
        .ok_or_else(|| broken_key().into())
}

fn env_value() -> Option<String> {
    std::env::var_os(AGENT_ENV).map(|v| v.to_string_lossy().into_owned())
}

/// 지정 데이터 폴더에서 환경변수 기반 에이전트 키를 읽는다.
fn load_dir(dir: &Path) -> Result<Option<Loaded>, String> {
    let raw = env_value();
    if raw.as_deref().map(str::trim).is_none_or(str::is_empty) {
        return Ok(None);
    }
    load_in(dir, raw.as_deref())
}

/// 환경변수가 없거나 비었으면 홈 폴더를 찾지 않고 키 없는 연결로 본다.
fn load() -> Result<Option<Loaded>, String> {
    let raw = env_value();
    if raw.as_deref().map(str::trim).is_none_or(str::is_empty) {
        return Ok(None);
    }
    load_in(&crate::wallet::data_dir()?, raw.as_deref())
}

/// 지정 데이터 폴더의 현재 에이전트 신원을 반환한다.
pub(crate) fn current_in(dir: &Path) -> Option<AgentIdentity> {
    load_dir(dir).ok().flatten().map(|me| AgentIdentity {
        address: me.address(),
        id: me.id,
    })
}

/// 요청마다 키 파일을 다시 읽어 회수가 떠 있는 사이드카에도 바로 반영되게 한다.
pub fn current() -> Option<AgentIdentity> {
    load().ok().flatten().map(|me| AgentIdentity {
        address: me.address(),
        id: me.id,
    })
}

/// 지정 데이터 폴더에서 캐시·요청용 에이전트 슬롯을 결정한다.
/// `KURA_AGENT`가 알 수 없는 이름이거나 키 파일이 손상·링크이면 Err를 돌려준다.
pub(crate) fn slot_in(dir: &Path, raw: Option<&str>) -> Result<AgentSlot, String> {
    let Some(id) = wanted_id(raw)? else {
        return Ok(AgentSlot::Keyless(String::new()));
    };
    match load_in(dir, Some(id))? {
        Some(me) => Ok(AgentSlot::Keyed(AgentIdentity {
            address: me.address(),
            id: me.id,
        })),
        None => Ok(AgentSlot::Keyless(id.to_string())),
    }
}

/// 환경변수 `KURA_AGENT`와 키 파일 상태로 에이전트 슬롯을 결정한다(오타·손상 키는 Err).
pub fn slot() -> Result<AgentSlot, String> {
    let raw = env_value();
    let Some(id) = wanted_id(raw.as_deref())? else {
        return Ok(AgentSlot::Keyless(String::new()));
    };
    slot_in(&crate::wallet::data_dir()?, Some(id))
}

fn sign_request_as(me: &Loaded, fields: &RequestFields) -> Result<AgentSig, String> {
    Ok(AgentSig {
        id: me.id.clone(),
        address: me.address(),
        sig: me.sign(&request_message(fields))?,
    })
}

/// 지정 데이터 폴더의 키로 요청에 서명한다.
pub(crate) fn sign_request_in(
    dir: &Path,
    fields: &RequestFields,
) -> Result<Option<AgentSig>, String> {
    match load_dir(dir)? {
        Some(me) => sign_request_as(&me, fields).map(Some),
        None => Ok(None),
    }
}

/// 키가 있으면 서명하고, 키가 있는데 서명하지 못하면 Err로 요청을 막는다.
pub fn sign_request(fields: &RequestFields) -> Result<Option<AgentSig>, String> {
    match load()? {
        Some(me) => sign_request_as(&me, fields).map(Some),
        None => Ok(None),
    }
}

fn sign_receipt_as(me: &Loaded, body: &ReceiptBody, expected: &str) -> Option<SignedNote> {
    let address = me.address();
    if !address.eq_ignore_ascii_case(expected.trim()) || body.agent != me.id {
        return None;
    }
    let message = serde_json::to_string(body).ok()?;
    let sig = me.sign(&receipt_signing_bytes(&message)).ok()?;
    Some(SignedNote {
        message,
        signer: address,
        sig,
    })
}

/// 지정 데이터 폴더의 키가 요청 서명 키와 같을 때만 영수증에 서명한다.
pub(crate) fn sign_receipt_in(
    dir: &Path,
    body: &ReceiptBody,
    expected_address: &str,
) -> Option<SignedNote> {
    sign_receipt_as(&load_dir(dir).ok()??, body, expected_address)
}

/// 요청을 서명한 키와 지금 키가 같을 때만 영수증에 서명한다.
pub fn sign_receipt(body: &ReceiptBody, expected_address: &str) -> Option<SignedNote> {
    sign_receipt_as(&load().ok()??, body, expected_address)
}

fn alive_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(AGENTS_DIR).join(format!("{id}.alive.json"))
}

/// 에이전트 생존 표시를 원자적으로 쓴다. 폴더는 지갑 앱이 만들므로 없으면 건너뛴다.
fn write_alive_in(dir: &Path, raw: Option<&str>, now: u64) -> std::io::Result<bool> {
    let Ok(Some(id)) = wanted_id(raw) else {
        return Ok(false);
    };
    let agents = dir.join(AGENTS_DIR);
    if !fs::symlink_metadata(&agents).is_ok_and(|m| m.is_dir()) {
        return Ok(false);
    }
    let keyed = matches!(load_in(dir, raw), Ok(Some(_)));
    let body = serde_json::json!({ "ts": now, "keyed": keyed }).to_string();
    let tmp = agents.join(format!(".{id}.alive.{}.tmp", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(O_NOFOLLOW);
    }
    let written = opts.open(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(body.as_bytes())
    });
    match written.and_then(|()| kura_shared::rename_atomic(&tmp, &alive_path(dir, id))) {
        Ok(()) => Ok(true),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// MCP 하트비트 주기마다 호출한다(`KURA_AGENT`가 유효할 때만 쓴다).
pub fn write_alive() {
    let raw = env_value();
    let Ok(dir) = crate::wallet::data_dir() else {
        return;
    };
    if matches!(
        write_alive_in(&dir, raw.as_deref(), crate::payment::now_secs()),
        Ok(true)
    ) {
        let prev = {
            let mut g = LAST_AGENT_ALIVE_DIR
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let prev = g.as_ref().filter(|p| p.as_path() != dir.as_path()).cloned();
            *g = Some(dir);
            prev
        };
        if let Some(old_dir) = prev {
            clear_alive_in(&old_dir, raw.as_deref());
        }
    }
}

fn clear_alive_in(dir: &Path, raw: Option<&str>) {
    if let Ok(Some(id)) = wanted_id(raw) {
        let _ = fs::remove_file(alive_path(dir, id));
    }
}

/// MCP 종료 시 생존 표시를 지운다(실행 중 폴더가 바뀌었으면 이전 폴더 기록도 정리).
pub fn clear_alive() {
    let raw = env_value();
    let last = LAST_AGENT_ALIVE_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(ref dir) = last {
        clear_alive_in(dir, raw.as_deref());
    }
    if let Ok(dir) = crate::wallet::data_dir() {
        if last.as_ref() != Some(&dir) {
            clear_alive_in(&dir, raw.as_deref());
        }
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
pub(crate) mod tests;
