// 설정 파일(~/.jigap/settings.json) 읽기·복구·저장 및 유효 RPC 조회.

use super::Settings;
use crate::chain::active_chain;
use crate::policy::{self, SettingsFile};
use crate::store::{jigap_dir, write_json};
use std::path::PathBuf;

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
pub(super) fn settings_for_read(file: &SettingsFile, wallet_exists: bool) -> Settings {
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
pub(super) fn settings_for_update(file: &SettingsFile, wallet_exists: bool) -> Option<Settings> {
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
