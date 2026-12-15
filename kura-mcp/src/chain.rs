// 체인 설정 (MCP 측) — 잔액 조회·x402 결제 제출·익스플로러 링크에 쓰는 값을 한 묶음으로.
//
// src-tauri/src/chain.rs 와 평행한 별도 사본이다(두 크레이트는 의도적으로 분리 —
// 공유 크레이트를 만들지 않는 게 이 프로젝트의 정책: Tauri 빌드 위험 0). 활성 체인은 GUI 와
// 공유하는 settings.json 의 chain_id 로 **런타임 선택**한다(두 프로세스가 자동으로 같은 체인).
// 그 선택 판정과 체인 ID·데이터 파일 이름 규칙은 shared/policy.rs 를 GUI 와 **같은 소스로**
// 컴파일한다 — 사본으로 남는 건 ChainConfig 의 나머지 값(RPC·주소·x402 표기)뿐이다.

use alloy::primitives::{address, Address};

use crate::policy;

/// 한 체인(EVM)의 MCP 측 설정 묶음.
#[derive(Clone, Copy)]
pub struct ChainConfig {
    /// EIP-155 체인 ID — settings.json 의 chain_id 와 매칭 + 체인별 데이터 파일 접미사에 쓴다.
    pub chain_id: u64,
    /// settings.json(GUI와 공유)의 rpc_url 이 비어 있을 때의 폴백 공개 RPC.
    pub default_rpc: &'static str,
    /// 이 체인의 Circle USDC 컨트랙트.
    pub usdc_address: Address,
    /// USDC 소수 자릿수 (base unit ↔ 십진 변환에 쓴다).
    pub usdc_decimals: u8,
    /// USDC(FiatToken)의 EIP-712 도메인 이름/버전 — src-tauri/src/chain.rs 와 같은 값.
    /// MCP 는 서명하지 않지만, 서버가 결제 요구에 붙여 보내는 `extra`(어느 도메인에 서명하라)가
    /// 우리가 실제로 서명할 도메인과 같은지 대조하는 데 쓴다 (x402 extra 가드).
    pub usdc_eip712_name: &'static str,
    pub usdc_eip712_version: &'static str,
    /// x402 네트워크 표기 — V1 단축명과 V2 CAIP-2 (서버가 둘 중 하나로 제시).
    pub x402_network_v1: &'static str,
    pub x402_network_caip2: &'static str,
    /// 익스플로러 트랜잭션 URL 접두사 (뒤에 tx 해시를 붙인다).
    pub explorer_tx_prefix: &'static str,
    /// ERC-8004 IdentityRegistry. `None` = 이 체인엔 레지스트리가 없다 →
    /// 에이전트 신원 조회를 아예 안 한다.
    pub erc8004_identity: Option<Address>,
    /// ERC-8004 ReputationRegistry — 피드백 클라이언트 수 조회용. 없으면 피드백은 0으로 둔다.
    pub erc8004_reputation: Option<Address>,
}

/// Base Sepolia (테스트넷). 기본 체인 — 데이터 파일이 접미사 없이 저장되는 "원본" 체인.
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

/// Base 메인넷 (실제 자금). x402 네트워크명은 "base" / CAIP-2 "eip155:8453".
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

/// 원시 chain_id(settings.json 기준)에서 활성 체인과 Arc 안전 폴백 여부를 한 번에 계산한다.
fn chain_state_for_raw(raw_id: u64) -> (ChainConfig, bool) {
    (chain_for(raw_id), policy::is_legacy_arc_chain(raw_id))
}

