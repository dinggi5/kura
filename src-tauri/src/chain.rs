// 체인 설정 — Base(메인넷·Base Sepolia)의 식별 정보(RPC·USDC·chainId)를 정의한다.
// 활성 체인 선택 규칙은 `kura-shared`(`policy::chain_id_for`)를 정본으로 삼아 GUI와 MCP가 동일하게 해석한다.

use alloy::primitives::{address, Address};
use alloy::sol;

pub(crate) use crate::policy::chain_file_name;
use crate::policy::{self, SettingsFile};
use crate::store::data_dir;

/// EVM 체인의 백엔드 설정 묶음(잔액 조회·송금·x402 서명에 필요한 값만 보유한다).
#[derive(Clone, Copy)]
pub(crate) struct ChainConfig {
    /// EIP-712 도메인에 포함되는 체인 ID(타 체인 서명 재생 방지).
    pub(crate) chain_id: u64,
    /// 테스트넷 여부(메인넷 한도 정책 분기 기준).
    pub(crate) testnet: bool,
    /// rpc_url 설정이 비어 있을 때 사용하는 기본 공개 RPC.
    pub(crate) default_rpc: &'static str,
    /// 해당 체인의 Circle USDC 컨트랙트 주소.
    pub(crate) usdc_address: Address,
    /// USDC 소수 자릿수.
    pub(crate) usdc_decimals: u8,
    /// USDC(FiatToken) EIP-712 도메인 이름·버전(컨트랙트와 일치해야 정산된다).
    pub(crate) usdc_eip712_name: &'static str,
    pub(crate) usdc_eip712_version: &'static str,
    /// 공식 KuraVaultFactory 주소. 미배포 체인은 None 으로 두어 금고 기능을 닫는다.
    pub(crate) vault_factory: Option<Address>,
}

/// Base Sepolia 테스트넷(기존 파일명 호환을 위해 데이터 파일 접미사 생략).
pub(crate) const BASE_SEPOLIA: ChainConfig = ChainConfig {
    chain_id: policy::BASE_SEPOLIA_ID,
    testnet: true,
    default_rpc: "https://sepolia.base.org",
    usdc_address: address!("0x036CbD53842c5426634e7929541eC2318f3dCF7e"),
    usdc_decimals: 6,
    usdc_eip712_name: "USDC",
    usdc_eip712_version: "2",
    vault_factory: Some(address!("0xABbE4EbA2c42ea0D75219EFd20E4ba283904e3f8")),
};

