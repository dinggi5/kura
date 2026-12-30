// 위임장 저장소(소유자별 결정적 정렬)·판 사슬 검증·봉인 머리 대조.
use super::{recover, ActiveMandate};
use crate::i18n::ts;
use crate::policy::{
    chain_file_name, mandate_signing_bytes, normalize_evm_address, normalize_seller, MandateBody,
    RegisteredAgent, SignedNote, WalletOwner, MANDATE_KIND, MANDATE_MAX_SELLERS,
};
use crate::seal::STALE;
use crate::store::{data_dir, write_atomic_durable};
use alloy::primitives::{hex, keccak256};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Read, path::PathBuf};

pub(super) const STORE_VERSION: u32 = 1;
const STORE_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// 에이전트·소유자마다 남기는 판 수 상한(사슬 전체를 검증하므로 무한히 늘지 않게 한다).
pub(super) const MAX_NOTES: usize = 256;

type Notes = BTreeMap<String, Vec<SignedNote>>;

/// `~/.kura/mandates[-체인].json`. 소유자(계정 0) → 에이전트 → 판 목록.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Store {
    pub(super) v: u32,
    #[serde(deserialize_with = "crate::policy::owner::deserialize_by_owner")]
    pub(super) by_owner: BTreeMap<String, Notes>,
}

impl Store {
    pub(super) fn notes(&self, owner: &WalletOwner, agent: &str) -> &[SignedNote] {
        self.by_owner
            .get(owner.as_str())
            .and_then(|m| m.get(agent))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

pub(super) fn path(chain_id: u64) -> Result<PathBuf, String> {
    Ok(data_dir()?.join(chain_file_name(chain_id, "mandates")))
}

pub(super) fn unreadable() -> String {
    ts!(
        "AI 예산 파일을 읽지 못해 이 AI의 결제를 막고 있습니다.",
        "Couldn't read the AI budget file, so this AI's payments are blocked."
    )
    .into()
}

fn rolled_back() -> String {
    ts!(
        "AI 예산 기록이 설정 보호 기록과 맞지 않아 이 AI의 결제를 막고 있습니다. AI 연결 화면에서 AI 예산을 다시 정해 주십시오.",
        "The AI budget record doesn't match the settings protection record, so this AI's payments are blocked. Set the AI budget again in Connect."
    )
    .into()
}

pub(super) enum Loaded {
    Missing,
    Parsed(Store),
    Damaged,
}

pub(super) fn read_store(chain_id: u64) -> Result<Loaded, String> {
    let path = path(chain_id)?;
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
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        _ => return Err(unreadable()),
    }
    let file = match opts.open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(_) => return Err(unreadable()),
    };
    let meta = file.metadata().map_err(|_| unreadable())?;
    if !meta.is_file() || meta.len() > STORE_MAX_BYTES {
        return Err(unreadable());
    }
    let mut raw = Vec::new();
    file.take(STORE_MAX_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|_| unreadable())?;
    Ok(match serde_json::from_slice::<Store>(&raw) {
        Ok(store) if store.v == STORE_VERSION => Loaded::Parsed(store),
        _ => Loaded::Damaged,
    })
}

pub(super) fn write_store(chain_id: u64, store: &Store) -> Result<(), String> {
    let bytes = serde_json::to_vec(store).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > STORE_MAX_BYTES {
        return Err(ts!(
            "AI 예산 기록이 너무 많습니다.",
            "There are too many AI budget records."
        )
        .into());
    }
    crate::seal::durable(write_atomic_durable(&path(chain_id)?, &bytes))
}

/// 등록부에 없는 에이전트의 판을 모든 체인 파일에서 지운다. 봉인 머리 없이 남은 판은
/// 회수·재연결 뒤 «봉인과 맞지 않음»으로 막히게 하므로, 등록부에서 지우거나 새로 넣는 봉인 변경이 끝난 뒤 부른다.
/// 손상된 파일은 그대로 둔다(발급 때 보관하고 새로 시작한다).
pub(super) fn drop_notes(owner: &WalletOwner, agent: &str) -> Result<(), String> {
    for chain in crate::policy::SUPPORTED_CHAIN_IDS {
        let Loaded::Parsed(mut store) = read_store(chain)? else {
            continue;
        };
        let Some(by_agent) = store.by_owner.get_mut(owner.as_str()) else {
            continue;
        };
        if by_agent.remove(agent).is_none() {
            continue;
        }
        if by_agent.is_empty() {
            store.by_owner.remove(owner.as_str());
        }
        write_store(chain, &store)?;
    }
    Ok(())
}

