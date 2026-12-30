// 금고 컨트랙트 ABI, ERC-8021 접미사 대조, 커스텀 오류 해석.
// 리버트 원문 대신 고정 코드와 두 언어 문구만 사용자에게 전달한다.
use crate::i18n::ts;
use alloy::sol_types::SolError;

alloy::sol! {
    #[derive(Debug, PartialEq, Eq)]
    struct Policy {
        address spender;
        uint64 periodDuration;
        address destination;
        uint64 validUntil;
        uint128 perTxLimit;
        uint128 periodLimit;
    }

    interface IKuraVault {
        error AlreadyInitialized();
        error NotOwner();
        error NotPendingOwner();
        error NotSpender();
        error ZeroAddress();
        error ZeroAmount();
        error InvalidToken();
        error InvalidDestination();
        error InvalidPeriodDuration();
        error InvalidLimits();
        error VaultPaused();
        error AlreadyPaused();
        error NotPaused();
        error SessionExpired();
        error ExceedsPerTxLimit();
        error ExceedsPeriodLimit();
        error Reentrancy();
        error EthTransferFailed();
        error NoPendingOwner();

        function pull(uint256 amount) external;
        function setPolicy(Policy calldata newPolicy) external;
        function pause() external;
        function unpause() external;
        function emergencyWithdraw(address asset, address to, uint256 amount) external;

        function token() external view returns (address);
        function owner() external view returns (address);
        function pendingOwner() external view returns (address);
        function paused() external view returns (bool);
        function policy() external view returns (Policy memory);
        function periodState() external view returns (uint128 spent, uint64 end);
        function currentPeriodSpent() external view returns (uint128);
        function remainingInPeriod() external view returns (uint256);
        function maxPullable() external view returns (uint256);
    }

    interface IKuraVaultFactory {
        function implementation() external view returns (address);
        function usdc() external view returns (address);
        function isVault(address vault) external view returns (bool);
        function predictVaultAddress(address deployer, address owner, bytes32 userSalt)
            external view returns (address);
        function createVault(address owner, Policy calldata initialPolicy, bytes32 userSalt)
            external returns (address vault);
    }
}

pub(crate) const MAX_PERIOD_DURATION: u64 = 365 * 86_400;

/// 컨트랙트 커스텀 오류 선택자와 고정 코드(인터페이스 선언 순서).
pub(super) const VAULT_ERRORS: [([u8; 4], &str); 19] = {
    use IKuraVault::*;
    [
        (AlreadyInitialized::SELECTOR, "ALREADY_INITIALIZED"),
        (NotOwner::SELECTOR, "NOT_OWNER"),
        (NotPendingOwner::SELECTOR, "NOT_PENDING_OWNER"),
        (NotSpender::SELECTOR, "NOT_SPENDER"),
        (ZeroAddress::SELECTOR, "ZERO_ADDRESS"),
        (ZeroAmount::SELECTOR, "ZERO_AMOUNT"),
        (InvalidToken::SELECTOR, "INVALID_TOKEN"),
        (InvalidDestination::SELECTOR, "INVALID_DESTINATION"),
        (InvalidPeriodDuration::SELECTOR, "INVALID_PERIOD_DURATION"),
        (InvalidLimits::SELECTOR, "INVALID_LIMITS"),
        (VaultPaused::SELECTOR, "VAULT_PAUSED"),
        (AlreadyPaused::SELECTOR, "ALREADY_PAUSED"),
        (NotPaused::SELECTOR, "NOT_PAUSED"),
        (SessionExpired::SELECTOR, "SESSION_EXPIRED"),
        (ExceedsPerTxLimit::SELECTOR, "EXCEEDS_PER_TX_LIMIT"),
        (ExceedsPeriodLimit::SELECTOR, "EXCEEDS_PERIOD_LIMIT"),
        (Reentrancy::SELECTOR, "REENTRANCY"),
        (EthTransferFailed::SELECTOR, "ETH_TRANSFER_FAILED"),
        (NoPendingOwner::SELECTOR, "NO_PENDING_OWNER"),
    ]
};

pub(super) fn encode_with_suffix(raw: Vec<u8>) -> Vec<u8> {
    kura_shared::erc8021::append_kura_suffix(&raw)
}

/// 리버트 데이터가 정확히 커스텀 오류 하나(선택자 4바이트, 인자 없음)일 때만 해석한다.
pub(super) fn decode_revert_error(revert_data: &[u8]) -> Option<(&'static str, String)> {
    let selector: [u8; 4] = revert_data.try_into().ok()?;
    let code = VAULT_ERRORS
        .iter()
        .find(|(s, _)| *s == selector)
        .map(|(_, code)| *code)?;
    Some((code, error_detail(code)?.to_string()))
}

