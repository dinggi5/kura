// 사용자 설정 — 한도·자율 결제·RPC·잠금 스키마와 기본값 정의 및 모듈 재노출.

mod commands;
mod managed;
mod owner;
mod storage;
#[cfg(test)]
mod tests;
mod validate;

pub(crate) use crate::policy::redact_urls;
pub(crate) use commands::*;
pub(crate) use managed::*;
pub(crate) use owner::{bind_wallet_owner_and_reset_auto, settings_guard};
pub(crate) use storage::{
    effective_rpc, read_settings, read_settings_for_update, save_settings, wallet_exists,
};
pub(crate) use validate::validate_chain_limits_with;

use crate::chain::{chain_by_id, BASE_MAINNET, BASE_SEPOLIA};
use crate::policy;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 지원하는 체인 ID 목록(체인별 한도 초기화·복구 기준).
pub(super) const SUPPORTED_CHAIN_IDS: [u64; 2] = [BASE_MAINNET.chain_id, BASE_SEPOLIA.chain_id];

/// 미지원(구 Arc 등) 체인 ID를 실제 동작 체인(Base Sepolia)으로 정규화한다.
pub(super) fn normalized_chain_id(chain_id: u64) -> u64 {
    chain_by_id(chain_id)
        .map(|c| c.chain_id)
        .unwrap_or(BASE_SEPOLIA.chain_id)
}

/// 체인별 결제·자율 결제 한도(십진수 문자열).
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub(crate) struct ChainLimits {
    pub(crate) single_usdc: String,
    pub(crate) daily_usdc: String,
    pub(crate) single_eth: String,
    pub(crate) daily_eth: String,
    /// 자율 결제 한도(USDC). "0" 이면 비활성(항상 비밀번호 승인).
    #[serde(default = "default_auto_approve_usdc")]
    pub(crate) auto_approve_usdc: String,
    /// 자율 결제 하루 한도(USDC). 자율 결제를 켜면 0보다 커야 한다.
    #[serde(default = "default_auto_approve_usdc")]
    pub(crate) auto_daily_usdc: String,
}

impl Default for ChainLimits {
    fn default() -> Self {
        Self {
            single_usdc: DEFAULT_SINGLE_USDC.into(),
            daily_usdc: DEFAULT_DAILY_USDC.into(),
            single_eth: DEFAULT_SINGLE_ETH.into(),
            daily_eth: DEFAULT_DAILY_ETH.into(),
            auto_approve_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
            auto_daily_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
        }
    }
}

impl ChainLimits {
    /// 한도 네 항목을 미확인(`LIMIT_UNKNOWN`)으로 두고 자율 결제를 비활성화한다.
    pub(super) fn unknown() -> Self {
        Self {
            single_usdc: crate::limits::LIMIT_UNKNOWN.into(),
            daily_usdc: crate::limits::LIMIT_UNKNOWN.into(),
            single_eth: crate::limits::LIMIT_UNKNOWN.into(),
            daily_eth: crate::limits::LIMIT_UNKNOWN.into(),
            auto_approve_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
            auto_daily_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
        }
    }

    /// 네 결제 한도 칸 중 하나라도 미확인(`LIMIT_UNKNOWN`)인지 판정한다.
    pub(super) fn has_unknown(&self) -> bool {
        [
            self.single_usdc.as_str(),
            self.daily_usdc.as_str(),
            self.single_eth.as_str(),
            self.daily_eth.as_str(),
        ]
        .iter()
        .any(|v| v.trim() == crate::limits::LIMIT_UNKNOWN)
    }
}

/// 신규 설치 기본 한도(메인넷 기준).
const DEFAULT_SINGLE_ETH: &str = "0.01";
const DEFAULT_DAILY_ETH: &str = "0.05";
const DEFAULT_SINGLE_USDC: &str = "5";
const DEFAULT_DAILY_USDC: &str = "20";
/// 0.2.0 이전 ETH 기본 한도 — 설정 파일이 없는 기존 지갑(`conservative()`)에 적용한다.
const LEGACY_SINGLE_ETH: &str = "0.05";
const LEGACY_DAILY_ETH: &str = "0.2";

/// 자율 결제 기본값. "0" 이면 비활성(항상 비밀번호 승인).
const DEFAULT_AUTO_APPROVE_USDC: &str = "0";
/// 세션 유휴 자동 잠금 시간(분). "0" 이면 유휴 잠금 비활성.
const DEFAULT_AUTO_LOCK_MINS: &str = "30";