/// 봉인 `mandate_heads` 값(소문자 hex 64자, 0x 없음).
pub(crate) fn head_of(message: &str) -> String {
    hex::encode(keccak256(mandate_signing_bytes(message)))
}

pub(super) fn units_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 20
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'))
        && s.parse::<u64>().is_ok()
}

/// 서명·본문·주체가 모두 맞는 판만 받는다. 본문은 다시 직렬화한 바이트와 같아야 한다.
pub(super) fn parse_note(
    note: &SignedNote,
    owner: &WalletOwner,
    agent: &str,
    chain: u64,
) -> Option<MandateBody> {
    let body: MandateBody = serde_json::from_str(&note.message).ok()?;
    let canonical = serde_json::to_string(&body).ok()? == note.message;
    let sellers_ok = body.sellers.len() <= MANDATE_MAX_SELLERS
        && body.sellers.windows(2).all(|w| w[0] < w[1])
        && body
            .sellers
            .iter()
            .all(|s| normalize_seller(s).ok().as_deref() == Some(s.as_str()));
    let ok = canonical
        && body.v == 1
        && body.kind == MANDATE_KIND
        && body.chain_id == chain
        && body.owner == owner.as_str()
        && note.signer == owner.as_str()
        && body.agent == agent
        && body.id.starts_with("m-")
        && normalize_evm_address(&body.agent_address).ok().as_deref()
            == Some(body.agent_address.as_str())
        && units_ok(&body.budget)
        && units_ok(&body.daily)
        && (body.revoked || body.budget != "0")
        && body
            .auto_per_tx
            .as_deref()
            .is_none_or(|s| units_ok(s) && s != "0")
        && sellers_ok
        && recover(&mandate_signing_bytes(&note.message), &note.sig)
            .is_some_and(|a| a == owner.as_bytes20());
    ok.then_some(body)
}

/// 판 전체가 하나의 사슬이어야 한다(첫 판 prev 빈 값, 이후 직전 id·시각 비감소). 하나라도 어긋나면 Err.
pub(super) fn chain_of(
    notes: &[SignedNote],
    owner: &WalletOwner,
    agent: &str,
    chain: u64,
) -> Result<Vec<MandateBody>, String> {
    let mut out: Vec<MandateBody> = Vec::with_capacity(notes.len());
    for note in notes {
        let body = parse_note(note, owner, agent, chain).ok_or_else(rolled_back)?;
        let linked = match out.last() {
            None => body.prev.is_empty(),
            Some(p) => body.prev == p.id && body.issued_at >= p.issued_at,
        };
        if !linked {
            return Err(rolled_back());
        }
        out.push(body);
    }
    Ok(out)
}

/// 해지 판 뒤에 처음 발급된 판이 줄기의 시작이다.
pub(super) fn stem_of(bodies: &[MandateBody]) -> String {
    let start = bodies.iter().rposition(|b| b.revoked).map_or(0, |i| i + 1);
    bodies.get(start).map(|b| b.id.clone()).unwrap_or_default()
}

/// 이미 읽은 위임장 저장소 스냅샷으로 봉인 머리와 최신 판을 대조한다.
fn active_in_store(
    entry: &RegisteredAgent,
    agent: &str,
    chain_id: u64,
    owner: &WalletOwner,
    store: &Store,
) -> Result<Option<(ActiveMandate, Vec<MandateBody>)>, String> {
    let head = entry.mandate_heads.get(&chain_id);
    let notes = store.notes(owner, agent);
    let Some(last) = notes.last() else {
        return match head {
            None => Ok(None),
            Some(_) => Err(rolled_back()),
        };
    };
    let bodies = chain_of(notes, owner, agent, chain_id)?;
    if head != Some(&head_of(&last.message)) {
        return Err(rolled_back());
    }
    let body = bodies.last().cloned().ok_or_else(rolled_back)?;
    if body.revoked {
        return Ok(None);
    }
    let active = ActiveMandate {
        id: body.id.clone(),
        stem: stem_of(&bodies),
        stale: body.agent_address != entry.address,
        body,
    };
    Ok(Some((active, bodies)))
}

/// 한 번 읽은 `mandates.json` 스냅샷. 여러 에이전트를 순회할 때 디스크 읽기·파싱을 1회로 재사용한다.
pub(crate) struct MandateStore(Result<Store, String>);