/// Base 메인넷. USDC EIP-712 도메인 name은 Sepolia("USDC")와 달리 "USD Coin"이며,
/// 컨트랙트와 불일치하면 transferWithAuthorization 정산이 거부된다.
pub(crate) const BASE_MAINNET: ChainConfig = ChainConfig {
    chain_id: policy::BASE_MAINNET_ID,
    testnet: false,
    default_rpc: "https://mainnet.base.org",
    usdc_address: address!("0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
    usdc_decimals: 6,
    usdc_eip712_name: "USD Coin",
    usdc_eip712_version: "2",
    vault_factory: None,
};

tokio::task_local! {
    /// 한 작업(송금·서명·승인) 동안 고정하는 체인 ID.
    /// 작업 도중 settings.json이 바뀌어도 장부·전송·서명이 같은 체인을 보도록 보장한다.
    static PINNED_CHAIN: u64;
}

/// 작업 단위로 체인을 고정해 `fut`를 실행한다.
/// 같은 태스크 내 `.await`를 넘어 유지되므로 장부·RPC·서명·내역이 일관된 체인을 본다.
pub(crate) async fn with_pinned_chain<F: std::future::Future>(chain_id: u64, fut: F) -> F::Output {
    PINNED_CHAIN.scope(chain_id, fut).await
}

/// 활성 체인 ID를 반환한다. 고정된 체인이 있으면 그 값을, 없으면 `policy::chain_id_for`로 읽는다.
fn selected_chain_id() -> u64 {
    if let Ok(id) = PINNED_CHAIN.try_with(|id| *id) {
        return id;
    }
    let Ok(dir) = data_dir() else {
        return BASE_SEPOLIA.chain_id; // 홈 경로 조회 실패 시 보수적 폴백
    };
    policy::chain_id_for(&SettingsFile::read(&dir.join("settings.json")), || {
        policy::wallet_exists_in(&dir)
    })
}

/// 체인 ID에 해당하는 `ChainConfig`를 반환한다(미지원 체인은 None).
pub(crate) fn chain_by_id(id: u64) -> Option<ChainConfig> {
    match id {
        id if id == BASE_SEPOLIA.chain_id => Some(BASE_SEPOLIA),
        id if id == BASE_MAINNET.chain_id => Some(BASE_MAINNET),
        _ => None,
    }
}

/// 현재 활성 체인을 반환한다(미지원 ID는 Base Sepolia로 폴백).
pub(crate) fn active_chain() -> ChainConfig {
    chain_by_id(selected_chain_id()).unwrap_or(BASE_SEPOLIA)
}

/// 체인별로 분리하는 데이터 파일 이름을 반환한다.
/// `active_chain()`으로 정규화한 ID를 넘겨 미지원 ID 폴백 시에도 활성 체인과 파일이 어긋나지 않게 한다.
pub(crate) fn chain_file(stem: &str) -> String {
    chain_file_name(active_chain().chain_id, stem)
}

sol! {
    #[sol(rpc)]
    interface IERC20 {
        function balanceOf(address owner) external view returns (uint256);
        function transfer(address to, uint256 amount) external returns (bool);
        // EIP-712 도메인 세퍼레이터 검증용.
        function DOMAIN_SEPARATOR() external view returns (bytes32);
    }

    // EIP-3009 인가 상태 조회(페이실리테이터 응답 없이 온체인 정산 여부 확인).
    #[sol(rpc)]
    interface IEIP3009 {
        event AuthorizationUsed(address indexed authorizer, bytes32 indexed nonce);
        event AuthorizationCanceled(address indexed authorizer, bytes32 indexed nonce);
        function authorizationState(address authorizer, bytes32 nonce) external view returns (bool);
    }

    // EIP-3009 결제 인가 구조체. 필드명·순서·타입이 USDC 컨트랙트와 일치해야 정산된다.
    struct TransferWithAuthorization {
        address from;
        address to;
        uint256 value;
        uint256 validAfter;
        uint256 validBefore;
        bytes32 nonce;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 메인넷 상수(체인 ID·USDC 주소·EIP-712 도메인)와 미지원 체인 거부를 검증한다.
    #[test]
    fn mainnet_constants_are_pinned() {
        assert_eq!(BASE_MAINNET.chain_id, 8453);
        assert_eq!(BASE_MAINNET.usdc_decimals, 6);
        // 메인넷 USDC 도메인 name("USD Coin")은 Sepolia("USDC")와 다르다.
        assert_eq!(BASE_MAINNET.usdc_eip712_name, "USD Coin");
        assert_eq!(BASE_MAINNET.usdc_eip712_version, "2");
        assert_eq!(
            BASE_MAINNET.usdc_address,
            address!("0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913")
        );
        assert_eq!(BASE_SEPOLIA.chain_id, 84_532);
        // 메인넷 금고 팩토리는 미배포라 금고 기능이 닫혀 있어야 한다.
        assert_eq!(BASE_MAINNET.vault_factory, None);
        assert_eq!(
            BASE_SEPOLIA.vault_factory,
            Some(address!("0xABbE4EbA2c42ea0D75219EFd20E4ba283904e3f8"))
        );
        // 미지원 체인 ID는 None을 반환한다.
        assert!(chain_by_id(1).is_none());
        assert!(chain_by_id(5042).is_none());
        assert!(chain_by_id(5_042_002).is_none());
        assert_eq!(chain_by_id(8453).unwrap().chain_id, 8453);
        assert_eq!(chain_by_id(84_532).unwrap().chain_id, 84_532);
    }

    // policy::SUPPORTED_CHAIN_IDS와 chain_by_id의 지원 체인 집합이 일치하는지 검증한다.
    #[test]
    fn supported_chain_ids_match_chain_by_id() {
        for id in policy::SUPPORTED_CHAIN_IDS {
            assert!(
                chain_by_id(id).is_some(),
                "policy 엔 있는데 chain_by_id 엔 없다: {id}"
            );
        }
        for c in [BASE_SEPOLIA, BASE_MAINNET] {
            assert!(policy::SUPPORTED_CHAIN_IDS.contains(&c.chain_id));
        }
    }
}
