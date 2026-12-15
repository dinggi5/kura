// 사용자 설정 — 한도·자율 결제·RPC·잠금 스키마와 기본값 정의 및 모듈 재노출.

mod commands;
mod storage;
#[cfg(test)]
mod tests;

pub(crate) use crate::policy::redact_urls;
pub(crate) use commands::*;
pub(crate) use storage::{
    effective_rpc, read_settings, read_settings_for_update, save_settings, wallet_exists,
};

use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
use crate::policy;
use serde::{Deserialize, Serialize};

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
    pub(crate) single_usdc: String,
    pub(crate) daily_usdc: String,
    pub(crate) single_eth: String,
    pub(crate) daily_eth: String,
    /// 자율 결제 한도(USDC). "0" 이면 비활성(항상 비밀번호 승인).
    #[serde(default = "default_auto_approve_usdc")]
    pub(crate) auto_approve_usdc: String,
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
            single_usdc: DEFAULT_SINGLE_USDC.into(),
            daily_usdc: DEFAULT_DAILY_USDC.into(),
            single_eth: DEFAULT_SINGLE_ETH.into(),
            daily_eth: DEFAULT_DAILY_ETH.into(),
            auto_approve_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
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
        }
    }
}

impl Settings {
    /// 한도 네 항목을 미확인(`LIMIT_UNKNOWN`)으로 표시해 결제 시 한도 검증을 차단한다.
    fn with_limits_unknown(mut self) -> Self {
        for slot in [
            &mut self.single_usdc,
            &mut self.daily_usdc,
            &mut self.single_eth,
            &mut self.daily_eth,
        ] {
            *slot = crate::limits::LIMIT_UNKNOWN.into();
        }
        self
    }

    /// 기존 사용자·손상 파일용 보수적 폴백(테스트넷 및 구버전 ETH 한도 유지).
    fn conservative() -> Self {
        Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            single_eth: LEGACY_SINGLE_ETH.into(),
            daily_eth: LEGACY_DAILY_ETH.into(),
            ..Settings::default()
        }
    }
}