/// `chain_id` 필드가 없는 구버전 설정 파일의 serde 기본값(테스트넷).
/// 기존 테스트넷 사용자가 업데이트 후 메인넷으로 전환되는 것을 막는다.
/// 신규 기본값(메인넷)은 `Settings::default()`, 읽기 판정은 `policy::chain_id_for` 가 담당한다.
fn default_chain_id() -> u64 {
    policy::BASE_SEPOLIA_ID
}

/// 사용자 설정(한도는 십진수 문자열).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) wallet_owner: Option<String>,
    pub(crate) single_usdc: String,
    pub(crate) daily_usdc: String,
    pub(crate) single_eth: String,
    pub(crate) daily_eth: String,
    /// 자율 결제 한도(USDC). "0" 이면 비활성(항상 비밀번호 승인).
    #[serde(default = "default_auto_approve_usdc")]
    pub(crate) auto_approve_usdc: String,
    /// 자율 결제 하루 한도(USDC). "0" 이면 자율 결제를 쓸 수 없다.
    #[serde(default = "default_auto_approve_usdc")]
    pub(crate) auto_daily_usdc: String,
    /// 체인별 한도 맵(키는 체인 ID 문자열, 예: "8453" / "84532").
    /// 최상위 `single_*` / `daily_*` / `auto_approve_usdc` 는 현재 `chain_id` 의 미러로 함께 유지한다.
    #[serde(default)]
    pub(crate) limits_by_chain: BTreeMap<String, ChainLimits>,
    /// 세션 자동 잠금 유휴 시간(분). "0" 이면 유휴 잠금 비활성.
    #[serde(default = "default_auto_lock_mins")]
    pub(crate) auto_lock_mins: String,
    /// 커스텀 RPC 엔드포인트. 빈 값이면 활성 체인의 공식 RPC 를 사용한다.
    /// 기본값을 빈 문자열로 두어 체인 전환 시 공식 RPC 를 자동으로 따르도록 한다.
    #[serde(default)]
    pub(crate) rpc_url: String,
    /// 창 포커스 상실 시 세션 즉시 잠금. 기본 꺼짐.
    #[serde(default)]
    pub(crate) lock_on_blur: bool,
    /// 자율 결제 사후 OS 알림. 기본 켜짐.
    #[serde(default = "default_true")]
    pub(crate) notify_auto: bool,
    /// 자율 결제 알림에서 금액 숨김(잠금 화면·화면 공유 노출 방지). 기본 꺼짐.
    #[serde(default)]
    pub(crate) notify_hide_amount: bool,
    /// 자율 결제를 신뢰 주소(비밀번호 승인 이력이 있는 주소)로 제한. 기본 켜짐.
    #[serde(default = "default_true")]
    pub(crate) auto_trusted_only: bool,
    /// 활성 체인 ID(Base Sepolia 84532 / Base 메인넷 8453). 필드 누락 시 안전을 위해 테스트넷.
    #[serde(default = "default_chain_id")]
    pub(crate) chain_id: u64,
    /// ERC-8004 온체인 에이전트 신원 조회(읽기 전용, 기존 RPC 사용). 기본 켜짐.
    /// 읽기 정본은 `policy::agent_lookup_for`.
    #[serde(default = "default_true")]
    pub(crate) agent_lookup: bool,

    // --- 앱 관리 필드 ---
    // 설정 폼에서 오지 않으므로 `set_settings` 는 디스크 값을 유지한다(`preserve_managed`).
    /// 로그인 시 자동 시작 희망값. `None` 은 미설정(첫 실행 시 OS 상태 채택).
    /// 패키지 업그레이드 시 LaunchAgent 제거와 사용자 의도를 구별하기 위해 별도 저장한다.
    #[serde(default)]
    pub(crate) autostart: Option<bool>,

    /// 시작 시 업데이트 자동 확인. 신규 설치는 프라이버시를 위해 기본 꺼짐(`Settings::default()`).
    /// 필드가 없는 구버전 파일의 serde 기본값은 기존 동작 유지를 위해 true.
    #[serde(default = "default_true")]
    pub(crate) auto_check_update: bool,

    /// 화면 언어 코드. `None` 이면 시스템 언어를 따른다(`set_lang` 이 별도 저장).
    #[serde(default)]
    pub(crate) lang: Option<String>,

    /// 홈 잔액 옆 보조 통화 코드(USD·KRW 등). `None` 이면 꺼짐(기본, 시세 요청 없음).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fiat: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_auto_approve_usdc() -> String {
    DEFAULT_AUTO_APPROVE_USDC.to_string()
}

