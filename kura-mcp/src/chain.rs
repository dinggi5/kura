// MCP 측 EVM 체인 설정(잔액 조회·x402 검증·익스플로러 링크).
// 활성 체인 판정과 파일 이름 규칙은 GUI와 `kura-shared` 크레이트를 공유한다.

use alloy::primitives::{address, Address};

use crate::policy;

/// EVM 체인별 MCP 설정.
#[derive(Clone, Copy)]
pub struct ChainConfig {
    /// EIP-155 체인 ID(settings.json 매칭 및 데이터 파일 접미사 기준).
    pub chain_id: u64,
    /// 사용자 지정 RPC가 비어 있을 때 사용하는 기본 공개 RPC.
    pub default_rpc: &'static str,
    /// 체인의 Circle USDC 컨트랙트 주소.
    pub usdc_address: Address,
    /// USDC 소수 자릿수.
    pub usdc_decimals: u8,
    /// USDC(FiatToken)의 EIP-712 도메인 이름·버전(src-tauri/src/chain.rs와 일치 유지).
    /// x402 서버가 요구한 `extra` 서명 도메인 대조에 사용한다.
    pub usdc_eip712_name: &'static str,
    pub usdc_eip712_version: &'static str,
    /// x402 네트워크 표기(V1 단축명 및 V2 CAIP-2).
    pub x402_network_v1: &'static str,
    pub x402_network_caip2: &'static str,
    /// 익스플로러 트랜잭션 URL 접두사.
    pub explorer_tx_prefix: &'static str,
    /// ERC-8004 IdentityRegistry 주소(`None`이면 이 체인에서 신원 조회 비활성).
    pub erc8004_identity: Option<Address>,
    /// ERC-8004 ReputationRegistry 주소(`None`이면 피드백 수 0으로 처리).
    pub erc8004_reputation: Option<Address>,
}

/// Base Sepolia(테스트넷). 기존 파일명 호환을 위해 데이터 파일에 접미사를 생략한다.
pub const BASE_SEPOLIA: ChainConfig = ChainConfig {
    chain_id: policy::BASE_SEPOLIA_ID,
    default_rpc: "https://sepolia.base.org",
    usdc_address: address!("0x036CbD53842c5426634e7929541eC2318f3dCF7e"),
    usdc_decimals: 6,
    usdc_eip712_name: "USDC",
    usdc_eip712_version: "2",
    x402_network_v1: "base-sepolia",
    x402_network_caip2: "eip155:84532",
    explorer_tx_prefix: "https://sepolia.basescan.org/tx/",
    erc8004_identity: Some(address!("0x8004A818BFB912233c491871b3d84c89A494BD9e")),
    erc8004_reputation: Some(address!("0x8004B663056A597Dffe9eCcC1965A193B7388713")),
};

/// Base 메인넷(실제 자금).
pub const BASE_MAINNET: ChainConfig = ChainConfig {
    chain_id: policy::BASE_MAINNET_ID,
    default_rpc: "https://mainnet.base.org",
    usdc_address: address!("0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
    usdc_decimals: 6,
    usdc_eip712_name: "USD Coin",
    usdc_eip712_version: "2",
    x402_network_v1: "base",
    x402_network_caip2: "eip155:8453",
    explorer_tx_prefix: "https://basescan.org/tx/",
    erc8004_identity: Some(address!("0x8004A169FB4a3325136EB29fA0ceB6D2e539a432")),
    erc8004_reputation: Some(address!("0x8004BAa17C55a88189AE136b182e5fdA19dE9b63")),
};

fn chain_for(id: u64) -> ChainConfig {
    match id {
        id if id == BASE_MAINNET.chain_id => BASE_MAINNET,
        _ => BASE_SEPOLIA,
    }
}

/// settings.json의 원시 `chain_id`에서 활성 체인과 Arc 안전 폴백 여부를 계산한다.
fn chain_state_for_raw(raw_id: u64) -> (ChainConfig, bool) {
    (chain_for(raw_id), policy::is_legacy_arc_chain(raw_id))
}

/// `KURA_CHAIN_ID` 환경변수로 강제된 체인 ID를 반환한다.
/// 오타·미지원 값이 조용히 다른 체인(메인넷 등)으로 폴백되지 않도록 잘못된 값이면 즉시 종료한다.
fn env_chain_id() -> Option<u64> {
    if let Some(v) = std::env::var("KURA_CHAIN_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        let id = v.parse::<u64>().unwrap_or_else(|_| {
            eprintln!("KURA_CHAIN_ID is not an integer: {v:?}");
            std::process::exit(1);
        });
        if !policy::SUPPORTED_CHAIN_IDS.contains(&id) {
            if policy::is_legacy_arc_chain(id) {
                eprintln!(
                    "KURA_CHAIN_ID={id} (Arc) is no longer supported; Kura supports Base only ({} / {}).",
                    BASE_SEPOLIA.chain_id, BASE_MAINNET.chain_id
                );
            } else {
                eprintln!(
                    "KURA_CHAIN_ID={id} is not a supported chain (supported: {} / {}).",
                    BASE_SEPOLIA.chain_id, BASE_MAINNET.chain_id
                );
            }
            std::process::exit(1);
        }
        return Some(id);
    }
    None
}

/// 지정 디렉터리의 settings.json이 지정한 체인 ID를 읽는다(환경변수 무시).
fn settings_chain_id_in(dir: &std::path::Path) -> u64 {
    // 단위 테스트는 로컬 ~/.kura/settings.json에 의존하지 않도록 Base Sepolia로 고정한다.
    #[cfg(test)]
    {
        let _ = dir;
        BASE_SEPOLIA.chain_id
    }
    #[cfg(not(test))]
    {
        // GUI와 동일한 `policy::chain_id_for`로 판정해 두 프로세스가 같은 체인을 보도록 유지한다.
        let file = policy::SettingsFile::read(&dir.join("settings.json"));
        policy::chain_id_for(&file, || policy::wallet_exists_in(dir))
    }
}

