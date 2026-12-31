// 사용액 장부 형식과 순수 연산. 모든 맵은 BTreeMap이라 직렬화 순서가 결정적이다.
// 무결성 서명을 나중에 얹을 수 있도록 판 번호와 필드 순서를 고정한다.

use crate::i18n::ts;
use crate::policy::owner::deserialize_by_owner;
use alloy::primitives::U256;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

pub(crate) const LEDGER_VERSION: u32 = 1;
pub(crate) const STATE_RESERVED: &str = "reserved";
pub(crate) const STATE_SPENT: &str = "spent";
pub(crate) const STATE_REFUNDED: &str = "refunded";
/// 일별 합계와 건별 기록을 남겨 두는 기간(일). 이보다 오래된 건은 더 이상 환불하지 않는다.
pub(crate) const KEEP_DAYS: u64 = 8;
/// 닫힌 프로젝트 기록을 남겨 두는 기간(초).
pub(crate) const CLOSED_KEEP_SECS: u64 = 30 * 86_400;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentSpendFile {
    pub(crate) v: u32,
    #[serde(deserialize_with = "deserialize_by_owner")]
    pub(crate) by_owner: BTreeMap<String, OwnerAgentSpend>,
}

impl Default for AgentSpendFile {
    fn default() -> Self {
        Self {
            v: LEDGER_VERSION,
            by_owner: BTreeMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerAgentSpend {
    /// 위임장 줄기(stem) id → 사용액.
    #[serde(default, deserialize_with = "unique_keys")]
    pub(crate) mandates: BTreeMap<String, Usage>,
    /// `project_key` → 프로젝트 예산.
    #[serde(default, deserialize_with = "unique_keys")]
    pub(crate) projects: BTreeMap<String, ProjectBudget>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Usage {
    /// USDC 최소 단위 십진 문자열.
    pub(crate) total: String,
    /// UTC 일 번호 → 그날 사용액.
    #[serde(default, deserialize_with = "unique_keys")]
    pub(crate) by_day: BTreeMap<u64, String>,
    /// 결제 요청 id → 건별 기록.
    #[serde(default, deserialize_with = "unique_keys")]
    pub(crate) charges: BTreeMap<String, Charge>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Charge {
    pub(crate) amount: String,
    pub(crate) day: u64,
    /// `reserved` | `spent` | `refunded`.
    pub(crate) state: String,
    /// 나간 결제의 x402 nonce 또는 거래 해시(소문자). 미지출 확정을 내역과 맞출 때 쓴다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) link: String,
    /// 예약 시각(유닉스 초).
    #[serde(default)]
    pub(crate) at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectBudget {
    pub(crate) project: String,
    pub(crate) agent: String,
    pub(crate) agent_address: String,
    pub(crate) chain_id: u64,
    pub(crate) from: String,
    pub(crate) budget: String,
    pub(crate) spent: String,
    /// 사람이 승인한 판매자 정규화 origin(정렬·중복 없음).
    pub(crate) sellers: Vec<String>,
    pub(crate) opened_at: u64,
    pub(crate) last_active: u64,
    pub(crate) closed: bool,
    /// 연 시점의 앱 실행·세션 표지. 세션이 잠기거나 앱이 다시 켜지면 달라져 닫힌 것으로 본다.
    #[serde(default)]
    pub(crate) session: String,
    #[serde(default, deserialize_with = "unique_keys")]
    pub(crate) charges: BTreeMap<String, Charge>,
}

/// 같은 키가 두 번 나오면 뒤의 값으로 덮어쓰지 않고 장부 전체를 거부한다.
fn unique_keys<'de, D, K, V>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: Deserialize<'de> + Ord,
    V: Deserialize<'de>,
{
    use serde::de::{Error, MapAccess, Visitor};
    use std::marker::PhantomData;
    struct Unique<K, V>(PhantomData<(K, V)>);
    impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> Visitor<'de> for Unique<K, V> {
        type Value = BTreeMap<K, V>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object with unique keys")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((k, v)) = map.next_entry::<K, V>()? {
                if out.insert(k, v).is_some() {
                    return Err(A::Error::custom("duplicate key"));
                }
            }
            Ok(out)
        }
    }
    deserializer.deserialize_map(Unique(PhantomData))
}

pub(crate) fn invalid() -> String {
    ts!(
        "AI 사용액 장부의 형식이나 금액을 확인하지 못했습니다.",
        "Couldn't verify the format or amounts of the AI spending ledger."
    )
    .into()
}

/// 장부를 읽거나 해석하지 못했을 때. 사용자가 AI 연결 화면에서 새로 시작할 수 있다.
pub(crate) fn damaged() -> String {
    ts!(
        "AI 사용액 장부를 읽지 못해 등록된 AI의 결제를 막고 있습니다. AI 연결 화면에서 장부를 새로 시작할 수 있습니다.",
        "Couldn't read the AI spending ledger, so payments from registered AIs are blocked. You can start the ledger over in Connect."
    )
    .into()
}

/// 장부의 마지막 기록이 기기 시계의 오늘보다 늦을 때.
pub(crate) fn clock_behind() -> String {
    ts!(
        "기기 시계가 AI 사용액 장부의 마지막 기록보다 이르게 맞춰져 있어 등록된 AI의 결제를 막고 있습니다. 시계를 맞추거나 AI 연결 화면에서 기록을 지금 날짜로 맞춰 주십시오.",
        "This device's clock is earlier than the last entry in the AI spending ledger, so payments from registered AIs are blocked. Fix the clock, or move the entries to today in Connect."
    )
    .into()
}

pub(crate) fn decimal(raw: &str) -> Result<U256, String> {
    if raw.is_empty() || raw.len() > 78 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    U256::from_str_radix(raw, 10).map_err(|_| invalid())
}

pub(super) fn add_to(raw: &mut String, v: U256) -> Result<(), String> {
    *raw = decimal(raw)?
        .checked_add(v)
        .ok_or_else(invalid)?
        .to_string();
    Ok(())
}

fn sub_from(raw: &mut String, v: U256) -> Result<(), String> {
    *raw = decimal(raw)?.saturating_sub(v).to_string();
    Ok(())
}

fn check_charge(c: &Charge) -> Result<(), String> {
    decimal(&c.amount)?;
    let state_ok = matches!(
        c.state.as_str(),
        STATE_RESERVED | STATE_SPENT | STATE_REFUNDED
    );
    if !state_ok {
        return Err(invalid());
    }
    Ok(())
}

/// 읽은 장부의 금액·상태·날짜를 검증한다. 미래 날짜는 시계 역전으로 보고 거부한다.
pub(crate) fn validate(file: &AgentSpendFile, today: u64) -> Result<(), String> {
    validate_format(file)?;
    if latest_day(file) > today {
        return Err(clock_behind());
    }
    Ok(())
}

/// 판 번호·금액·상태만 검증한다(날짜는 보지 않는다).
pub(crate) fn validate_format(file: &AgentSpendFile) -> Result<(), String> {
    if file.v != LEDGER_VERSION {
        return Err(invalid());
    }
    for owner in file.by_owner.values() {
        for u in owner.mandates.values() {
            decimal(&u.total)?;
            for v in u.by_day.values() {
                decimal(v)?;
            }
            for c in u.charges.values() {
                check_charge(c)?;
            }
        }
        for p in owner.projects.values() {
            decimal(&p.budget)?;
            decimal(&p.spent)?;
            for c in p.charges.values() {
                check_charge(c)?;
            }
        }
    }
    Ok(())
}

/// 장부에 적힌 가장 늦은 UTC 일 번호(기록이 없으면 0).
pub(crate) fn latest_day(file: &AgentSpendFile) -> u64 {
    let mut latest = 0;
    for owner in file.by_owner.values() {
        for u in owner.mandates.values() {
            let days = u.by_day.keys().copied().chain(u.charges.values().map(|c| c.day));
            latest = days.fold(latest, u64::max);
        }
        for p in owner.projects.values() {
            latest = p.charges.values().map(|c| c.day).fold(latest, u64::max);
        }
    }
    latest
}

/// 환불된 요청만 같은 id로 다시 예약할 수 있다(자율 승인이 사람에게 넘긴 뒤의 재승인).
fn reservable(charges: &BTreeMap<String, Charge>, id: &str) -> bool {
    !id.is_empty() && charges.get(id).is_none_or(|c| c.state == STATE_REFUNDED)
}

fn new_charge(amount: U256, day: u64, at: u64) -> Charge {
    Charge {
        amount: amount.to_string(),
        day,
        state: STATE_RESERVED.into(),
        link: String::new(),
        at,
    }
}

impl Usage {
    /// (전체, 오늘) 사용액.
    pub(crate) fn used(&self, today: u64) -> Result<(U256, U256), String> {
        let day = self
            .by_day
            .get(&today)
            .map_or(Ok(U256::ZERO), |v| decimal(v))?;
        Ok((decimal(&self.total)?, day))
    }

    pub(crate) fn reserve(
        &mut self,
        id: &str,
        amount: U256,
        day: u64,
        at: u64,
    ) -> Result<(), String> {
        if !reservable(&self.charges, id) {
            return Err(invalid());
        }
        if self.total.is_empty() {
            self.total = "0".into();
        }
        add_to(&mut self.total, amount)?;
        add_to(self.by_day.entry(day).or_insert_with(|| "0".into()), amount)?;
        self.charges.insert(id.into(), new_charge(amount, day, at));
        Ok(())
    }

    pub(super) fn refund(&mut self, id: &str) -> Result<bool, String> {
        let Some(c) = self
            .charges
            .get_mut(id)
            .filter(|c| c.state != STATE_REFUNDED)
        else {
            return Ok(false);
        };
        let amount = decimal(&c.amount)?;
        c.state = STATE_REFUNDED.into();
        let day = c.day;
        sub_from(&mut self.total, amount)?;
        if let Some(v) = self.by_day.get_mut(&day) {
            sub_from(v, amount)?;
        }
        Ok(true)
    }
}

impl ProjectBudget {
    pub(crate) fn remaining(&self) -> Result<U256, String> {
        Ok(decimal(&self.budget)?.saturating_sub(decimal(&self.spent)?))
    }

    pub(crate) fn reserve(
        &mut self,
        id: &str,
        amount: U256,
        day: u64,
        at: u64,
    ) -> Result<(), String> {
        if !reservable(&self.charges, id) {
            return Err(invalid());
        }
        add_to(&mut self.spent, amount)?;
        self.charges.insert(id.into(), new_charge(amount, day, at));
        Ok(())
    }

    pub(crate) fn add_seller(&mut self, origin: &str) {
        if let Err(i) = self.sellers.binary_search_by(|s| s.as_str().cmp(origin)) {
            self.sellers.insert(i, origin.into());
        }
    }

    fn refund(&mut self, id: &str) -> Result<bool, String> {
        let Some(c) = self
            .charges
            .get_mut(id)
            .filter(|c| c.state != STATE_REFUNDED)
        else {
            return Ok(false);
        };
        let amount = decimal(&c.amount)?;
        c.state = STATE_REFUNDED.into();
        sub_from(&mut self.spent, amount)?;
        Ok(true)
    }
}

fn charges_mut(o: &mut OwnerAgentSpend) -> impl Iterator<Item = &mut BTreeMap<String, Charge>> {
    o.mandates
        .values_mut()
        .map(|u| &mut u.charges)
        .chain(o.projects.values_mut().map(|p| &mut p.charges))
}

impl OwnerAgentSpend {
    /// 이 요청의 모든 예약을 한 번만 돌려준다. 이미 환불한 건은 다시 돌려주지 않는다.
    pub(crate) fn refund(&mut self, id: &str) -> Result<bool, String> {
        let mut any = false;
        for u in self.mandates.values_mut() {
            any |= u.refund(id)?;
        }
        for p in self.projects.values_mut() {
            any |= p.refund(id)?;
        }
        Ok(any)
    }

    /// 나간(또는 나갔을 수 있는) 결제로 확정한다. 환불된 건은 되살리지 않는다.
    pub(crate) fn mark_spent(&mut self, id: &str, link: &str) -> bool {
        let mut any = false;
        for charges in charges_mut(self) {
            if let Some(c) = charges.get_mut(id).filter(|c| c.state == STATE_RESERVED) {
                c.state = STATE_SPENT.into();
                c.link = link.trim().to_ascii_lowercase();
                any = true;
            }
        }
        any
    }

    /// 확정 대기 중인 건(id, 상태, 링크, 예약 시각) 목록. 같은 id는 한 번만 담는다.
    pub(crate) fn open_charges(&self, today: u64) -> BTreeMap<String, Charge> {
        let mut out = BTreeMap::new();
        let all = self
            .mandates
            .values()
            .flat_map(|u| u.charges.iter())
            .chain(self.projects.values().flat_map(|p| p.charges.iter()));
        for (id, c) in all {
            if c.state != STATE_REFUNDED && c.day.saturating_add(KEEP_DAYS) >= today {
                out.entry(id.clone()).or_insert_with(|| c.clone());
            }
        }
        out
    }

    /// 오래된 일별 합계·건별 기록과 오래 닫힌 프로젝트를 지운다(전체 합계는 남긴다).
    /// 결말을 모르는 위임장 예약은 사람이 풀 수 있도록 기간이 지나도 남긴다.
    pub(crate) fn prune(&mut self, today: u64, now: u64) {
        let keep = |day: &u64| day.saturating_add(KEEP_DAYS) >= today;
        for u in self.mandates.values_mut() {
            u.by_day.retain(|d, _| keep(d));
            u.charges
                .retain(|_, c| keep(&c.day) || c.state == STATE_RESERVED);
        }
        self.projects
            .retain(|_, p| !p.closed || p.last_active.saturating_add(CLOSED_KEEP_SECS) >= now);
        for p in self.projects.values_mut() {
            p.charges.retain(|_, c| keep(&c.day));
        }
    }
}
