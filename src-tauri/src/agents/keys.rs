// 에이전트별 서명 키 파일(`~/.kura/agents/<id>.key`)과 봉인 등록부의 발급·회수.
use super::{registered_address, unknown_agent, write_lock};
use crate::i18n::{tf, ts};
use crate::policy::{
    agent_id_ok, agent_key_path, AgentKeyFile, RegisteredAgent, AGENTS_DIR, AGENT_KEY_MAX_BYTES,
    AGENT_KEY_VERSION, MAX_REGISTERED_AGENTS,
};
use crate::seal::{change::SealChange, gate::BLOCKED, NEEDS_UNLOCK};
use crate::store::{data_dir, now_secs, write_atomic_durable};
use alloy::{primitives::hex, signers::local::PrivateKeySigner};
use std::{
    fs,
    io::{ErrorKind, Read},
    path::PathBuf,
};
use zeroize::{Zeroize, Zeroizing};

fn key_path(id: &str) -> Result<PathBuf, String> {
    agent_key_path(&data_dir()?, id).ok_or_else(|| unknown_agent(id))
}

pub(super) fn address_of(signer: &PrivateKeySigner) -> String {
    hex::encode_prefixed(signer.address())
}

fn save_failed() -> String {
    ts!(
        "AI 키를 저장하지 못했습니다.",
        "Couldn't save the AI key."
    )
    .into()
}

/// 키 파일을 읽는다. 없으면 None, 링크·일반 파일 아님·형식 오류는 Err다.
pub(crate) fn read_key(id: &str) -> Result<Option<PrivateKeySigner>, String> {
    let path = key_path(id)?;
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(save_failed()),
    }
    let file = match opts.open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(save_failed()),
    };
    let meta = file.metadata().map_err(|_| save_failed())?;
    if !meta.is_file() || meta.len() > AGENT_KEY_MAX_BYTES {
        return Err(save_failed());
    }
    let mut raw = Zeroizing::new(Vec::new());
    file.take(AGENT_KEY_MAX_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|_| save_failed())?;
    let mut parsed: AgentKeyFile = serde_json::from_slice(&raw).map_err(|_| save_failed())?;
    let secret = Zeroizing::new(std::mem::take(&mut parsed.secret));
    let hex_ok = secret.len() == 66
        && secret.starts_with("0x")
        && secret[2..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if parsed.v != AGENT_KEY_VERSION || parsed.id != id || !hex_ok {
        return Err(save_failed());
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(&secret[2..], bytes.as_mut()).map_err(|_| save_failed())?;
    PrivateKeySigner::from_slice(bytes.as_ref())
        .map(Some)
        .map_err(|_| save_failed())
}

fn write_key(id: &str, signer: &PrivateKeySigner) -> Result<(), String> {
    let dir = data_dir()?.join(AGENTS_DIR);
    fs::create_dir_all(&dir).map_err(|_| save_failed())?;
    // 키 폴더가 링크로 바뀌어 있으면 다른 곳에 비밀을 쓰게 되므로 거부한다.
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Err(save_failed());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|_| save_failed())?;
    }
    let mut file = AgentKeyFile {
        v: AGENT_KEY_VERSION,
        id: id.into(),
        secret: hex::encode_prefixed(signer.to_bytes()),
    };
    let json = serde_json::to_vec(&file).map(Zeroizing::new);
    file.secret.zeroize();
    let json = json.map_err(|_| save_failed())?;
    crate::seal::durable(write_atomic_durable(&key_path(id)?, &json))
}