impl MandateStore {
    pub(crate) fn load(chain_id: u64) -> Self {
        let store = match read_store(chain_id) {
            Ok(Loaded::Missing) => Ok(Store::default()),
            Ok(Loaded::Parsed(store)) => Ok(store),
            Ok(Loaded::Damaged) => Err(rolled_back()),
            Err(e) => Err(e),
        };
        Self(store)
    }

    /// 이미 읽은 봉인 항목과 저장소 스냅샷으로 현재 활성 판을 대조한다.
    pub(crate) fn active_for(
        &self,
        entry: &RegisteredAgent,
        agent: &str,
        chain_id: u64,
        owner: &WalletOwner,
    ) -> Result<Option<ActiveMandate>, String> {
        let store = self.0.as_ref().map_err(Clone::clone)?;
        Ok(active_in_store(entry, agent, chain_id, owner, store)?.map(|(a, _)| a))
    }
}

/// 봉인 머리와 파일의 최신 판을 대조해 현재 판을 돌려준다(해지·없음은 None, 어긋나면 Err).
pub(super) fn active_in(
    entry: &RegisteredAgent,
    agent: &str,
    chain_id: u64,
    owner: &WalletOwner,
) -> Result<Option<ActiveMandate>, String> {
    MandateStore::load(chain_id).active_for(entry, agent, chain_id, owner)
}

/// 봉인된 등록부의 `mandate_heads[chain_id]`와 맞는 최신 판을 돌려준다(해지·없음은 None).
pub(crate) fn mandate_for(
    agent: &str,
    chain_id: u64,
    owner: &WalletOwner,
) -> Result<Option<ActiveMandate>, String> {
    let sealed = crate::seal::gate::sealed_agents()?;
    if &sealed.owner != owner {
        return Err(STALE.into());
    }
    match sealed.agents.get(agent) {
        Some(entry) => active_in(entry, agent, chain_id, owner),
        None => Ok(None),
    }
}

/// 봉인된 등록부(`mandate_heads`)와 사슬 검증을 모두 통과한 저장소에서 특정 판 ID(`id`)의 서명 원문을 꺼낸다.
/// 봉인이 깨졌거나, 파일 끝 판이 봉인 머리와 다르거나, 해당 판이 해지 판이면 `None`을 반환한다.
pub(crate) fn note_by_id(
    owner: &WalletOwner,
    agent: &str,
    chain_id: u64,
    id: &str,
) -> Option<SignedNote> {
    if id.is_empty() {
        return None;
    }
    let sealed = crate::seal::gate::sealed_agents().ok()?;
    if &sealed.owner != owner || sealed.chain_id != chain_id {
        return None;
    }
    let head = sealed.agents.get(agent)?.mandate_heads.get(&chain_id)?;
    let Loaded::Parsed(store) = read_store(chain_id).ok()? else {
        return None;
    };
    let notes = store.notes(owner, agent);
    let last = notes.last()?;
    if &head_of(&last.message) != head {
        return None;
    }
    let bodies = chain_of(notes, owner, agent, chain_id).ok()?;
    let idx = bodies.iter().position(|b| b.id == id && !b.revoked)?;
    notes.get(idx).cloned()
}

/// 쓸 수 있는 위임장 줄기마다 그 줄기에 속한 판 id 들. 내역의 위임장 표지로 줄기 사용액을 다시 셀 때 쓴다.
/// 에이전트 하나의 위임장 오류가 다른 정상 에이전트의 사용액 재집계를 막지 않도록 에이전트 단위로 격리한다.
pub(crate) fn stem_members(
    chain_id: u64,
    owner: &WalletOwner,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    let sealed = crate::seal::gate::sealed_agents()?;
    if &sealed.owner != owner {
        return Err(STALE.into());
    }
    let store = match read_store(chain_id)? {
        Loaded::Missing => Store::default(),
        Loaded::Parsed(store) => store,
        Loaded::Damaged => return Err(rolled_back()),
    };
    let mut out = std::collections::BTreeMap::new();
    for (agent, entry) in &sealed.agents {
        let Ok(Some((active, bodies))) = active_in_store(entry, agent, chain_id, owner, &store)
        else {
            continue;
        };
        let start = bodies.iter().rposition(|b| b.revoked).map_or(0, |i| i + 1);
        out.insert(
            active.stem,
            bodies[start..].iter().map(|b| b.id.clone()).collect(),
        );
    }
    Ok(out)
}
