// 봉인 대상 에이전트 등록부(`agents.json`)의 엄격한 읽기·쓰기와 초기화.
use super::{
    invalid,
    storage::{self, FileData},
    CHAINS,
};
use crate::{
    policy::{
        agent_id_ok, agent_key_path, normalize_evm_address, AgentsFile, RegisteredAgent,
        AGENTS_FILE, AGENTS_FILE_MAX_BYTES, AGENTS_FILE_VERSION, AGENT_IDS,
    },
    store::jigap_dir,
};
use std::{collections::BTreeMap, fs, io::ErrorKind, path::PathBuf};

pub(crate) type Registry = BTreeMap<String, RegisteredAgent>;

fn path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(AGENTS_FILE))
}

pub(super) fn read_file() -> Result<FileData, String> {
    Ok(storage::read(&path()?, AGENTS_FILE_MAX_BYTES as usize))
}

/// 파일 부재는 등록부 없음(기존 봉인과 같은 해시)이고, 읽을 수 없거나 형식이 다르면 오류다.
pub(super) fn parse(data: &FileData) -> Result<Option<Registry>, String> {
    match data {
        FileData::Missing => Ok(None),
        FileData::Bytes(bytes) => {
            let file: AgentsFile = serde_json::from_slice(bytes).map_err(|_| invalid())?;
            // 앱이 쓴 바이트 그대로만 받아 중복 키·비표준 표기로 다른 해석이 생기지 않게 한다.
            if file.v != AGENTS_FILE_VERSION
                || serde_json::to_vec(&file).ok().as_deref() != Some(bytes.as_slice())
            {
                return Err(invalid());
            }
            validate(&file.agents)?;
            Ok(Some(file.agents))
        }
        FileData::Unreadable | FileData::Oversize(_) => Err(invalid()),
    }
}

fn head_ok(head: &str) -> bool {
    head.len() == 64
        && head
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn validate(agents: &Registry) -> Result<(), String> {
    for (id, agent) in agents {
        let canonical = normalize_evm_address(&agent.address).ok();
        if !agent_id_ok(id)
            || canonical.as_deref() != Some(agent.address.as_str())
            || agent
                .mandate_heads
                .iter()
                .any(|(chain, head)| !CHAINS.contains(chain) || !head_ok(head))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(super) fn write(agents: Option<&Registry>) -> Result<(), String> {
    let path = path()?;
    match agents {
        Some(agents) => {
            validate(agents)?;
            let file = AgentsFile {
                v: AGENTS_FILE_VERSION,
                agents: agents.clone(),
            };
            storage::write(&path, &file)
        }
        None => match fs::remove_file(&path) {
            Ok(()) => fs::File::open(jigap_dir()?)
                .and_then(|d| d.sync_all())
                .map_err(|_| invalid()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(_) => Err(invalid()),
        },
    }
}

/// 초기화한 봉인에는 등록부가 없으므로 남은 키도 지운다. 지우지 못한 키는 미등록 키로만 남는다.
pub(super) fn discard_keys() {
    let Ok(dir) = jigap_dir() else {
        return;
    };
    for id in AGENT_IDS {
        if let Some(key) = agent_key_path(&dir, id) {
            let _ = fs::remove_file(key);
        }
    }
}