/// 키가 없으면 만들고, 키 파일과 등록부가 다르면 봉인 변경으로 등록부를 고친다. 돌려주는 값은 주소다.
/// 이미 맞으면 바꾸지 않는다. 키를 바꾸면 그 에이전트의 위임장은 stale이 된다.
pub(crate) fn ensure_key(id: &str, password: Option<String>) -> Result<String, String> {
    let password = password.map(Zeroizing::new);
    if !agent_id_ok(id) {
        return Err(unknown_agent(id));
    }
    let _lock = write_lock();
    // 손상된 키 파일은 새 키로 바꾼다. 새 키는 서명된 어떤 위임장과도 맞지 않는다.
    let existing = read_key(id).ok().flatten();
    if let Some(signer) = &existing {
        let address = address_of(signer);
        if registered_address(id).as_deref() == Some(address.as_str()) {
            return Ok(address);
        }
    }
    let permit = crate::finance::wallet_mutation()?;
    let mut change = SealChange::begin(&permit).map_err(|_| BLOCKED)?;
    let fresh = existing.is_none();
    let signer = existing.unwrap_or_else(PrivateKeySigner::random);
    let address = address_of(&signer);
    let mut agents = change.agents_source().cloned().unwrap_or_default();
    if agents.get(id).is_some_and(|a| a.address == address) {
        return Ok(address);
    }
    let newly = !agents.contains_key(id);
    if newly && agents.len() >= MAX_REGISTERED_AGENTS {
        return Err(tf!(
            "AI 키는 최대 {}개까지 등록할 수 있습니다.",
            "You can register up to {} AI keys.",
            MAX_REGISTERED_AGENTS
        ));
    }
    let owner = change.owner().clone();
    // 위임장 머리는 유지해 이전 키의 위임장이 «없음»이 아니라 stale로 남게 한다.
    let mandate_heads = agents
        .remove(id)
        .map(|a| a.mandate_heads)
        .unwrap_or_default();
    agents.insert(
        id.into(),
        RegisteredAgent {
            address: address.clone(),
            registered_at: now_secs(),
            mandate_heads,
        },
    );
    change.agents(Some(agents), false)?;
    let keys = change.signing_keys(password)?.ok_or(NEEDS_UNLOCK)?;
    if fresh {
        write_key(id, &signer)?;
    }
    change.commit(&permit, Some(&keys), || Ok(()))?;
    // 새로 넣는 에이전트는 봉인 머리가 없으니, 예전에 남은 판이 있으면 지워 열린 상태로 시작한다.
    // 봉인을 쓴 뒤에 지워 정리 실패가 봉인을 막지 않게 한다. 남은 판은 그 체인에서 AI 예산을 다시 정하면 버려진다.
    if newly {
        let _ = super::mandate::drop_notes(&owner, id);
    }
    Ok(address)
}

/// 등록부에서 지운 뒤 키 파일을 지운다. 떠 있는 사이드카는 다음 요청부터 키 없는 연결이 된다.
pub(crate) fn revoke(id: &str, password: Option<String>) -> Result<(), String> {
    let password = password.map(Zeroizing::new);
    if !agent_id_ok(id) {
        return Err(unknown_agent(id));
    }
    let _lock = write_lock();
    let permit = crate::finance::wallet_mutation()?;
    let mut change = SealChange::begin(&permit).map_err(|_| BLOCKED)?;
    let mut agents = change.agents_source().cloned().unwrap_or_default();
    if let Some(entry) = agents.remove(id) {
        // 위임장 머리를 지우면 그 AI의 울타리가 사라지므로 비밀번호를 받는다.
        let relaxes = !entry.mandate_heads.is_empty();
        let owner = change.owner().clone();
        change.agents(Some(agents), relaxes)?;
        let keys = change.signing_keys(password)?.ok_or(NEEDS_UNLOCK)?;
        change.commit(&permit, Some(&keys), || Ok(()))?;
        // 회수가 봉인된 뒤에만 판을 지운다. 지우지 못하면 다시 연결할 때 지운다.
        let _ = super::mandate::drop_notes(&owner, id);
    }
    match fs::remove_file(key_path(id)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(ts!(
            "AI 키를 지우지 못했습니다.",
            "Couldn't delete the AI key."
        )
        .into()),
    }
}

/// 연결 전에 키를 준비하고 주소를 돌려준다. 잠금 상태면 `SEAL_NEEDS_UNLOCK`.
#[tauri::command]
pub(crate) fn prepare_agent_key(id: String, password: Option<String>) -> Result<String, String> {
    let address = ensure_key(&id, password)?;
    if id == crate::policy::WORKER_AGENT_ID {
        crate::worker::on_worker_key_ensured();
    }
    Ok(address)
}

#[tauri::command]
pub(crate) fn revoke_agent_key(id: String, password: Option<String>) -> Result<(), String> {
    if id == crate::policy::WORKER_AGENT_ID {
        return crate::worker::revoke_key_with_hold(password);
    }
    revoke(&id, password)
}