/// settings.json이 지정한 체인 ID를 읽는다(환경변수 무시).
fn settings_chain_id() -> u64 {
    #[cfg(test)]
    {
        BASE_SEPOLIA.chain_id
    }
    #[cfg(not(test))]
    {
        let Ok(dir) = crate::wallet::data_dir() else {
            return BASE_SEPOLIA.chain_id;
        };
        settings_chain_id_in(&dir)
    }
}

/// `KURA_CHAIN_ID`가 settings.json과 다른 체인을 강제하는지 판별한다.
/// 다른 체인을 강제한 경우 settings.json의 커스텀 RPC는 해당 체인 엔드포인트가 아니므로 무시해야 한다.
pub fn env_forces_other_chain() -> bool {
    match env_chain_id() {
        Some(id) => id != settings_chain_id(),
        None => false,
    }
}

/// settings.json의 체인이 `chain_id`와 다른지 판별한다(다른 체인의 커스텀 RPC 오용 방지).
pub fn rpc_differs_from_chain(chain_id: u64) -> bool {
    settings_chain_id() != chain_id
}

/// 지정 데이터 폴더 기준으로 활성 체인과 Arc 안전 폴백 여부를 계산한다.
pub(crate) fn active_chain_state_in(dir: &std::path::Path) -> (ChainConfig, bool) {
    if let Some(id) = env_chain_id() {
        return (chain_for(id), false);
    }
    chain_state_for_raw(settings_chain_id_in(dir))
}

/// 지정 데이터 폴더 기준 현재 활성 체인을 반환한다.
pub(crate) fn active_chain_in(dir: &std::path::Path) -> ChainConfig {
    active_chain_state_in(dir).0
}

/// 활성 체인과 Arc 안전 폴백 여부를 같은 설정 스냅샷에서 계산한다.
/// 환경변수로 Base 체인을 명시한 경우에는 폴백이 아니다.
pub fn active_chain_state() -> (ChainConfig, bool) {
    if let Some(id) = env_chain_id() {
        return (chain_for(id), false);
    }
    chain_state_for_raw(settings_chain_id())
}

/// settings.json에 지원 종료된 Arc 체인 ID가 남아 Base Sepolia로 폴백 중인지 반환한다.
pub fn fell_back_from_legacy_arc() -> bool {
    active_chain_state().1
}

/// 현재 활성 체인을 반환한다(미지원 ID는 Base Sepolia로 폴백).
pub fn active_chain() -> ChainConfig {
    active_chain_state().0
}

/// 활성 체인 기준 데이터 파일 이름을 반환한다(정규화된 `active_chain().chain_id` 사용).
pub fn chain_file(stem: &str) -> String {
    policy::chain_file_name(active_chain().chain_id, stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 하드코딩된 ERC-8004 레지스트리 주소 오타와 체인 간 혼용을 방지한다.
    #[test]
    fn erc8004_registry_addresses_are_pinned() {
        assert_eq!(
            BASE_MAINNET.erc8004_identity.unwrap().to_string(),
            "0x8004A169FB4a3325136EB29fA0ceB6D2e539a432"
        );
        assert_eq!(
            BASE_MAINNET.erc8004_reputation.unwrap().to_string(),
            "0x8004BAa17C55a88189AE136b182e5fdA19dE9b63"
        );
        assert_eq!(
            BASE_SEPOLIA.erc8004_identity.unwrap().to_string(),
            "0x8004A818BFB912233c491871b3d84c89A494BD9e"
        );
        assert_eq!(
            BASE_SEPOLIA.erc8004_reputation.unwrap().to_string(),
            "0x8004B663056A597Dffe9eCcC1965A193B7388713"
        );
        assert_ne!(BASE_MAINNET.erc8004_identity, BASE_SEPOLIA.erc8004_identity);
    }

    // `policy::SUPPORTED_CHAIN_IDS`와 이 크레이트의 지원 체인 목록이 일치하는지 검증한다.
    #[test]
    fn supported_chain_ids_match_this_crate() {
        let mine = [BASE_SEPOLIA, BASE_MAINNET].map(|c| c.chain_id);
        assert_eq!(mine.len(), policy::SUPPORTED_CHAIN_IDS.len());
        for id in policy::SUPPORTED_CHAIN_IDS {
            assert!(
                mine.contains(&id),
                "policy 엔 있는데 이 크레이트엔 없다: {id}"
            );
        }
    }

    #[test]
    fn chain_state_for_raw_reports_legacy_arc_fallback() {
        let (c, fb) = chain_state_for_raw(BASE_MAINNET.chain_id);
        assert_eq!(c.chain_id, BASE_MAINNET.chain_id);
        assert!(!fb);

        let (c, fb) = chain_state_for_raw(BASE_SEPOLIA.chain_id);
        assert_eq!(c.chain_id, BASE_SEPOLIA.chain_id);
        assert!(!fb);

        for legacy in [5042, 5_042_002] {
            let (c, fb) = chain_state_for_raw(legacy);
            assert_eq!(c.chain_id, BASE_SEPOLIA.chain_id);
            assert!(fb, "Arc ID {legacy} 는 폴백 표시가 켜져야 한다");
        }

        let (c, fb) = chain_state_for_raw(1);
        assert_eq!(c.chain_id, BASE_SEPOLIA.chain_id);
        assert!(!fb);
    }
}
