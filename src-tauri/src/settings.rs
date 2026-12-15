// 사용자 설정 — 한도·자율 결제·RPC·잠금 동작. ~/.jigap/settings.json 영속화.

use crate::i18n::ts;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::chain::{active_chain, chain_by_id, BASE_MAINNET, BASE_SEPOLIA};
use crate::limits::{parse_eth_nonneg, parse_usdc_nonneg};
use crate::policy::{self, SettingsFile};
use crate::store::{jigap_dir, write_json};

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

/// 지갑 파일(wallet.enc 또는 wallet.json) 존재 여부. 신규 설치와 기존 사용자를 구분한다.
pub(crate) fn wallet_exists() -> bool {
    jigap_dir()
        .map(|d| policy::wallet_exists_in(&d))
        .unwrap_or(false)
}

fn settings_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("settings.json"))
}

/// settings.json 을 없음/못 읽음/본문 세 상태로 읽는다.
fn settings_file() -> SettingsFile {
    settings_path()
        .map(|p| SettingsFile::read(&p))
        .unwrap_or(SettingsFile::Unreadable)
}

/// 설정을 읽는다. 신규(없음)는 메인넷 기본값, 손상·읽기 실패는 보수적 폴백을 반환한다.
pub(crate) fn read_settings() -> Settings {
    settings_for_read(&settings_file(), wallet_exists())
}

/// `read_settings` 의 순수 판정 함수.
/// 체인·RPC·에이전트 조회 필드는 백엔드·MCP 와 동일한 `policy::*_for` 함수로 통일해
/// 부분 손상 파일에서도 화면 표시와 실제 실행 대상이 갈리지 않게 한다.
fn settings_for_read(file: &SettingsFile, wallet_exists: bool) -> Settings {
    let mut s = match file {
        SettingsFile::Missing if !wallet_exists => Settings::default(),
        SettingsFile::Missing => Settings::conservative(),
        // 읽기 실패 시 사용자가 낮춘 한도가 기본값으로 올라가지 않도록 미확인 처리.
        SettingsFile::Unreadable => Settings::conservative().with_limits_unknown(),
        SettingsFile::Text(text) => {
            serde_json::from_str(text).unwrap_or_else(|_| salvage_limits(text))
        }
    };
    s.chain_id = policy::chain_id_for(file, || wallet_exists);
    s.rpc_url = policy::rpc_url_for(file);
    s.agent_lookup = policy::agent_lookup_for(file);
    s
}

/// 전체 파싱에 실패한 JSON 에서 유효한 한도 문자열만 복구한다.
/// 복구하지 못한 한도 칸은 `LIMIT_UNKNOWN` 으로 남겨 한도가 기본값으로 완화되는 것을 막는다.
/// 자율 결제 한도는 안전을 위해 복구하지 않고 비활성("0")으로 둔다.
fn salvage_limits(text: &str) -> Settings {
    let mut s = Settings::conservative().with_limits_unknown();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return s;
    };
    for (key, slot) in [
        ("single_usdc", &mut s.single_usdc),
        ("daily_usdc", &mut s.daily_usdc),
        ("single_eth", &mut s.single_eth),
        ("daily_eth", &mut s.daily_eth),
    ] {
        if let Some(x) = v.get(key).and_then(|x| x.as_str()) {
            *slot = x.to_string();
        }
    }
    s
}

/// 덮어쓰기 전 설정을 읽는다. 파일이 있는데 읽거나 파싱하지 못하면 `None` 을 반환해
/// 자동 저장 경로(`autostart::reconcile` 등)가 손상된 파일 위에 기본값을 덮어쓰는 것을 막는다.
pub(crate) fn read_settings_for_update() -> Option<Settings> {
    settings_for_update(&settings_file(), wallet_exists())
}

/// `read_settings_for_update` 의 순수 판정 함수.
/// 파일이 없어도 지갑이 있으면 기존 사용자로 보고 테스트넷 보수 기본값을 반환한다.
fn settings_for_update(file: &SettingsFile, wallet_exists: bool) -> Option<Settings> {
    match file {
        SettingsFile::Missing if !wallet_exists => Some(Settings::default()),
        SettingsFile::Missing => Some(Settings::conservative()),
        SettingsFile::Unreadable => None,
        SettingsFile::Text(text) => serde_json::from_str(text).ok(),
    }
}

