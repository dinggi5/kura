// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

/// @title IKuraVault
/// @notice Non-custodial 2-tier personal USDC vault interface on Base.
interface IKuraVault {
    /// @notice Spending policy enforced on-chain for `pull`.
    /// @dev Packed into 3 storage slots:
    ///      slot A: spender (20B) + periodDuration (8B)
    ///      slot B: destination (20B) + validUntil (8B)
    ///      slot C: perTxLimit (16B) + periodLimit (16B)
    struct Policy {
        address spender;
        uint64 periodDuration;
        address destination;
        uint64 validUntil;
        uint128 perTxLimit;
        uint128 periodLimit;
    }

    // -------------------------------------------------------------------------
    // Errors
    // -------------------------------------------------------------------------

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

    // -------------------------------------------------------------------------
    // Events
    // -------------------------------------------------------------------------

    event Initialized(address indexed owner, address indexed token, Policy policy);
    event PolicyUpdated(address indexed owner, Policy policy);
    event Pulled(
        address indexed spender,
        address indexed destination,
        uint256 amount,
        uint256 periodSpent,
        uint64 periodEnd
    );
    event Paused(address indexed owner);
    event Unpaused(address indexed owner);
    event EmergencyWithdrawn(
        address indexed owner, address indexed asset, address indexed to, uint256 amount
    );
    event OwnershipTransferStarted(address indexed previousOwner, address indexed newOwner);
    event OwnershipTransferCanceled(address indexed owner, address indexed canceledPendingOwner);
    event OwnershipTransferred(address indexed previousOwner, address indexed newOwner);

    // -------------------------------------------------------------------------
    // Write Functions
    // -------------------------------------------------------------------------

    function initialize(address owner_, address token_, Policy calldata policy_) external;

    function pull(uint256 amount) external;

    function setPolicy(Policy calldata newPolicy) external;

    function pause() external;

    function unpause() external;

    function emergencyWithdraw(address asset, address to, uint256 amount) external;

    function transferOwnership(address newOwner) external;

    function cancelOwnershipTransfer() external;

    function acceptOwnership() external;

    // -------------------------------------------------------------------------
    // View Functions
    // -------------------------------------------------------------------------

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
