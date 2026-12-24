// 위임장 판을 계정 0 키로 서명해 잇고, 같은 봉인 변경으로 머리를 옮긴다.
use super::mandate::{
    chain_of, head_of, parse_note, path, read_store, stem_of, units_ok, unreadable, write_store,
    Loaded, Store, MAX_NOTES, STORE_VERSION,
};
use super::{unknown_agent, write_lock, ActiveMandate};
use crate::i18n::{tf, ts};
use crate::policy::{
    agent_id_ok, mandate_signing_bytes, normalize_seller, MandateBody, SignedNote, MANDATE_KIND,
    MANDATE_MAX_DAYS, MANDATE_MAX_SELLERS,
};
use crate::seal::{change::SealChange, gate::BLOCKED, NEEDS_UNLOCK, STALE};
use crate::store::now_secs;
use alloy::{primitives::hex, signers::SignerSync};
use std::fs;

/// 새 판이 이전 판보다 결제 범위를 넓히는지. 이전 판이 없거나 쓸 수 없으면 발급이라 넓힘이다.
pub(super) fn widens(old: Option<&MandateBody>, new: &MandateBody) -> bool {
    let Some(old) = old else {
        return true;
    };
    let n = |s: &str| s.parse::<u64>().unwrap_or(u64::MAX);
    // 0은 «제한 없음»이다.
    let lifted = |a: u64, b: u64| a != 0 && (b == 0 || b > a);
    // 자율 건당 한도는 없으면 자율 승인을 하지 않으므로 0과 같다.
    let auto = |b: &MandateBody| b.auto_per_tx.as_deref().map_or(0, n);
    new.revoked
        || auto(new) > auto(old)
        || n(&new.budget) > n(&old.budget)
        || lifted(n(&old.daily), n(&new.daily))
        || lifted(old.expires_at, new.expires_at)
        || (!old.sellers.is_empty()
            && (new.sellers.is_empty() || new.sellers.iter().any(|s| !old.sellers.contains(s))))
}

/// 위임장 편집. 금액은 USDC 최소 단위 십진 문자열.
pub(super) enum Edit {
    Set {
        budget: String,
        daily: String,
        sellers: Vec<String>,
        expires_days: u64,
        preserve_expires_at: bool,
        /// 세션 자율 승인 건당 한도. 없거나 "0"이면 자율 승인을 하지 않는다.
        auto_per_tx: Option<String>,
    },
    End,
}

/// 자율 건당 한도를 검증한다. 총액·하루 한도를 넘을 수 없고 "0"은 끔(None)으로 바꾼다.
pub(super) fn clean_auto_per_tx(
    raw: Option<String>,
    budget: &str,
    daily: &str,
) -> Result<Option<String>, String> {
    let Some(v) = raw.filter(|v| !v.is_empty() && v != "0") else {
        return Ok(None);
    };
    let n = |s: &str| s.parse::<u64>().unwrap_or(u64::MAX);
    if !units_ok(&v) || n(&v) > n(budget) || (daily != "0" && n(&v) > n(daily)) {
        return Err(ts!(
            "자율 결제 건당 한도는 AI 예산 총액과 하루 한도를 넘을 수 없습니다.",
            "The per-payment autopay limit can't exceed the AI budget total or its daily limit."
        )
        .into());
    }
    Ok(Some(v))
}

pub(super) fn clean_sellers(list: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for raw in list.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let seller = normalize_seller(raw).map_err(|_| {
            tf!(
                "판매자 주소가 올바르지 않습니다: {raw}",
                "That seller isn't valid: {raw}"
            )
        })?;
        out.push(seller);
    }
    out.sort_unstable();
    out.dedup();
    if out.len() > MANDATE_MAX_SELLERS {
        return Err(tf!(
            "허용 판매자는 {}곳까지입니다.",
            "Up to {} allowed sellers.",
            MANDATE_MAX_SELLERS
        ));
    }
    Ok(out)
}