/// 설정을 입력 검증 없이 디스크에 저장한다(앱 관리 필드 단독 갱신용).
pub(crate) fn save_settings(settings: &Settings) -> Result<(), String> {
    write_json(settings_path()?, settings)
}

/// 활성 체인에 적용할 실제 RPC URL 을 반환한다(MCP 와 같은 `policy` 함수 사용).
pub(crate) fn effective_rpc() -> String {
    policy::pick_rpc(
        &policy::rpc_url_for(&settings_file()),
        false,
        active_chain().default_rpc,
    )
}

/// 에러·로그 문자열의 URL 을 `[RPC]` 로 마스킹한다.
pub(crate) use crate::policy::redact_urls;

/// 현재 설정을 반환한다.
#[tauri::command]
pub(crate) fn get_settings() -> Settings {
    read_settings()
}

/// 설정 파일이 존재하지만 읽거나 파싱할 수 없는 상태인지 반환한다(경고 배너 표시용).
/// `read_settings_for_update` 와 같은 판정 기준을 사용한다.
#[tauri::command]
pub(crate) fn settings_file_broken() -> bool {
    read_settings_for_update().is_none()
}

/// 시작 시 업데이트 자동 확인 토글(앱 관리 필드, 즉시 저장).
#[tauri::command]
pub(crate) fn set_auto_check_update(enabled: bool) -> Result<(), String> {
    let mut s = read_settings_for_update().ok_or(ts!(
        "설정 파일을 읽지 못해서 저장하지 않았어요",
        "Couldn't read the settings file, so nothing was saved."
    ))?;
    s.auto_check_update = enabled;
    save_settings(&s)
}

/// 화면 언어를 변경하고 즉시 저장한다. 저장 실패 시 메모리 언어도 변경하지 않는다.
#[tauri::command]
pub(crate) fn set_lang(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    let parsed = crate::i18n::parse(&lang);
    let mut s = read_settings_for_update().ok_or_else(|| {
        crate::i18n::ts!(
            ts!(
                "설정 파일을 읽지 못해서 저장하지 않았어요",
                "Couldn't read the settings file, so nothing was saved."
            ),
            "Couldn't read the settings file, so nothing was saved."
        )
        .to_string()
    })?;
    s.lang = Some(crate::i18n::code(parsed).to_string());
    save_settings(&s)?;
    crate::i18n::set(parsed);
    // 시작 시 생성된 트레이 메뉴를 새 언어로 갱신한다.
    crate::tray::retitle(&app);
    Ok(())
}

/// 현재 화면 언어 코드("ko"/"en")를 반환한다.
#[tauri::command]
pub(crate) fn get_lang() -> String {
    crate::i18n::code(crate::i18n::lang()).to_string()
}

