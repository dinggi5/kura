// 설정 파일(~/.jigap/settings.json) 읽기·복구·저장 및 유효 RPC 조회.

use super::owner::pending_auto_resets;
use super::{normalized_chain_id, ChainLimits, Settings, SUPPORTED_CHAIN_IDS};
use crate::chain::ChainConfig;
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
    let chain_id = policy::chain_id_for(file, || wallet_exists);
    let mut s = match file {
        SettingsFile::Missing if !wallet_exists => Settings::default().hydrated(),
        SettingsFile::Missing => Settings::conservative().hydrated(),
        // 읽기 실패 시 사용자가 낮춘 한도가 기본값으로 올라가지 않도록 전 체인 미확인 처리.
        SettingsFile::Unreadable => Settings::conservative().with_limits_unknown(),
        SettingsFile::Text(text) => match serde_json::from_str::<Settings>(text) {
            Ok(mut parsed) => {
                parsed.chain_id = chain_id;
                parsed.hydrated()
            }
            Err(_) => salvage_limits(text, chain_id),
        },
    };
    s.chain_id = chain_id;
    s.rpc_url = policy::rpc_url_for(file);
    s.agent_lookup = policy::agent_lookup_for(file);
    s
}

/// JSON 객체에서 유효한 한도 문자열 네 칸만 `ChainLimits` 로 복구한다(자율 한도는 "0" 유지).
fn salvage_chain_obj(obj: &serde_json::Map<String, serde_json::Value>) -> ChainLimits {
    let mut out = ChainLimits::unknown();
    for (key, slot) in [
        ("single_usdc", &mut out.single_usdc),
        ("daily_usdc", &mut out.daily_usdc),
        ("single_eth", &mut out.single_eth),
        ("daily_eth", &mut out.daily_eth),
    ] {
        if let Some(x) = obj.get(key).and_then(|x| x.as_str()) {
            *slot = x.to_string();
        }
    }
    out
}

/// 전체 파싱에 실패한 JSON 에서 유효한 한도 문자열만 체인별로 복구한다.
/// 복구하지 못한 체인·한도 칸은 `LIMIT_UNKNOWN` 으로 남겨 한도가 기본값으로 완화되는 것을 막는다.
/// 자율 결제 한도는 안전을 위해 복구하지 않고 비활성("0")으로 둔다.
fn salvage_limits(text: &str, chain_id: u64) -> Settings {
    let mut s = Settings::conservative().with_limits_unknown();
    let Ok(serde_json::Value::Object(root)) = serde_json::from_str::<serde_json::Value>(text)
    else {
        return s;
    };
    let active_key = normalized_chain_id(chain_id).to_string();
    match root.get("limits_by_chain") {
        None => {
            // 구버전 평면 구조: 파일의 활성 체인만 최상위 한도에서 복구하고 나머지 체인은 미확인 유지.
            s.limits_by_chain
                .insert(active_key.clone(), salvage_chain_obj(&root));
        }
        Some(serde_json::Value::Object(map)) => {
            for id in SUPPORTED_CHAIN_IDS {
                let key = id.to_string();
                if let Some(obj) = map.get(&key).and_then(|x| x.as_object()) {
                    s.limits_by_chain.insert(key, salvage_chain_obj(obj));
                }
            }
            if !map.contains_key(&active_key) {
                s.limits_by_chain
                    .insert(active_key.clone(), salvage_chain_obj(&root));
            }
        }
        // `limits_by_chain` 자체가 깨진 타입이면 모든 체인을 미확인(차단)으로 둔다.
        Some(_) => return s,
    }
    if let Some(active) = s.limits_by_chain.get(&active_key).cloned() {
        s.apply_top_limits(&active);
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
    let dir = jigap_dir()?;
    let path = dir.join("settings.json");
    if !pending_auto_resets().contains(&dir) {
        return write_json(path, settings);
    }
    // 언어 등 앱 관리 필드만 저장해도 이전 자율 결제 한도가 되살아나지 않게 한다.
    let mut safe = settings.clone();
    safe.reset_auto();
    write_json(path, &safe)?;
    pending_auto_resets().remove(&dir);
    Ok(())
}

/// 활성 체인에 적용할 실제 RPC URL 을 반환한다(MCP 와 같은 `policy` 함수 사용).
pub(crate) fn effective_rpc(chain: ChainConfig) -> Result<String, String> {
    let settings = crate::seal::gate::checked_settings()?;
    if settings.chain_id != chain.chain_id {
        return Err(crate::seal::STALE.into());
    }
    Ok(policy::pick_rpc(
        settings.rpc_url.trim(),
        false,
        chain.default_rpc,
    ))
}
