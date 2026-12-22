// 데이터 디렉터리(`~/.kura`, 기존 `~/.jigap` 호환)·settings.json(체인·RPC·조회 스위치)·계정 정규화 규칙.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// --- 체인 ID ---

/// Base Sepolia (테스트넷). 기존 파일명 호환을 위해 데이터 파일에 접미사를 생략한다.
pub const BASE_SEPOLIA_ID: u64 = 84_532;
/// Base 메인넷 (실제 자금). 신규 설치의 기본 체인(선택 규칙은 `chain_id_for` 참조).
pub const BASE_MAINNET_ID: u64 = 8453;
/// 지원하는 체인 ID 목록. 체인을 추가하면 양쪽 크레이트의 ChainConfig 탐색과 함께 갱신한다.
pub const SUPPORTED_CHAIN_IDS: [u64; 2] = [BASE_SEPOLIA_ID, BASE_MAINNET_ID];

/// 지원이 종료된 Arc 체인 ID인지 판별한다(Base 안전 폴백 안내용).
pub fn is_legacy_arc_chain(chain_id: u64) -> bool {
    matches!(chain_id, 5042 | 5_042_002)
}

// --- 데이터 디렉터리 ---

/// 신규 설치 기본 데이터 디렉터리 이름. GUI와 MCP가 같은 경로를 보도록 단일 상수로 유지한다.
pub const DATA_DIR_NAME: &str = ".kura";
/// 구버전 데이터 디렉터리 이름(기존 사용자 무중단 호환용).
pub const LEGACY_DIR_NAME: &str = ".jigap";

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirState {
    Absent,
    EmptyOrOther,
    HasWallet,
}

/// 심볼릭 링크를 따라가지 않고 경로 항목 존재 여부를 판별한다.
/// 권한 오류 등 `NotFound`/`NotADirectory` 외의 오류는 보수적으로 존재로 취급한다.
pub fn path_present(path: &Path) -> bool {
    !matches!(
        std::fs::symlink_metadata(path),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            )
    )
}

fn dir_state(dir: &Path) -> DirState {
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => {
            if path_present(&dir.join("wallet.enc")) || path_present(&dir.join("wallet.json")) {
                DirState::HasWallet
            } else {
                DirState::EmptyOrOther
            }
        }
        Ok(_) => DirState::Absent,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            DirState::Absent
        }
        // 권한 오류 등으로 확인하지 못하면 지갑 유실 방지를 위해 보수적으로 존재로 취급한다.
        Err(_) => DirState::HasWallet,
    }
}

/// 홈 경로 아래 활성 데이터 디렉터리를 결정한다.
/// 1) `~/.kura`에 지갑 파일이 있으면 `~/.kura`
/// 2) `~/.jigap`에 지갑 파일이 있으면 기존 사용자 보호를 위해 `~/.jigap`
/// 3) 지갑 생성 전이라도 이미 생성된 `~/.kura`가 있으면 `~/.kura`
/// 4) 그 외 기존 `~/.jigap` 폴더가 있으면 `~/.jigap`, 신규 설치는 `~/.kura`
pub fn data_dir_in(home: &Path) -> PathBuf {
    let kura = home.join(DATA_DIR_NAME);
    let legacy = home.join(LEGACY_DIR_NAME);
    match (dir_state(&kura), dir_state(&legacy)) {
        (DirState::HasWallet, _) => kura,
        (_, DirState::HasWallet) => legacy,
        (DirState::EmptyOrOther, _) => kura,
        (_, DirState::EmptyOrOther) => legacy,
        (DirState::Absent, DirState::Absent) => kura,
    }
}

/// UI·안내 문구에 표시할 짧은 데이터 폴더 경로(`~/.kura` 또는 `~/.jigap`).
pub fn data_dir_label(dir: &Path) -> &'static str {
    match dir.file_name().and_then(|n| n.to_str()) {
        Some(LEGACY_DIR_NAME) => "~/.jigap",
        _ => "~/.kura",
    }
}

// --- 지갑 유무 ---

/// 암호화본(wallet.enc) 또는 평문(wallet.json) 지갑 파일 존재 여부.
/// settings.json이 없을 때 신규 설치와 기존 사용자를 가르는 기준이며, 권한 오류·깨진 심볼릭 링크도 보수적으로 존재로 본다.
pub fn wallet_exists_in(dir: &Path) -> bool {
    path_present(&dir.join("wallet.enc")) || path_present(&dir.join("wallet.json"))
}