fn default_auto_lock_mins() -> String {
    DEFAULT_AUTO_LOCK_MINS.to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            wallet_owner: None,
            single_usdc: DEFAULT_SINGLE_USDC.into(),
            daily_usdc: DEFAULT_DAILY_USDC.into(),
            single_eth: DEFAULT_SINGLE_ETH.into(),
            daily_eth: DEFAULT_DAILY_ETH.into(),
            auto_approve_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
            auto_daily_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
            limits_by_chain: BTreeMap::new(),
            auto_lock_mins: DEFAULT_AUTO_LOCK_MINS.into(),
            rpc_url: String::new(),
            lock_on_blur: false,
            notify_auto: true,
            notify_hide_amount: false,
            auto_trusted_only: true,
            // 신규 설치(지갑·설정 파일 없음) 기본 체인은 메인넷.
            // 구버전 파일은 `default_chain_id`, 설정 누락·손상 파일은 `conservative()` 가 테스트넷을 유지한다.
            chain_id: BASE_MAINNET.chain_id,
            agent_lookup: true,
            autostart: None,
            auto_check_update: false,
            lang: None,
            fiat: None,
        }
    }
}

impl Settings {
    /// 최상위 미러 필드에서 `ChainLimits` 를 읽어온다.
    pub(super) fn top_limits(&self) -> ChainLimits {
        ChainLimits {
            single_usdc: self.single_usdc.clone(),
            daily_usdc: self.daily_usdc.clone(),
            single_eth: self.single_eth.clone(),
            daily_eth: self.daily_eth.clone(),
            auto_approve_usdc: self.auto_approve_usdc.clone(),
            auto_daily_usdc: self.auto_daily_usdc.clone(),
        }
    }

    /// 최상위 미러 필드를 지정한 `ChainLimits` 로 동기화한다.
    pub(super) fn apply_top_limits(&mut self, limits: &ChainLimits) {
        self.single_usdc = limits.single_usdc.clone();
        self.daily_usdc = limits.daily_usdc.clone();
        self.single_eth = limits.single_eth.clone();
        self.daily_eth = limits.daily_eth.clone();
        self.auto_approve_usdc = limits.auto_approve_usdc.clone();
        self.auto_daily_usdc = limits.auto_daily_usdc.clone();
    }

    /// 지정 체인의 한도를 반환한다.
    /// `limits_by_chain` 에 항목이 있으면 그 값을 쓰고,
    /// 없으면 활성 체인일 때만 최상위 미러 필드를, 다른 체인은 안전한 기본 한도를 반환한다.
    pub(crate) fn limits_for(&self, chain_id: u64) -> ChainLimits {
        let norm = normalized_chain_id(chain_id);
        if let Some(found) = self.limits_by_chain.get(&norm.to_string()) {
            return found.clone();
        }
        if norm == normalized_chain_id(self.chain_id) {
            self.top_limits()
        } else {
            ChainLimits::default()
        }
    }

    /// 체인별 한도 맵과 최상위 미러 필드를 정규화한다.
    /// 구버전 파일(맵 없음)은 파일이 가리키던 체인에만 기존 한도를 귀속시키고,
    /// 나머지 체인은 안전한 기본 한도로 채워 테스트넷 무제한 설정이 메인넷으로 전파되지 않게 한다.
    pub(super) fn hydrated(mut self) -> Self {
        let active_key = normalized_chain_id(self.chain_id).to_string();
        if let Some(existing) = self.limits_by_chain.get(&active_key).cloned() {
            self.apply_top_limits(&existing);
        } else {
            self.limits_by_chain.insert(active_key, self.top_limits());
        }
        for id in SUPPORTED_CHAIN_IDS {
            self.limits_by_chain.entry(id.to_string()).or_default();
        }
        self
    }

    /// 전 체인의 한도 네 항목을 미확인(`LIMIT_UNKNOWN`)으로 표시해 결제 시 한도 검증을 차단한다.
    pub(super) fn with_limits_unknown(mut self) -> Self {
        let unknown = ChainLimits::unknown();
        self.apply_top_limits(&unknown);
        self.limits_by_chain.clear();
        for id in SUPPORTED_CHAIN_IDS {
            self.limits_by_chain.insert(id.to_string(), unknown.clone());
        }
        self
    }

    /// 기존 사용자·손상 파일용 보수적 폴백(테스트넷 및 구버전 ETH 한도 유지).
    pub(crate) fn conservative() -> Self {
        Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            single_eth: LEGACY_SINGLE_ETH.into(),
            daily_eth: LEGACY_DAILY_ETH.into(),
            ..Settings::default()
        }
    }
}
