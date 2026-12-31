// AI 연결 화면용 에이전트 목록과 위임장 편집 커맨드.
use super::{
    issue::{self, Edit},
    keys, mandate, usdc_display, ActiveMandate,
};
use crate::i18n::ts;
use crate::policy::{is_official_agent_id, AGENTS_DIR, AGENT_IDS};
use crate::store::{data_dir, now_secs};
use serde::{Deserialize, Serialize};
use std::io::Read;

/// 사이드카 하트비트가 이 시간 안이면 떠 있다고 본다.
const ALIVE_SECS: u64 = 15;
const ALIVE_MAX_BYTES: u64 = 4 * 1024;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct MandateView {
    pub(crate) id: String,
    pub(crate) stem: String,
    /// USDC 십진 문자열.
    pub(crate) budget: String,
    /// USDC 십진 문자열, "0"이면 일일 한도 없음.
    pub(crate) daily: String,
    pub(crate) sellers: Vec<String>,
    pub(crate) expires_at: u64,
    pub(crate) issued_at: u64,
    pub(crate) stale: bool,
    /// 세션 자율 승인 건당 한도(USDC 십진), "0"이면 자율 승인하지 않는다.
    pub(crate) auto_per_tx: String,
}

impl From<&ActiveMandate> for MandateView {
    fn from(m: &ActiveMandate) -> Self {
        Self {
            id: m.id.clone(),
            stem: m.stem.clone(),
            budget: usdc_display(&m.body.budget),
            daily: usdc_display(&m.body.daily),
            sellers: m.body.sellers.clone(),
            expires_at: m.body.expires_at,
            issued_at: m.body.issued_at,
            stale: m.stale,
            auto_per_tx: usdc_display(m.body.auto_per_tx.as_deref().unwrap_or("0")),
        }
    }
}

#[derive(Serialize, Debug)]
pub(crate) struct AgentView {
    pub(crate) id: String,
    /// 검증된 봉인 등록부에 있다.
    pub(crate) registered: bool,
    pub(crate) address: Option<String>,
    /// 읽을 수 있는 키 파일이 있다.
    pub(crate) key_file: bool,
    pub(crate) alive: bool,
    /// 떠 있는 사이드카가 키를 읽었다.
    pub(crate) keyed: bool,
    pub(crate) mandate: Option<MandateView>,
    /// 위임장을 확인하지 못해 이 AI의 결제를 막고 있으면 그 이유.
    pub(crate) mandate_error: Option<String>,
}

#[derive(Deserialize)]
struct Alive {
    ts: u64,
    #[serde(default)]
    keyed: bool,
}

fn alive(id: &str) -> Option<Alive> {
    let path = data_dir()
        .ok()?
        .join(AGENTS_DIR)
        .join(format!("{id}.alive.json"));
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let file = opts.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut raw = Vec::new();
    file.take(ALIVE_MAX_BYTES).read_to_end(&mut raw).ok()?;
    let beat: Alive = serde_json::from_slice(&raw).ok()?;
    let now = now_secs();
    (beat.ts <= now.saturating_add(ALIVE_SECS) && now.saturating_sub(beat.ts) <= ALIVE_SECS)
        .then_some(beat)
}

/// 사이드카가 떠 있는지와 키를 읽었는지 `(alive, keyed)`.
pub(crate) fn alive_info(id: &str) -> (bool, bool) {
    alive(id).map_or((false, false), |b| (true, b.keyed))
}

#[tauri::command]
pub(crate) fn get_agents() -> Vec<AgentView> {
    let sealed = crate::seal::gate::sealed_agents().ok();
    let store = sealed
        .as_ref()
        .map(|s| mandate::MandateStore::load(s.chain_id));
    let mut ids: Vec<String> = AGENT_IDS.iter().map(|&id| id.to_string()).collect();
    if let Some(s) = &sealed {
        for id in s.agents.keys() {
            if !is_official_agent_id(id) {
                ids.push(id.clone());
            }
        }
    }
    ids.into_iter()
        .map(|id| {
            let entry = sealed.as_ref().and_then(|s| s.agents.get(&id));
            let (mandate, mandate_error) = match (sealed.as_ref(), store.as_ref(), entry) {
                (Some(s), Some(st), Some(e)) => match st.active_for(e, &id, s.chain_id, &s.owner) {
                    Ok(m) => (m.as_ref().map(MandateView::from), None),
                    Err(err) => (None, Some(err)),
                },
                _ => (None, None),
            };
            let beat = alive(&id);
            AgentView {
                registered: entry.is_some(),
                address: entry.map(|e| e.address.clone()),
                key_file: keys::read_key(&id).is_ok_and(|k| k.is_some()),
                alive: beat.is_some(),
                keyed: beat.is_some_and(|b| b.keyed),
                mandate,
                mandate_error,
                id,
            }
        })
        .collect()
}

/// 십진 USDC를 최소 단위로 바꾼다. 빈 값은 0이다.
fn usdc_units(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok("0".into());
    }
    let units = crate::limits::parse_usdc_nonneg(raw, 6)?;
    u64::try_from(units)
        .map(|u| u.to_string())
        .map_err(|_| ts!("금액이 너무 큽니다", "That amount is too large").into())
}

/// `set_mandate` 입력값을 키 발급·봉인 변경 전에 미리 검증한다.
pub(crate) fn precheck_set_mandate(
    budget: &str,
    daily: &str,
    sellers: &[String],
    expires_days: u64,
    auto_per_tx: Option<&str>,
) -> Result<(), String> {
    if expires_days > crate::policy::MANDATE_MAX_DAYS {
        return Err(ts!("기간이 너무 깁니다.", "That period is too long.").into());
    }
    let budget = usdc_units(budget)?;
    let daily = usdc_units(daily)?;
    if budget == "0" {
        return Err(ts!(
            "AI 예산 총액은 0보다 커야 합니다.",
            "The AI budget must be more than 0."
        )
        .into());
    }
    let auto = auto_per_tx.map(usdc_units).transpose()?;
    issue::clean_auto_per_tx(auto, &budget, &daily)?;
    issue::clean_sellers(sellers)?;
    Ok(())
}

/// 위임장을 쓰거나 바꾼다. 발급·확대는 비밀번호가 필요하고, 좁히기는 열린 세션으로도 된다.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_mandate(
    agent: String,
    password: Option<String>,
    budget: String,
    daily: String,
    sellers: Vec<String>,
    expires_days: u64,
    preserve_expires_at: bool,
    auto_per_tx: Option<String>,
) -> Result<MandateView, String> {
    let edit = Edit::Set {
        budget: usdc_units(&budget)?,
        daily: usdc_units(&daily)?,
        sellers,
        expires_days,
        preserve_expires_at,
        auto_per_tx: auto_per_tx.as_deref().map(usdc_units).transpose()?,
    };
    let active = issue::write(&agent, edit, password)?.ok_or(crate::seal::STALE)?;
    Ok(MandateView::from(&active))
}

/// 해지 판을 서명해 잇는다. 울타리를 걷는 변경이라 비밀번호가 필요하다.
#[tauri::command]
pub(crate) fn end_mandate(agent: String, password: Option<String>) -> Result<(), String> {
    issue::write(&agent, Edit::End, password).map(|_| ())
}