// --- settings.json: 체인 ---

/// settings.json 읽기 결과. 신규 기본이 메인넷이므로 없음(Missing)과 읽기 실패(Unreadable)를 구분한다.
#[derive(Debug, PartialEq)]
pub enum SettingsFile {
    /// 파일이 없음.
    Missing,
    /// 파일이 있으나 읽지 못함(권한 등). 손상된 파일과 동일하게 보수적으로 처리한다.
    Unreadable,
    /// 파일 본문(유효성은 호출자가 파싱 시 판정).
    Text(String),
}

impl SettingsFile {
    /// `NotFound`만 Missing, 그 외 IO 실패는 Unreadable로 분류한다.
    pub fn read(path: &Path) -> SettingsFile {
        match std::fs::read_to_string(path) {
            Ok(text) => SettingsFile::Text(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SettingsFile::Missing,
            Err(_) => SettingsFile::Unreadable,
        }
    }
}

/// 다른 필드를 무시하고 `chain_id`만 읽는 뷰. 다른 필드가 손상되어도 송금 경로와 UI가 같은 체인을 보도록 한다.
#[derive(Deserialize)]
struct ChainSel {
    chain_id: u64,
}

/// settings.json 본문에서 `chain_id`를 읽는다(파싱 실패·누락 시 테스트넷).
/// 미지원 ID를 정규화하지 않고 그대로 반환해 UI가 폴백 안내를 표시할 수 있게 한다.
pub fn chain_id_in(text: &str) -> u64 {
    serde_json::from_str::<ChainSel>(text)
        .map(|c| c.chain_id)
        .unwrap_or(BASE_SEPOLIA_ID)
}

/// 사용자가 선택한 체인 ID를 결정한다.
/// - Missing + 지갑 없음 → 메인넷(신규 기본), Missing + 지갑 있음 → 테스트넷(기존 설치 보호)
/// - Unreadable → 테스트넷(보수적), Text → `chain_id_in`
///
/// `wallet_exists`는 파일이 없을 때만 호출된다.
pub fn chain_id_for(file: &SettingsFile, wallet_exists: impl FnOnce() -> bool) -> u64 {
    match file {
        SettingsFile::Missing if wallet_exists() => BASE_SEPOLIA_ID,
        SettingsFile::Missing => BASE_MAINNET_ID,
        SettingsFile::Unreadable => BASE_SEPOLIA_ID,
        SettingsFile::Text(text) => chain_id_in(text),
    }
}

// --- settings.json: RPC ---

/// settings.json 본문에서 사용자 지정 RPC를 읽는다(앞뒤 공백 제거, 없거나 오류 시 빈 값 = 공식 RPC).
/// `chain_id`가 미지원·손상(중복 키·타입 불일치·null)이면 지정 RPC도 버린다.
/// 체인이 Sepolia로 폴백된 상태에서 메인넷 RPC가 남으면 잘못된 체인으로 서명·송금될 수 있기 때문이다.
/// `chain_id`가 없는 구버전 파일은 Sepolia 기준이므로 유지한다.
pub fn rpc_url_in(text: &str) -> String {
    let Ok(sel) = serde_json::from_str::<RpcSel>(text) else {
        return String::new();
    };
    let chain_known = match sel.chain_id {
        None => true, // 구버전 파일(Sepolia 기본)
        Some(id) => SUPPORTED_CHAIN_IDS.contains(&id),
    };
    if chain_known {
        sel.rpc_url.trim().to_string()
    } else {
        String::new()
    }
}

/// `rpc_url_in`용 뷰. 다른 필드는 무시하되 `chain_id`·`rpc_url`은 중복 키와 타입 불일치를 거부한다.
/// `chain_id` 누락은 허용하지만 명시적 `null`은 `present_u64`로 거부한다.
#[derive(Deserialize)]
struct RpcSel {
    #[serde(default, deserialize_with = "present_u64")]
    chain_id: Option<u64>,
    #[serde(default)]
    rpc_url: String,
}

/// 필드가 존재하면 u64여야 한다(null·문자열·실수 거부). 누락 시에만 None.
fn present_u64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(d).map(Some)
}

/// settings.json에서 사용자 지정 RPC를 읽는다. 없거나 못 읽으면 빈 값(공식 RPC).
pub fn rpc_url_for(file: &SettingsFile) -> String {
    match file {
        SettingsFile::Missing | SettingsFile::Unreadable => String::new(),
        SettingsFile::Text(text) => rpc_url_in(text),
    }
}