/// `KURA_CHAIN_ID` 로 강제된 체인 ID (없으면 None). 잘못된 값이면 즉시 종료한다.
fn env_chain_id() -> Option<u64> {
    // 환경변수 우선 — 테스트·스크립트가 사용자의 라이브 settings.json 에 의존하지 않게 체인을 고정한다.
    // GUI 와 다른 (정상) 체인을 가리키더라도, 결제 요청에 각인된 chain_id 를 GUI 가 승인 시 대조해
    // 거부하므로 잘못된 체인으로 송금되지 않는다. 단, **잘못/미지원 값은 조용히
    // settings 로 폴백하지 않는다** — 오타(예: "84532x")가 사용자 의도와 다른 체인(메인넷=실돈)으로
    // 조용히 동작하는 footgun 을 막으려고, 명시 override 가 유효하지 않으면 즉시 종료한다.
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

/// settings.json 이 말하는 체인 ID (환경변수를 보지 않는다).
fn settings_chain_id() -> u64 {
    // 단위 테스트는 실제 ~/.jigap/settings.json 을 읽지 않는다 — 사용자의 지갑 설정(메인넷 등)에
    // 테스트 결과가 좌우되지 않게 기본 체인(Base Sepolia)으로 고정해 항상 결정론적이게 한다.
    #[cfg(test)]
    {
        BASE_SEPOLIA.chain_id
    }
    #[cfg(not(test))]
    {
        // 판정은 GUI(src-tauri chain.rs selected_chain_id)와 **같은 함수** `policy::chain_id_for`
        // — 두 프로세스가 여기서 어긋나면 잔액·결제가 서로 다른 체인을 본다. 폴백 네 갈래
        // (신규=메인넷 / 설정 파일 없는 기존 지갑·깨짐·못 읽음·옛 파일=테스트넷)의 이유는 그쪽 주석.
        let Ok(dir) = crate::wallet::jigap_dir() else {
            return BASE_SEPOLIA.chain_id; // 홈을 못 정함 = 못 읽음(보수적)
        };
        let file = policy::SettingsFile::read(&dir.join("settings.json"));
        policy::chain_id_for(&file, || policy::wallet_exists_in(&dir))
    }
}

/// **환경변수가 settings 와 다른 체인을 강제하고 있는가**.
///
/// `KURA_CHAIN_ID` 는 체인만 바꾸고 `settings.json` 의 `rpc_url` 은 그대로 뒀다 → 커스텀 RPC
/// (또는 프리셋 RPC)를 쓰는 사람이 이 환경변수로 체인을 넘기면 **딴 체인의 RPC 에 이 체인의
/// 컨트랙트를 묻는 꼴**이 되어 잔액 조회가 `returned no data ("0x")` 로 죽는다(실측).
/// GUI 로 체인을 바꾸면 프리셋이 새 체인으로 재매핑되므로 정상 — 환경변수 경로만의 함정이다.
///
/// 두 체인이 **같으면 false** — 그때 rpc_url 은 이 체인의 것이 맞으니 그대로 존중한다.
pub fn env_forces_other_chain() -> bool {
    match env_chain_id() {
        Some(id) => id != settings_chain_id(),
        None => false,
    }
}

/// `settings.json` 의 체인이 `chain_id` 와 다른가 — 환경변수 강제이거나 그사이 설정이 바뀐 경우
/// settings.json 의 `rpc_url` 을 해당 체인에 쓰지 않도록 판별한다.
pub fn rpc_differs_from_chain(chain_id: u64) -> bool {
    settings_chain_id() != chain_id
}

/// 활성 체인과 Arc 폴백 여부를 같은 설정 스냅샷에서 한 번에 읽는다.
/// 환경변수로 Base 체인을 명시 고정한 경우엔 폴백이 아니다(`false`).
pub fn active_chain_state() -> (ChainConfig, bool) {
    if let Some(id) = env_chain_id() {
        return (chain_for(id), false);
    }
    chain_state_for_raw(settings_chain_id())
}

/// settings.json 에 지원 종료된 Arc 체인 ID 가 남아 있어 Base Sepolia 로 안전 폴백 중인가.
/// 환경변수로 Base 체인을 명시 고정한 경우엔 false.
pub fn fell_back_from_legacy_arc() -> bool {
    active_chain_state().1
}

/// 현재 활성 체인 — settings.json 의 chain_id 로 런타임 선택(GUI 와 동일 파일 → 자동 일치).
/// 알 수 없는 ID(지원 종료된 Arc 포함)는 Base Sepolia 로 안전 폴백한다.
pub fn active_chain() -> ChainConfig {
    active_chain_state().0
}

/// 체인별로 분리되는 데이터 파일 이름(history/x402_settlements) — 규칙은 `policy::chain_file_name`
/// (src-tauri 의 chain_file 과 같은 함수). 두 프로세스가 같은 settings.json 을 같은 판정으로 읽으므로
/// GUI 와 MCP 가 항상 같은 파일을 가리킨다. active_chain() 으로 정규화(미지원 id 는 Sepolia 폴백)한
/// id 를 넘겨 활성 체인과 파일이 어긋나지 않게 한다.
pub fn chain_file(stem: &str) -> String {
    policy::chain_file_name(active_chain().chain_id, stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 레지스트리 주소를 문자로 못박는다 — 하드코딩한 컨트랙트 주소의 오타는 조용히
    /// **엉뚱한 컨트랙트를 신뢰 근거로 읽는** 실패라, 눈으로 못 잡는다.
    /// 값 출처: erc-8004/erc-8004-contracts 공식 배포 목록 + 두 체인 모두
    /// 온체인 `getVersion()` = "2.0.0" 실응답으로 교차 확인.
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
        // 두 체인의 레지스트리는 서로 다르다(체인별 배포) — 한쪽을 복사하다 생기는 사고 방지.
        assert_ne!(BASE_MAINNET.erc8004_identity, BASE_SEPOLIA.erc8004_identity);
    }

    // policy::SUPPORTED_CHAIN_IDS 와 이 크레이트의 체인 셋(active_chain 의 match·env_chain_id 의 검사)이
    // 같은 집합이어야 한다 — policy 는 이 목록으로 「chain_id 를 못 알아보는 파일의 지정 RPC 를
    // 버릴지」 정한다. src-tauri 의 같은 테스트와 짝.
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
