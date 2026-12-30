// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {SafeERC20} from "@openzeppelin/contracts/token/ERC20/utils/SafeERC20.sol";
import {IKuraVault} from "./IKuraVault.sol";

/// @title KuraVault
/// @notice Non-custodial personal USDC vault. The owner keeps full control while a single
///         spender may pull funds to a fixed destination within on-chain limits.
/// @dev Used through EIP-1167 clones. There is no receive/fallback so plain ETH transfers
///      revert; only force-sent ETH can land here and the owner can rescue it.
contract KuraVault is IKuraVault {
    using SafeERC20 for IERC20;

    uint64 public constant MAX_PERIOD_DURATION = 365 days;

    uint8 private constant _UNLOCKED = 1;
    uint8 private constant _LOCKED = 2;

    // Slot 0: shares a slot with the reentrancy flag so guarded calls touch one warm slot.
    address public token;
    bool private _initialized;
    bool public paused;
    uint8 private _reentrancyStatus;

    // Slot 1
    address public owner;

    // Slot 2
    address public pendingOwner;

    // Slots 3-5
    Policy private _policy;

    // Slot 6
    uint128 private _periodSpent;
    uint64 private _periodEnd;

    modifier onlyOwner() {
        if (msg.sender != owner) revert NotOwner();
        _;
    }

    modifier nonReentrant() {
        // The implementation keeps status 0, so guarded calls on it always revert.
        if (_reentrancyStatus != _UNLOCKED) revert Reentrancy();
        _reentrancyStatus = _LOCKED;
        _;
        _reentrancyStatus = _UNLOCKED;
    }

    constructor() {
        // Seal the implementation so nobody can initialize or own it.
        _initialized = true;
    }

    // -------------------------------------------------------------------------
    // Initialization
    // -------------------------------------------------------------------------

    function initialize(address owner_, address token_, Policy calldata policy_) external {
        if (_initialized) revert AlreadyInitialized();
        if (owner_ == address(0) || token_ == address(0)) revert ZeroAddress();
        if (token_.code.length == 0) revert InvalidToken();
        _validatePolicy(policy_);

        _initialized = true;
        _reentrancyStatus = _UNLOCKED;
        owner = owner_;
        token = token_;
        _policy = policy_;

        emit Initialized(owner_, token_, policy_);
    }

    // -------------------------------------------------------------------------
    // Spender
    // -------------------------------------------------------------------------

    function pull(uint256 amount) external nonReentrant {
        if (paused) revert VaultPaused();
        Policy memory p = _policy;
        if (msg.sender != p.spender) revert NotSpender();
        if (amount == 0) revert ZeroAmount();
        // validUntil == 0 is treated as already expired so an unset field fails closed.
        if (block.timestamp > p.validUntil) revert SessionExpired();
        if (amount > p.perTxLimit) revert ExceedsPerTxLimit();

        uint128 currentSpent = _periodSpent;
        uint64 currentEnd = _periodEnd;
        if (block.timestamp >= currentEnd) {
            currentSpent = 0;
            // Checked math reverts rather than saturating, so a new period always ends in
            // the future and the window can never collapse into per-pull resets.
            // casting to 'uint64' is safe because block.timestamp <= validUntil (a uint64) here
            // forge-lint: disable-next-line(unsafe-typecast)
            currentEnd = uint64(block.timestamp) + p.periodDuration;
        }

        uint256 newSpent = uint256(currentSpent) + amount;
        if (newSpent > p.periodLimit) revert ExceedsPeriodLimit();

        // casting to 'uint128' is safe because newSpent <= periodLimit, which is a uint128
        // forge-lint: disable-next-line(unsafe-typecast)
        _periodSpent = uint128(newSpent);
        _periodEnd = currentEnd;

        emit Pulled(msg.sender, p.destination, amount, newSpent, currentEnd);
        IERC20(token).safeTransfer(p.destination, amount);
    }

    // -------------------------------------------------------------------------
    // Owner
    // -------------------------------------------------------------------------

    /// @dev Period accounting is intentionally left untouched so a policy change can neither
    ///      reset the current window early nor underflow when limits are lowered.
    function setPolicy(Policy calldata newPolicy) external onlyOwner {
        _validatePolicy(newPolicy);
        _policy = newPolicy;
        emit PolicyUpdated(msg.sender, newPolicy);
    }

    function pause() external onlyOwner {
        if (paused) revert AlreadyPaused();
        paused = true;
        emit Paused(msg.sender);
    }

    function unpause() external onlyOwner {
        if (!paused) revert NotPaused();
        paused = false;
        emit Unpaused(msg.sender);
    }

    /// @dev Deliberately ignores `paused` so the owner can always exit.
    ///      `asset == address(0)` rescues force-sent ETH.
    function emergencyWithdraw(address asset, address to, uint256 amount)
        external
        nonReentrant
        onlyOwner
    {
        if (to == address(0)) revert ZeroAddress();
        if (to == address(this)) revert InvalidDestination();
        if (amount == 0) revert ZeroAmount();

        emit EmergencyWithdrawn(msg.sender, asset, to, amount);

        if (asset == address(0)) {
            // Re-entry is blocked by nonReentrant; the recipient may be a smart wallet.
            // forge-lint: disable-next-line(reentrancy-eth)
            (bool ok,) = to.call{value: amount}("");
            if (!ok) revert EthTransferFailed();
        } else {
            IERC20(asset).safeTransfer(to, amount);
        }
    }

    function transferOwnership(address newOwner) external onlyOwner {
        if (newOwner == address(0)) revert ZeroAddress();
        pendingOwner = newOwner;
        emit OwnershipTransferStarted(msg.sender, newOwner);
    }

    function cancelOwnershipTransfer() external onlyOwner {
        address pending = pendingOwner;
        if (pending == address(0)) revert NoPendingOwner();
        pendingOwner = address(0);
        emit OwnershipTransferCanceled(msg.sender, pending);
    }

    function acceptOwnership() external {
        if (msg.sender != pendingOwner) revert NotPendingOwner();
        address previousOwner = owner;
        owner = msg.sender;
        pendingOwner = address(0);
        emit OwnershipTransferred(previousOwner, msg.sender);
    }

    // -------------------------------------------------------------------------
    // Views
    // -------------------------------------------------------------------------

    function policy() external view returns (Policy memory) {
        return _policy;
    }

    function periodState() external view returns (uint128 spent, uint64 end) {
        return (_periodSpent, _periodEnd);
    }

    function currentPeriodSpent() public view returns (uint128) {
        return block.timestamp >= _periodEnd ? 0 : _periodSpent;
    }

    function remainingInPeriod() public view returns (uint256) {
        uint256 spent = currentPeriodSpent();
        uint256 limit = _policy.periodLimit;
        return limit > spent ? limit - spent : 0;
    }

    function maxPullable() external view returns (uint256 amount) {
        if (paused || block.timestamp > _policy.validUntil) return 0;

        amount = _policy.perTxLimit;
        uint256 remaining = remainingInPeriod();
        if (remaining < amount) amount = remaining;
        uint256 balance = IERC20(token).balanceOf(address(this));
        if (balance < amount) amount = balance;
    }

    // -------------------------------------------------------------------------
    // Internal
    // -------------------------------------------------------------------------

    function _validatePolicy(Policy calldata p) private view {
        if (p.spender == address(0) || p.destination == address(0)) revert ZeroAddress();
        // Pulling into the vault itself would burn period allowance without moving funds.
        if (p.destination == address(this)) revert InvalidDestination();
        if (p.periodDuration == 0 || p.periodDuration > MAX_PERIOD_DURATION) {
            revert InvalidPeriodDuration();
        }
        if (p.perTxLimit > p.periodLimit) revert InvalidLimits();
    }
}