/// 지정 RPC와 활성 체인의 공식 RPC 중 사용할 엔드포인트를 고른다.
/// `forced_other_chain`(예: `KURA_CHAIN_ID`가 settings와 다른 체인을 강제)이면
/// settings의 커스텀 RPC는 다른 체인의 엔드포인트이므로 버리고 공식 RPC를 사용한다.
pub fn pick_rpc(custom: &str, forced_other_chain: bool, default_rpc: &str) -> String {
    if custom.is_empty() || forced_other_chain {
        default_rpc.to_string()
    } else {
        custom.to_string()
    }
}

// --- settings.json: ERC-8004 조회 ---

/// `agent_lookup`만 읽는 뷰. 기존 RPC 연결로 읽기 호출만 추가하므로 기본값은 켜짐이다.
#[derive(Deserialize)]
struct LookupSel {
    #[serde(default = "yes")]
    agent_lookup: bool,
}

fn yes() -> bool {
    true
}

/// settings.json 본문에서 ERC-8004 조회 활성화 여부를 읽는다. 누락·파싱 실패 시 켜짐.
pub fn agent_lookup_in(text: &str) -> bool {
    serde_json::from_str::<LookupSel>(text)
        .map(|s| s.agent_lookup)
        .unwrap_or(true)
}

/// 파일에서 ERC-8004 조회 활성화 여부를 읽는다. 없거나 못 읽으면 켜짐(GUI와 MCP 공통 판정).
pub fn agent_lookup_for(file: &SettingsFile) -> bool {
    match file {
        SettingsFile::Missing | SettingsFile::Unreadable => true,
        SettingsFile::Text(text) => agent_lookup_in(text),
    }
}

// --- 데이터 파일 이름 ---

/// 체인별 데이터 파일 이름을 반환한다.
/// 기존 파일명 호환을 위해 Base Sepolia는 접미사를 생략하고, 그 외 체인은 `-{chain_id}`를 붙인다.
/// 호출자는 정규화된 지원 `chain_id`를 넘겨야 하며, 미지원 ID가 넘어오면 한도·신뢰 목록 파일이 분리된다.
pub fn chain_file_name(chain_id: u64, stem: &str) -> String {
    if chain_id == BASE_SEPOLIA_ID {
        format!("{stem}.json")
    } else {
        format!("{stem}-{chain_id}.json")
    }
}

/// 계정별 데이터 파일 이름을 반환한다. 계정 0은 기존 이름 그대로, 그 외는 `-a{n}` 접미를 붙인다.
pub fn account_file_name(chain_base: &str, index: u32) -> String {
    match index {
        0 => chain_base.to_string(),
        n => format!("{}-a{n}.json", chain_base.trim_end_matches(".json")),
    }
}

// --- 계정 ---

/// HD 파생 경로(`m/44'/60'/0'/0/n`) 기준 계정 항목(공개 정보).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Account {
    /// 파생 인덱스(0은 최초 생성 계정).
    pub index: u32,
    pub address: String,
    #[serde(default)]
    pub label: String,
}

/// 계정 목록을 인덱스 순으로 정규화하고 중복 인덱스를 제거한다.
/// 하위 호환을 위해 계정 0은 항상 포함하며 주소는 `address` 필드를 정본으로 삼는다(라벨만 목록 값 유지).
pub fn normalize_accounts(address: &str, listed: &[Account]) -> Vec<Account> {
    let mut list: Vec<Account> = listed.iter().filter(|a| a.index != 0).cloned().collect();
    let zero_label = listed
        .iter()
        .find(|a| a.index == 0)
        .map(|a| a.label.clone())
        .unwrap_or_default();
    list.push(Account {
        index: 0,
        address: address.to_string(),
        label: zero_label,
    });
    list.sort_by_key(|a| a.index);
    list.dedup_by_key(|a| a.index);
    list
}

/// 활성 계정을 반환한다. `active`가 목록에 없으면 계정 0으로 폴백한다.
pub fn pick_active(list: &[Account], active: u32) -> Account {
    list.iter()
        .find(|a| a.index == active)
        .or_else(|| list.iter().find(|a| a.index == 0))
        .or_else(|| list.first())
        .cloned()
        .expect("normalize_accounts 는 계정 0 을 항상 넣는다")
}