/// 설정 값을 검증한 뒤 저장한다.
#[tauri::command]
pub(crate) fn set_settings(mut settings: Settings) -> Result<(), String> {
    // 체인을 먼저 검증하고, 요청에 포함된 체인의 USDC decimals 기준으로 한도를 검증한다.
    let dec = chain_by_id(settings.chain_id)
        .ok_or(ts!(
            "지원하지 않는 체인입니다",
            "That chain isn't supported"
        ))?
        .usdc_decimals;
    // 음수 입력을 거부해 U256 언더플로나 비정상 한도를 차단한다(0 은 무제한).
    parse_usdc_nonneg(&settings.single_usdc, dec).map_err(|_| {
        ts!(
            "단일 USDC 한도가 올바르지 않습니다 (음수 불가)",
            "The per-payment USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_usdc_nonneg(&settings.daily_usdc, dec).map_err(|_| {
        ts!(
            "일일 USDC 한도가 올바르지 않습니다 (음수 불가)",
            "The daily USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_eth_nonneg(&settings.single_eth).map_err(|_| {
        ts!(
            "단일 ETH 한도가 올바르지 않습니다 (음수 불가)",
            "The per-payment ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_eth_nonneg(&settings.daily_eth).map_err(|_| {
        ts!(
            "일일 ETH 한도가 올바르지 않습니다 (음수 불가)",
            "The daily ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_usdc_nonneg(&settings.auto_approve_usdc, dec).map_err(|_| {
        ts!(
            "자율 결제 한도가 올바르지 않습니다 (음수 불가)",
            "The autopay limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    settings.auto_lock_mins.trim().parse::<u64>().map_err(|_| {
        ts!(
            "자동 잠금(분)은 정수로 입력하세요",
            "Auto-lock minutes must be a whole number"
        )
        .to_string()
    })?;
    let rpc = settings.rpc_url.trim();
    if !(rpc.is_empty() || rpc.starts_with("http://") || rpc.starts_with("https://")) {
        return Err(ts!(
            "RPC 주소는 http(s):// 로 시작해야 합니다",
            "An RPC address has to start with http:// or https://"
        )
        .into());
    }
    // 프론트 폼에 없는 앱 관리 필드는 디스크 값을 보존한다.
    preserve_managed(&mut settings, &read_settings());
    save_settings(&settings)
}

/// 설정 화면에서 변경된 필드(`changed`)만 현재 디스크 값에 병합해 저장한다.
/// 다중 창 동시 편집 시 수정하지 않은 필드가 덮어쓰이는 것을 막기 위해 메인 스레드 커맨드에서 병합한다.
/// `chain_id` 를 바꾸지 않았는데 그사이 다른 창이 체인을 바꿨으면 저장을 거절하고,
/// 기존 파일이 손상돼 읽지 못하면 폼 전체로 덮어써 복구한다.
#[tauri::command]
pub(crate) fn save_settings_edit(
    form: Settings,
    changed: Vec<String>,
    base_chain_id: u64,
) -> Result<(), String> {
    let Some(cur) = read_settings_for_update() else {
        return set_settings(form);
    };
    let merged = merge_edit(&cur, &form, &changed, base_chain_id)?;
    set_settings(merged)
}

/// `save_settings_edit` 의 순수 병합 함수.
fn merge_edit(
    cur: &Settings,
    form: &Settings,
    changed: &[String],
    base_chain_id: u64,
) -> Result<Settings, String> {
    let changed_chain = changed.iter().any(|k| k == "chain_id");
    let changed_rpc = changed.iter().any(|k| k == "rpc_url");
    if !changed_chain && cur.chain_id != base_chain_id {
        return Err(ts!(
            "설정을 연 뒤 다른 창에서 네트워크가 바뀌었어요. 저장하지 않았습니다 — 설정을 닫았다 다시 열어 주세요.",
            "The network was changed in another window after you opened Settings. Nothing was saved — close and reopen Settings."
        )
        .into());
    }
    let bad = || ts!("설정을 합치지 못했어요", "Couldn't merge the settings").to_string();
    let mut out = serde_json::to_value(cur).map_err(|_| bad())?;
    let src = serde_json::to_value(form).map_err(|_| bad())?;
    let (Some(o), Some(f)) = (out.as_object_mut(), src.as_object()) else {
        return Err(bad());
    };
    for k in changed {
        // 알 수 없는 키는 무시한다.
        if o.contains_key(k) {
            if let Some(v) = f.get(k) {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    let mut merged: Settings = serde_json::from_value(out).map_err(|_| bad())?;
    // 체인이 실제로 바뀌면 커스텀 RPC 도 새 체인의 폼 값을 따라가도록 맞춰 체인 간 RPC 혼용을 막는다.
    if changed_chain && cur.chain_id != form.chain_id {
        merged.rpc_url = form.rpc_url.clone();
    }
    // 지원 종료된 체인 설정이면 Base Sepolia 로 정규화하고, 새 RPC 를 지정하지 않았으면 비운다.
    if chain_by_id(cur.chain_id).is_none() {
        if !changed_chain {
            merged.chain_id = BASE_SEPOLIA.chain_id;
        }
        if !changed_rpc {
            merged.rpc_url.clear();
        }
    }
    Ok(merged)
}

/// 앱 관리 필드(자동 시작·업데이트 확인·언어)를 `from` 에서 복사한다.
fn preserve_managed(settings: &mut Settings, from: &Settings) {
    settings.autostart = from.autostart;
    settings.auto_check_update = from.auto_check_update;
    settings.lang = from.lang.clone();
}

#[cfg(test)]
mod tests {
    use super::*;

    // 변경된 필드만 반영하고 미수정 필드와 알 수 없는 키를 안전하게 처리한다.
    #[test]
    fn edit_merge_keeps_untouched_fields() {
        let cur = Settings { auto_approve_usdc: "0".into(), ..Default::default() };
        let form = Settings { auto_approve_usdc: "3".into(), daily_usdc: "7".into(), ..Default::default() };
        let out = merge_edit(&cur, &form, &["daily_usdc".into()], cur.chain_id).unwrap();
        assert_eq!(out.daily_usdc, "7");
        assert_eq!(out.auto_approve_usdc, "0", "손대지 않은 칸이 옛 값으로 되돌아가면 안 된다");
        assert!(merge_edit(&cur, &form, &["nope".into()], cur.chain_id).is_ok());
    }

    // 체인을 바꾸지 않은 상태에서 체인 드리프트가 발생하면 거절한다.
    #[test]
    fn edit_merge_rejects_chain_drift() {
        let cur = Settings::default();
        let form = Settings::default();
        let other = cur.chain_id + 1;
        assert!(merge_edit(&cur, &form, &["daily_usdc".into()], other).is_err());
        let pick = Settings { chain_id: 84532, ..Default::default() };
        let out = merge_edit(&cur, &pick, &["chain_id".into()], other).unwrap();
        assert_eq!(out.chain_id, 84532);
    }

    // 지원 종료 체인(Arc) 설정의 마이그레이션과 다중 창 체인·RPC 병합 규칙을 검증한다.
    #[test]
    fn edit_merge_migrates_legacy_arc_safely() {
        let cur = Settings {
            chain_id: 5042,
            rpc_url: "https://arc-rpc.example".into(),
            daily_usdc: "20".into(),
            ..Default::default()
        };
        // 한도만 수정: Base Sepolia 폴백 및 구 RPC 제거.
        let form_limit = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: String::new(),
            daily_usdc: "10".into(),
            ..Default::default()
        };
        let out = merge_edit(&cur, &form_limit, &["daily_usdc".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert!(out.rpc_url.is_empty(), "옛 Arc RPC 가 살아남으면 안 된다");
        assert_eq!(out.daily_usdc, "10");

        // Base 메인넷만 선택(RPC 미편집): 구 RPC 제거.
        let form_mainnet = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: String::new(),
            ..Default::default()
        };
        let out = merge_edit(&cur, &form_mainnet, &["chain_id".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
        assert!(out.rpc_url.is_empty(), "Base 메인넷에 옛 Arc RPC 가 남으면 안 된다");

        // Base 메인넷 + 새 RPC 명시: 새 RPC 유지.
        let form_custom = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: "https://base-rpc.example".into(),
            ..Default::default()
        };
        let out = merge_edit(
            &cur,
            &form_custom,
            &["chain_id".into(), "rpc_url".into()],
            5042,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
        assert_eq!(out.rpc_url, "https://base-rpc.example");

        // 무변경 저장: Base Sepolia 폴백 및 구 RPC 제거.
        let out = merge_edit(&cur, &form_limit, &[], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert!(out.rpc_url.is_empty());

        // 다른 창이 먼저 체인을 변경한 상태에서 한도만 저장: 드리프트 거절.
        let moved = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: String::new(),
            ..Default::default()
        };
        assert!(merge_edit(&moved, &form_limit, &["daily_usdc".into()], 5042).is_err());

        // 다른 창이 Sepolia+RPC 저장 후 이 창이 메인넷+공식 RPC 로 체인 전환: Sepolia RPC 제거.
        let moved_sepolia = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: "https://base-sepolia-rpc.publicnode.com".into(),
            ..Default::default()
        };
        let out = merge_edit(&moved_sepolia, &form_mainnet, &["chain_id".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
        assert!(out.rpc_url.is_empty(), "다른 창의 Sepolia RPC 가 메인넷에 남으면 안 된다");

        // 다른 창이 메인넷+RPC 저장 후 이 창이 Sepolia+공식 RPC 로 체인 전환: 메인넷 RPC 제거.
        let moved_mainnet = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: "https://base-rpc.publicnode.com".into(),
            ..Default::default()
        };
        let out = merge_edit(
            &moved_mainnet,
            &form_limit,
            &["chain_id".into()],
            BASE_MAINNET.chain_id,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert!(out.rpc_url.is_empty(), "다른 창의 메인넷 RPC 가 Sepolia 에 남으면 안 된다");

        // 이미 같은 체인(Sepolia)인 경우 RPC 미편집 저장은 기존 같은 체인 RPC 유지.
        let out = merge_edit(&moved_sepolia, &form_limit, &["chain_id".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(out.rpc_url, "https://base-sepolia-rpc.publicnode.com");

        // 두 창이 같은 체인으로 전환할 때 먼저 저장된 같은 체인의 커스텀 RPC 유지.
        let form_sepolia_pn = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: "https://base-sepolia-rpc.publicnode.com".into(),
            ..Default::default()
        };
        let moved_sepolia_custom = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: "https://my-sepolia.example".into(),
            ..Default::default()
        };
        let out = merge_edit(
            &moved_sepolia_custom,
            &form_sepolia_pn,
            &["chain_id".into()],
            BASE_MAINNET.chain_id,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(out.rpc_url, "https://my-sepolia.example");

        // 실제 체인이 바뀔 때는 폼에 매핑된 새 체인의 RPC 를 적용한다.
        let out = merge_edit(
            &moved_mainnet,
            &form_sepolia_pn,
            &["chain_id".into()],
            BASE_MAINNET.chain_id,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(out.rpc_url, "https://base-sepolia-rpc.publicnode.com");
    }

    // ERC-8004 조회는 신규·구버전 파일 모두 기본 켜짐이며 명시적 false 는 보존한다.
    #[test]
    fn agent_lookup_defaults_on_for_new_and_old_files() {
        assert!(Settings::default().agent_lookup);
        assert!(Settings::conservative().agent_lookup);
        let old = r#"{"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05"}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(s.agent_lookup);
        let off = r#"{"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05",
          "agent_lookup":false}"#;
        let s: Settings = serde_json::from_str(off).unwrap();
        assert!(!s.agent_lookup);
    }

    // 신규 기본 설정값(메인넷, 기본 한도, 자율 결제·업데이트 확인 꺼짐)을 검증한다.
    #[test]
    fn default_settings_values() {
        let s = Settings::default();
        assert_eq!(s.single_usdc, "5");
        assert_eq!(s.daily_usdc, "20");
        assert_eq!(s.single_eth, "0.01");
        assert_eq!(s.daily_eth, "0.05");
        assert_eq!(s.auto_approve_usdc, "0");
        assert_eq!(s.auto_lock_mins, "30");
        assert!(s.rpc_url.is_empty());
        assert!(!s.lock_on_blur);
        assert_eq!(s.chain_id, BASE_MAINNET.chain_id);
        assert!(!s.auto_check_update);
    }

    // 부분 손상 파일에서 유효한 한도는 복구하고, 복구 불가 한도는 LIMIT_UNKNOWN 으로 둔다.
    #[test]
    fn broken_field_keeps_user_limits() {
        let f = SettingsFile::Text(
            r#"{"single_usdc":"0.5","daily_usdc":"1","single_eth":"0.001","daily_eth":"0.002",
               "auto_approve_usdc":"3","auto_lock_mins":42}"#
                .into(),
        );
        let s = settings_for_read(&f, true);
        assert_eq!(
            (s.single_usdc.as_str(), s.daily_usdc.as_str()),
            ("0.5", "1")
        );
        assert_eq!(
            (s.single_eth.as_str(), s.daily_eth.as_str()),
            ("0.001", "0.002")
        );
        assert_eq!(s.auto_approve_usdc, "0");
        // 파싱 불가·누락·읽기 실패 한도는 LIMIT_UNKNOWN, 설정 파일이 없는 기존 지갑은 유지.
        let junk = settings_for_read(&SettingsFile::Text("{ 깨짐".into()), true);
        assert_eq!(junk.daily_usdc, crate::limits::LIMIT_UNKNOWN);
        for broken in [
            r#"{"single_usdc":"0.5","daily_usdc":1,"single_eth":"0.001","daily_eth":"0.002"}"#,
            r#"{"single_usdc":"0.5","daily_usdc":null,"single_eth":"0.001","daily_eth":"0.002"}"#,
            r#"{"single_usdc":"0.5","single_eth":"0.001","daily_eth":"0.002"}"#,
        ] {
            let s = settings_for_read(&SettingsFile::Text(broken.into()), true);
            assert_eq!(s.daily_usdc, crate::limits::LIMIT_UNKNOWN, "{broken}");
            assert_eq!(s.single_usdc, "0.5", "{broken}");
        }
        let unreadable = settings_for_read(&SettingsFile::Unreadable, true);
        assert_eq!(unreadable.single_eth, crate::limits::LIMIT_UNKNOWN);
        assert_ne!(
            settings_for_read(&SettingsFile::Missing, true).daily_usdc,
            crate::limits::LIMIT_UNKNOWN
        );
    }

    // 신규 설치(메인넷)와 기존 지갑·손상 파일(테스트넷 보수 폴백)의 분기를 검증한다.
    #[test]
    fn read_fallbacks_split_new_vs_corrupt() {
        let text = |s: &str| SettingsFile::Text(s.to_string());
        // 파일 없음 + 지갑 없음 -> 메인넷 기본값.
        assert_eq!(
            settings_for_read(&SettingsFile::Missing, false).chain_id,
            BASE_MAINNET.chain_id
        );
        // 파일 없음 + 지갑 있음 -> 기존 사용자 테스트넷 및 구 ETH 한도 유지.
        let legacy = settings_for_read(&SettingsFile::Missing, true);
        assert_eq!(legacy.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(legacy.single_eth, "0.05");
        assert_eq!(legacy.daily_eth, "0.2");
        // 읽기 실패 -> 테스트넷 폴백.
        assert_eq!(
            settings_for_read(&SettingsFile::Unreadable, false).chain_id,
            BASE_SEPOLIA.chain_id
        );
        // 깨진 JSON -> 테스트넷 폴백 + 한도 미확인.
        let c = settings_for_read(&text("{ 이건 JSON 이 아니다"), true);
        assert_eq!(c.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(c.single_usdc, crate::limits::LIMIT_UNKNOWN);
        assert!(!c.auto_check_update);
        // 정상 JSON.
        let ok = settings_for_read(
            &text(
                r#"{"single_usdc":"7","daily_usdc":"30",
            "single_eth":"0.1","daily_eth":"0.5","chain_id":8453}"#,
            ),
            true,
        );
        assert_eq!(ok.chain_id, 8453);
        assert_eq!(ok.single_usdc, "7");
    }

    // 화면 표시 체인(`settings_for_read`)과 백엔드 체인(`policy::chain_id_for`)이 항상 일치한다.
    #[test]
    fn read_chain_matches_backend_selection() {
        let cases = [
            "{ 이건 JSON 이 아니다",
            "",
            r#"{"chain_id":8453}"#,
            r#"{"single_usdc":5,"chain_id":8453}"#,
            r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":5042002}"#,
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#,
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5","chain_id":1}"#,
        ];
        for text in cases {
            let file = SettingsFile::Text(text.to_string());
            let backend = policy::chain_id_for(&file, || unreachable!());
            let front = settings_for_read(&file, true).chain_id;
            assert_eq!(front, backend, "갈렸다: {text}");
        }
        let f = settings_for_read(&SettingsFile::Text(r#"{"chain_id":8453}"#.into()), true);
        assert_eq!(f.chain_id, BASE_MAINNET.chain_id);
        assert_eq!(f.single_usdc, crate::limits::LIMIT_UNKNOWN);
        for wallet in [false, true] {
            assert_eq!(
                settings_for_read(&SettingsFile::Missing, wallet).chain_id,
                policy::chain_id_for(&SettingsFile::Missing, || wallet)
            );
        }
    }

    // 화면 표시 RPC(`settings_for_read`)와 백엔드 RPC(`policy::rpc_url_for`)가 항상 일치한다.
    #[test]
    fn read_rpc_matches_backend_selection() {
        let cases = [
            "{ 이건 JSON 이 아니다",
            "",
            r#"{"rpc_url":"https://x.invalid"}"#,
            r#"{"single_usdc":5,"rpc_url":"https://x.invalid"}"#,
            r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#,
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#,
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5","rpc_url":" https://y.invalid "}"#,
            r#"{"chain_id":84532,"chain_id":8453,"rpc_url":"https://x.invalid"}"#,
        ];
        for text in cases {
            let file = SettingsFile::Text(text.to_string());
            let backend = policy::rpc_url_for(&file);
            let front = settings_for_read(&file, true).rpc_url;
            assert_eq!(front, backend, "갈렸다: {text}");
        }
        let f = settings_for_read(
            &SettingsFile::Text(
                r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#.into(),
            ),
            true,
        );
        assert_eq!(f.rpc_url, "http://127.0.0.1:8545");
        assert_eq!(f.chain_id, BASE_MAINNET.chain_id);
        assert_eq!(f.single_usdc, crate::limits::LIMIT_UNKNOWN);
        assert_eq!(f.daily_usdc, "20");
        assert!(settings_for_read(&SettingsFile::Missing, true)
            .rpc_url
            .is_empty());
        assert!(settings_for_read(&SettingsFile::Unreadable, true)
            .rpc_url
            .is_empty());
    }

    // 구버전 settings.json 이 누락된 필드의 serde 기본값으로 무손실 로드된다.
    #[test]
    fn old_settings_without_auto_fields_loads() {
        let old = r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(s.single_usdc, "7");
        assert_eq!(s.daily_usdc, "30");
        assert_eq!(s.auto_approve_usdc, "0");
        assert_eq!(s.auto_lock_mins, "30");
        assert!(s.rpc_url.is_empty());
        assert!(!s.lock_on_blur);
        assert!(s.notify_auto);
        assert!(!s.notify_hide_amount);
        assert!(s.auto_trusted_only);
        assert_eq!(s.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(s.autostart, None);
        assert!(s.auto_check_update);
    }

    // 손상되거나 읽기 불가한 설정 파일은 `settings_for_update` 가 None 을 반환해 덮어쓰기를 막는다.
    #[test]
    fn corrupt_settings_are_never_overwritten() {
        let text = |s: &str| SettingsFile::Text(s.to_string());
        assert_eq!(
            settings_for_update(&SettingsFile::Missing, false)
                .expect("신규인데 None")
                .chain_id,
            BASE_MAINNET.chain_id
        );
        assert_eq!(
            settings_for_update(&SettingsFile::Missing, true)
                .expect("레거시인데 None")
                .chain_id,
            BASE_SEPOLIA.chain_id
        );
        assert!(settings_for_update(&SettingsFile::Unreadable, false).is_none());

        let ok = settings_for_update(
            &text(
                r#"{"single_usdc":"7","daily_usdc":"30",
            "single_eth":"0.1","daily_eth":"0.5","chain_id":8453}"#,
            ),
            true,
        );
        assert_eq!(ok.expect("정상 JSON 인데 None").chain_id, 8453);

        assert!(settings_for_update(&text("{ 이건 JSON 이 아니다"), true).is_none());
        assert!(settings_for_update(&text(r#"{"single_usdc": 5}"#), true).is_none());
        assert!(settings_for_update(&text(""), true).is_none());
        assert!(settings_for_update(
            &text(r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"https://example.invalid"}"#),
            true
        )
        .is_none());
    }

    // 폼 저장 시 앱 관리 필드(`autostart`, `auto_check_update`)가 기본값으로 덮이지 않는다.
    #[test]
    fn form_save_does_not_wipe_app_managed_fields() {
        let on_disk = Settings {
            autostart: Some(true),
            auto_check_update: false,
            ..Default::default()
        };
        let mut from_form = Settings {
            single_usdc: "9".into(),
            ..Default::default()
        };
        assert_eq!(from_form.autostart, None);

        preserve_managed(&mut from_form, &on_disk);

        assert_eq!(from_form.autostart, Some(true));
        assert!(!from_form.auto_check_update);
        assert_eq!(from_form.single_usdc, "9");
    }

    // 음수 한도는 저장을 거부한다.
    #[test]
    fn set_settings_rejects_negative_limits() {
        let neg_single = Settings {
            single_usdc: "-1".into(),
            ..Default::default()
        };
        assert!(set_settings(neg_single).is_err());

        let neg_auto = Settings {
            auto_approve_usdc: "-0.01".into(),
            ..Default::default()
        };
        assert!(set_settings(neg_auto).is_err());

        let neg_eth = Settings {
            daily_eth: "-0.2".into(),
            ..Default::default()
        };
        assert!(set_settings(neg_eth).is_err());
    }

    // 미지원 체인 ID 저장을 거부한다(실제 설정 파일을 건드리지 않도록 거부 경로만 검증).
    #[test]
    fn set_settings_rejects_unknown_chain() {
        for unsupported in [1, 5042, 5_042_002] {
            let bad = Settings {
                chain_id: unsupported,
                ..Default::default()
            };
            let err = set_settings(bad).unwrap_err();
            assert!(
                err.contains("지원하지 않는 체인") || err.contains("not supported") || err.contains("isn't supported"),
                "체인 {unsupported} 검증 메시지가 아님: {err}"
            );
        }
    }
}