/// 끝 29바이트가 정확히 Kura 접미사이고 앞쪽이 검증한 ABI 와 같을 때만 통과한다.
pub(super) fn verify_calldata_matches(input: &[u8], expected_raw_abi: &[u8]) -> bool {
    kura_shared::erc8021::strip_kura_suffix(input) == Some(expected_raw_abi)
}

/// 금고 고정 코드의 사용자 문구. 알 수 없는 코드는 None 으로 돌려 일반 문구를 쓰게 한다.
pub(super) fn error_detail(code: &str) -> Option<&'static str> {
    Some(match code {
        "NOT_OWNER" => ts!(
            "이 계정은 금고 소유자가 아닙니다.",
            "This account isn't the vault owner."
        ),
        "NOT_SPENDER" => ts!(
            "이 계정은 금고에서 충전할 수 있는 계정이 아닙니다.",
            "This account isn't allowed to pull from the vault."
        ),
        "NOT_PENDING_OWNER" | "NO_PENDING_OWNER" => ts!(
            "소유권 이전 상태가 맞지 않습니다.",
            "The ownership transfer state doesn't match."
        ),
        "ZERO_ADDRESS" | "INVALID_ADDRESS" => ts!("주소를 확인하십시오.", "Check the address."),
        "ZERO_AMOUNT" | "INVALID_AMOUNT" => ts!("금액을 확인하십시오.", "Check the amount."),
        "INVALID_TOKEN" | "TOKEN_CODE" => ts!(
            "토큰 컨트랙트를 확인하십시오.",
            "Check the token contract."
        ),
        "INVALID_DESTINATION" => ts!(
            "받는 주소로 금고 자신을 쓸 수 없습니다.",
            "The vault can't send to itself."
        ),
        "INVALID_PERIOD_DURATION" => ts!(
            "기간은 1초 이상 365일 이하여야 합니다.",
            "The period must be between 1 second and 365 days."
        ),
        "INVALID_LIMITS" => ts!(
            "1회 한도는 기간 한도 이하여야 합니다.",
            "The per-transaction limit can't exceed the period limit."
        ),
        "INVALID_EXPIRY" => ts!(
            "만료 시각을 확인하십시오.",
            "Check the expiry time."
        ),
        "INVALID_SALT" => ts!(
            "금고 식별값을 확인하십시오.",
            "Check the vault salt."
        ),
        "VAULT_PAUSED" => ts!("금고가 정지되어 있습니다.", "The vault is paused."),
        "ALREADY_PAUSED" => ts!("금고가 이미 정지되어 있습니다.", "The vault is already paused."),
        "NOT_PAUSED" => ts!("금고가 정지 상태가 아닙니다.", "The vault isn't paused."),
        "SESSION_EXPIRED" => ts!(
            "충전 허용 기간이 끝났습니다.",
            "The pull permission has expired."
        ),
        "EXCEEDS_PER_TX_LIMIT" => ts!(
            "1회 충전 한도를 넘습니다.",
            "This exceeds the per-transaction limit."
        ),
        "EXCEEDS_PERIOD_LIMIT" => ts!(
            "기간 충전 한도를 넘습니다.",
            "This exceeds the period limit."
        ),
        "ALREADY_INITIALIZED" | "REENTRANCY" => ts!(
            "금고가 이 작업을 거부했습니다.",
            "The vault rejected this action."
        ),
        "ETH_TRANSFER_FAILED" => ts!(
            "받는 주소가 ETH 를 받지 못했습니다.",
            "The recipient couldn't receive ETH."
        ),
        "VAULT_UNAVAILABLE" => ts!(
            "이 네트워크에서는 금고를 쓸 수 없습니다.",
            "Vaults aren't available on this network."
        ),
        "FACTORY_MISMATCH" => ts!(
            "금고 팩토리를 확인하지 못했습니다.",
            "Couldn't verify the vault factory."
        ),
        "NOT_KURA_VAULT" => ts!(
            "Kura 금고 주소가 아닙니다.",
            "That isn't a Kura vault address."
        ),
        "VAULT_TOKEN_MISMATCH" => ts!(
            "금고 토큰이 이 네트워크의 USDC 가 아닙니다.",
            "The vault token isn't this network's USDC."
        ),
        "ALREADY_DEPLOYED" => ts!(
            "이 식별값으로 만든 금고가 이미 있습니다.",
            "A vault with this salt already exists."
        ),
        "VAULT_PREDICTION" => ts!(
            "금고 주소 예측이 맞지 않습니다.",
            "The predicted vault address doesn't match."
        ),
        "VAULT_ETH_BALANCE" => ts!(
            "금고의 ETH 잔액이 부족합니다.",
            "The vault doesn't hold enough ETH."
        ),
        "VAULT_NOT_CONNECTED" => ts!(
            "연결된 금고가 없습니다.",
            "No vault is connected."
        ),
        _ => return None,
    })
}