/// 계정 0 키로 새 판을 서명해 잇고, 같은 봉인 변경으로 머리를 옮긴다. 넓히는 변경은 비밀번호가 필요하다.
pub(super) fn write(
    agent: &str,
    edit: Edit,
    password: Option<String>,
) -> Result<Option<ActiveMandate>, String> {
    if !agent_id_ok(agent) {
        return Err(unknown_agent(agent));
    }
    if let Edit::Set { expires_days, .. } = &edit {
        if *expires_days > MANDATE_MAX_DAYS {
            return Err(ts!("기간이 너무 깁니다.", "That period is too long.").into());
        }
    }
    let _lock = write_lock();
    let permit = crate::finance::wallet_mutation()?;
    let mut change = SealChange::begin(&permit).map_err(|_| BLOCKED)?;
    let owner = change.owner().clone();
    let chain = change.source().chain_id;
    if chain != crate::chain::active_chain().chain_id {
        return Err(STALE.into());
    }
    let mut agents = change.agents_source().cloned().unwrap_or_default();
    let entry = agents
        .get(agent)
        .cloned()
        .ok_or_else(|| ts!("먼저 이 AI를 연결해 주십시오.", "Connect this AI first."))?;
    let (mut store, damaged) = match read_store(chain)? {
        Loaded::Parsed(store) => (store, false),
        Loaded::Damaged => (Store::default(), true),
        Loaded::Missing => (Store::default(), false),
    };
    store.v = STORE_VERSION;
    // 봉인된 머리까지만 잇는다. 그 뒤의 봉인되지 않은 판과 끊긴 사슬은 버리고 새로 시작한다.
    let list = store.notes(&owner, agent);
    let head = entry.mandate_heads.get(&chain);
    let mut prefix = head
        .and_then(|h| list.iter().position(|n| &head_of(&n.message) == h))
        .map(|i| list[..=i].to_vec())
        .unwrap_or_default();
    let bodies = chain_of(&prefix, &owner, agent, chain).unwrap_or_else(|_| {
        prefix.clear();
        Vec::new()
    });
    let last = bodies.last();
    let usable = last.filter(|b| !b.revoked && b.agent_address == entry.address);
    let now = now_secs().max(last.map_or(0, |b| b.issued_at));
    let id = format!("m-{now}-{}", hex::encode(rand::random::<[u8; 4]>()));
    let body = match edit {
        Edit::Set {
            budget,
            daily,
            sellers,
            expires_days,
            preserve_expires_at,
            auto_per_tx,
        } => {
            if !units_ok(&budget) || budget == "0" || !units_ok(&daily) {
                return Err(ts!(
                    "AI 예산 총액은 0보다 커야 합니다.",
                    "The AI budget must be more than 0."
                )
                .into());
            }
            let auto_per_tx = clean_auto_per_tx(auto_per_tx, &budget, &daily)?;
            let expires_at = match (preserve_expires_at, usable) {
                (true, Some(prev)) => prev.expires_at,
                (true, None) => {
                    return Err(ts!(
                        "편집하는 사이 AI 예산이 바뀌었습니다. 다시 열어 확인해 주십시오.",
                        "The AI budget changed while editing. Reopen it and try again."
                    )
                    .into())
                }
                (false, _) if expires_days == 0 => 0,
                (false, _) => now.saturating_add(expires_days.saturating_mul(86_400)),
            };
            MandateBody {
                v: 1,
                kind: MANDATE_KIND.into(),
                id,
                chain_id: chain,
                owner: owner.to_string(),
                agent: agent.into(),
                agent_address: entry.address.clone(),
                budget,
                daily,
                sellers: clean_sellers(&sellers)?,
                expires_at,
                issued_at: now,
                prev: last.map(|b| b.id.clone()).unwrap_or_default(),
                revoked: false,
                auto_per_tx,
            }
        }
        Edit::End => {
            // 끝낼 판이 없고 봉인·파일도 비어 있으면 할 일이 없다.
            if last.is_some_and(|b| b.revoked)
                || (last.is_none() && head.is_none() && list.is_empty())
            {
                return Ok(None);
            }
            let base = last.cloned();
            MandateBody {
                v: 1,
                kind: MANDATE_KIND.into(),
                id,
                chain_id: chain,
                owner: owner.to_string(),
                agent: agent.into(),
                agent_address: base
                    .as_ref()
                    .map_or(entry.address.clone(), |b| b.agent_address.clone()),
                budget: base.as_ref().map_or("0".into(), |b| b.budget.clone()),
                daily: base.as_ref().map_or("0".into(), |b| b.daily.clone()),
                sellers: base.as_ref().map(|b| b.sellers.clone()).unwrap_or_default(),
                expires_at: base.as_ref().map_or(0, |b| b.expires_at),
                issued_at: now,
                auto_per_tx: base.as_ref().and_then(|b| b.auto_per_tx.clone()),
                prev: base.map(|b| b.id).unwrap_or_default(),
                revoked: true,
            }
        }
    };
    let relaxes = widens(usable, &body);
    let message = serde_json::to_string(&body).map_err(|e| e.to_string())?;
    let mut next = agents.get(agent).cloned().ok_or(STALE)?;
    next.mandate_heads.insert(chain, head_of(&message));
    agents.insert(agent.into(), next);
    change.agents(Some(agents), relaxes)?;
    let keys = change.signing_keys(password)?.ok_or(NEEDS_UNLOCK)?;
    if keys.owner != owner || keys.seal.address().into_array() != owner.as_bytes20() {
        return Err(STALE.into());
    }
    let sig = keys
        .seal
        .sign_message_sync(&mandate_signing_bytes(&message))
        .map_err(|e| e.to_string())?;
    let note = SignedNote {
        message,
        signer: owner.to_string(),
        sig: hex::encode_prefixed(sig.as_bytes()),
    };
    parse_note(&note, &owner, agent, chain).ok_or(STALE)?;
    prefix.push(note);
    if prefix.len() > MAX_NOTES {
        return Err(ts!(
            "AI 예산 기록이 너무 많습니다.",
            "There are too many AI budget records."
        )
        .into());
    }
    store
        .by_owner
        .entry(owner.to_string())
        .or_default()
        .insert(agent.into(), prefix.clone());
    let clear_session = change.relaxes_policy();
    change.commit(&permit, Some(&keys), || {
        // 손상된 파일은 보존하고 새로 시작한다. 다른 에이전트는 머리가 어긋나 닫힌 쪽으로 남는다.
        if damaged {
            let from = path(chain)?;
            let to = from.with_extension(format!("json.broken.{}", now_secs()));
            fs::rename(&from, &to).map_err(|_| unreadable())?;
        }
        write_store(chain, &store)
    })?;
    if clear_session {
        crate::session::clear();
    }
    if body.revoked {
        return Ok(None);
    }
    let bodies = chain_of(&prefix, &owner, agent, chain)?;
    Ok(Some(ActiveMandate {
        id: body.id.clone(),
        stem: stem_of(&bodies),
        stale: false,
        body,
    }))
}
