// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {stdError} from "forge-std/StdError.sol";
import {IERC20Errors} from "@openzeppelin/contracts/interfaces/draft-IERC6093.sol";
import {IKuraVault} from "../src/IKuraVault.sol";
import {KuraVault} from "../src/KuraVault.sol";
import {KuraVaultFactory} from "../src/KuraVaultFactory.sol";
import {VaultTestBase} from "./utils/VaultTestBase.sol";
import {MockUSDC} from "./mocks/MockUSDC.sol";
import {ReentrantERC20} from "./mocks/ReentrantERC20.sol";
import {NoReturnERC20} from "./mocks/NoReturnERC20.sol";
import {EthRejecter} from "./mocks/EthRejecter.sol";
import {ForceEthSender} from "./mocks/ForceEthSender.sol";
import {ReentrantOwner} from "./mocks/ReentrantOwner.sol";

contract KuraVaultTest is VaultTestBase {
    // -------------------------------------------------------------------------
    // Initialization
    // -------------------------------------------------------------------------

    function test_Initialize_SetsState() public view {
        assertEq(vault.owner(), owner);
        assertEq(vault.token(), address(usdc));
        assertEq(vault.pendingOwner(), address(0));
        assertFalse(vault.paused());
        _assertPolicy(vault.policy(), _defaultPolicy());
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, 0);
        assertEq(end, 0);
        assertEq(vault.MAX_PERIOD_DURATION(), 365 days);
    }

    function test_Initialize_EmitsEvent() public {
        KuraVault clone = _rawClone();
        IKuraVault.Policy memory p = _defaultPolicy();
        vm.expectEmit(true, true, false, true, address(clone));
        emit IKuraVault.Initialized(owner, address(usdc), p);
        clone.initialize(owner, address(usdc), p);
    }

    function test_StorageLayout_Packed() public {
        _pull(10e6);
        vm.prank(owner);
        vault.pause();

        uint256 slot0 = uint256(vm.load(address(vault), bytes32(uint256(0))));
        assertEq(address(uint160(slot0)), address(usdc), "token");
        assertEq((slot0 >> 160) & 0xff, 1, "initialized");
        assertEq((slot0 >> 168) & 0xff, 1, "paused");
        assertEq((slot0 >> 176) & 0xff, 1, "reentrancy unlocked");
        assertEq(address(uint160(uint256(vm.load(address(vault), bytes32(uint256(1)))))), owner);

        uint256 slot3 = uint256(vm.load(address(vault), bytes32(uint256(3))));
        assertEq(address(uint160(slot3)), spender, "spender");
        assertEq(slot3 >> 160, PERIOD, "periodDuration");
        uint256 slot5 = uint256(vm.load(address(vault), bytes32(uint256(5))));
        assertEq(uint128(slot5), PER_TX, "perTxLimit");
        assertEq(slot5 >> 128, PERIOD_LIMIT, "periodLimit");
        uint256 slot6 = uint256(vm.load(address(vault), bytes32(uint256(6))));
        assertEq(uint128(slot6), 10e6, "periodSpent");
        assertEq(slot6 >> 128, T0 + PERIOD, "periodEnd");
        assertEq(vm.load(address(vault), bytes32(uint256(7))), bytes32(0), "no slot 7");
    }

    function test_Implementation_IsSealed() public {
        KuraVault impl = KuraVault(factory.implementation());
        vm.expectRevert(IKuraVault.AlreadyInitialized.selector);
        impl.initialize(stranger, address(usdc), _defaultPolicy());
        assertEq(impl.owner(), address(0));
        assertEq(impl.maxPullable(), 0);

        vm.expectRevert(IKuraVault.Reentrancy.selector);
        impl.pull(1);
        vm.expectRevert(IKuraVault.Reentrancy.selector);
        impl.emergencyWithdraw(address(0), stranger, 1);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        impl.pause();
    }

    function test_Initialize_RevertsOnSecondCall() public {
        vm.expectRevert(IKuraVault.AlreadyInitialized.selector);
        vault.initialize(stranger, address(usdc), _defaultPolicy());
        vm.prank(owner);
        vm.expectRevert(IKuraVault.AlreadyInitialized.selector);
        vault.initialize(owner, address(usdc), _defaultPolicy());
    }

    function test_Initialize_RevertsOnZeroOwnerOrToken() public {
        KuraVault clone = _rawClone();
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        clone.initialize(address(0), address(usdc), _defaultPolicy());
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        clone.initialize(owner, address(0), _defaultPolicy());
    }

    function test_Initialize_RevertsOnTokenWithoutCode() public {
        KuraVault clone = _rawClone();
        vm.expectRevert(IKuraVault.InvalidToken.selector);
        clone.initialize(owner, stranger, _defaultPolicy());
    }

    function test_Initialize_ValidatesPolicy() public {
        KuraVault clone = _rawClone();
        IKuraVault.Policy memory p = _defaultPolicy();

        p.spender = address(0);
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        clone.initialize(owner, address(usdc), p);

        p = _defaultPolicy();
        p.destination = address(0);
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        clone.initialize(owner, address(usdc), p);

        p = _defaultPolicy();
        p.destination = address(clone);
        vm.expectRevert(IKuraVault.InvalidDestination.selector);
        clone.initialize(owner, address(usdc), p);

        p = _defaultPolicy();
        p.periodDuration = 0;
        vm.expectRevert(IKuraVault.InvalidPeriodDuration.selector);
        clone.initialize(owner, address(usdc), p);

        p.periodDuration = 365 days + 1;
        vm.expectRevert(IKuraVault.InvalidPeriodDuration.selector);
        clone.initialize(owner, address(usdc), p);

        p = _defaultPolicy();
        p.perTxLimit = p.periodLimit + 1;
        vm.expectRevert(IKuraVault.InvalidLimits.selector);
        clone.initialize(owner, address(usdc), p);

        // Boundaries are accepted.
        p = _defaultPolicy();
        p.periodDuration = 365 days;
        p.perTxLimit = p.periodLimit;
        clone.initialize(owner, address(usdc), p);
        assertEq(clone.owner(), owner);
    }

    function test_UninitializedClone_BlocksGuardedCalls() public {
        KuraVault clone = _rawClone();
        vm.expectRevert(IKuraVault.Reentrancy.selector);
        clone.pull(1);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        clone.setPolicy(_defaultPolicy());
    }

    // -------------------------------------------------------------------------
    // pull
    // -------------------------------------------------------------------------

    function test_Pull_TransfersAndTracksPeriod() public {
        vm.expectEmit(true, true, false, true, address(vault));
        emit IKuraVault.Pulled(spender, destination, 60e6, 60e6, uint64(T0 + PERIOD));
        _pull(60e6);

        assertEq(usdc.balanceOf(destination), 60e6);
        assertEq(usdc.balanceOf(address(vault)), VAULT_FUNDS - 60e6);
        assertEq(usdc.balanceOf(spender), 0);
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, 60e6);
        assertEq(end, T0 + PERIOD);

        vm.warp(T0 + 1 hours);
        _pull(PER_TX);
        (spent, end) = vault.periodState();
        assertEq(spent, 160e6);
        assertEq(end, T0 + PERIOD, "end fixed within period");
        assertEq(vault.currentPeriodSpent(), 160e6);
        assertEq(vault.remainingInPeriod(), 90e6);
        assertEq(vault.maxPullable(), 90e6);
    }

    function test_Pull_RevertsWhenPaused() public {
        vm.prank(owner);
        vault.pause();
        vm.prank(spender);
        vm.expectRevert(IKuraVault.VaultPaused.selector);
        vault.pull(1);
    }

    function test_Pull_RevertsForNonSpender() public {
        address[3] memory callers = [owner, stranger, destination];
        for (uint256 i; i < callers.length; i++) {
            vm.prank(callers[i]);
            vm.expectRevert(IKuraVault.NotSpender.selector);
            vault.pull(1);
        }
    }

    function test_Pull_RevertsOnZeroAmount() public {
        vm.prank(spender);
        vm.expectRevert(IKuraVault.ZeroAmount.selector);
        vault.pull(0);
    }

    function test_Pull_SessionExpiryBoundary() public {
        uint64 validUntil = _defaultPolicy().validUntil;
        vm.warp(validUntil);
        _pull(1);
        vm.warp(uint256(validUntil) + 1);
        vm.prank(spender);
        vm.expectRevert(IKuraVault.SessionExpired.selector);
        vault.pull(1);
        assertEq(vault.maxPullable(), 0);
    }

    function test_Pull_ValidUntilZeroFailsClosed() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.validUntil = 0;
        _setPolicy(p);
        vm.prank(spender);
        vm.expectRevert(IKuraVault.SessionExpired.selector);
        vault.pull(1);
        assertEq(vault.maxPullable(), 0);
    }

    function test_Pull_ValidUntilMaxNeverExpires() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.validUntil = type(uint64).max;
        _setPolicy(p);
        vm.warp(T0 + 200 * 365 days);
        _pull(1);
        assertEq(vault.maxPullable(), PER_TX);
    }

    function test_Pull_ZeroLimitsBlockPulls() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.perTxLimit = 0;
        p.periodLimit = 0;
        _setPolicy(p);
        assertEq(vault.remainingInPeriod(), 0);
        assertEq(vault.maxPullable(), 0);
        vm.prank(spender);
        vm.expectRevert(IKuraVault.ExceedsPerTxLimit.selector);
        vault.pull(1);

        p.periodLimit = PERIOD_LIMIT;
        _setPolicy(p);
        assertEq(vault.remainingInPeriod(), PERIOD_LIMIT);
        assertEq(vault.maxPullable(), 0);
        vm.prank(spender);
        vm.expectRevert(IKuraVault.ExceedsPerTxLimit.selector);
        vault.pull(1);
    }

    function test_Pull_RevertsAbovePerTxLimit() public {
        vm.prank(spender);
        vm.expectRevert(IKuraVault.ExceedsPerTxLimit.selector);
        vault.pull(uint256(PER_TX) + 1);
        _pull(PER_TX);
    }

    function test_Pull_RevertsAbovePeriodLimit() public {
        _pull(PER_TX);
        _pull(PER_TX);
        vm.prank(spender);
        vm.expectRevert(IKuraVault.ExceedsPeriodLimit.selector);
        vault.pull(50e6 + 1);
        _pull(50e6);
        assertEq(vault.remainingInPeriod(), 0);
        assertEq(vault.maxPullable(), 0);
    }

    function test_Pull_RollsOverAtPeriodEnd() public {
        _pull(PER_TX);
        _pull(PER_TX);
        vm.warp(T0 + PERIOD - 1);
        assertEq(vault.currentPeriodSpent(), 200e6);

        vm.warp(T0 + PERIOD);
        assertEq(vault.currentPeriodSpent(), 0);
        assertEq(vault.remainingInPeriod(), PERIOD_LIMIT);
        _pull(PER_TX);
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, PER_TX);
        assertEq(end, T0 + 2 * PERIOD);
    }

    function test_Pull_NewPeriodStartsAtPullTime() public {
        _pull(1);
        vm.warp(T0 + 10 days + 123);
        _pull(1);
        (, uint64 end) = vault.periodState();
        assertEq(end, T0 + 10 days + 123 + PERIOD);
    }

    function test_Pull_RevertsOnInsufficientBalanceWithoutStateChange() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.perTxLimit = 2000e6;
        p.periodLimit = 2000e6;
        _setPolicy(p);
        vm.prank(spender);
        vm.expectRevert(
            abi.encodeWithSelector(
                IERC20Errors.ERC20InsufficientBalance.selector,
                address(vault),
                VAULT_FUNDS,
                VAULT_FUNDS + 1
            )
        );
        vault.pull(VAULT_FUNDS + 1);
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, 0);
        assertEq(end, 0);
        assertEq(vault.maxPullable(), VAULT_FUNDS);
    }

    function test_Pull_PeriodEndOverflowReverts() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.validUntil = type(uint64).max;
        _setPolicy(p);

        vm.warp(uint256(type(uint64).max) - PERIOD + 1);
        vm.prank(spender);
        vm.expectRevert(stdError.arithmeticError);
        vault.pull(1);

        vm.warp(uint256(type(uint64).max) - PERIOD);
        _pull(1);
        (, uint64 end) = vault.periodState();
        assertEq(end, type(uint64).max);
        assertGt(uint256(end), vm.getBlockTimestamp());
    }

    function test_Pull_TimestampBeyondUint64Reverts() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.validUntil = type(uint64).max;
        _setPolicy(p);
        uint256 beyond = uint256(type(uint64).max) + 1;
        vm.warp(beyond);
        // validUntil is a uint64, so expiry fires before the timestamp could be truncated.
        vm.prank(spender);
        vm.expectRevert(IKuraVault.SessionExpired.selector);
        vault.pull(1);
        assertEq(vault.maxPullable(), 0);
    }

    // -------------------------------------------------------------------------
    // setPolicy
    // -------------------------------------------------------------------------

    function test_SetPolicy_UpdatesAndEmits() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.spender = stranger;
        p.destination = rescue;
        p.perTxLimit = 5e6;
        p.periodLimit = 7e6;
        vm.expectEmit(true, false, false, true, address(vault));
        emit IKuraVault.PolicyUpdated(owner, p);
        _setPolicy(p);
        _assertPolicy(vault.policy(), p);

        vm.prank(spender);
        vm.expectRevert(IKuraVault.NotSpender.selector);
        vault.pull(1);
        vm.prank(stranger);
        vault.pull(5e6);
        assertEq(usdc.balanceOf(rescue), 5e6);
    }

    function test_SetPolicy_OnlyOwner() public {
        address[3] memory callers = [spender, stranger, destination];
        for (uint256 i; i < callers.length; i++) {
            vm.prank(callers[i]);
            vm.expectRevert(IKuraVault.NotOwner.selector);
            vault.setPolicy(_defaultPolicy());
        }
    }

    function test_SetPolicy_Validates() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.destination = address(vault);
        vm.prank(owner);
        vm.expectRevert(IKuraVault.InvalidDestination.selector);
        vault.setPolicy(p);

        p = _defaultPolicy();
        p.spender = address(0);
        vm.prank(owner);
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        vault.setPolicy(p);

        p = _defaultPolicy();
        p.periodDuration = 0;
        vm.prank(owner);
        vm.expectRevert(IKuraVault.InvalidPeriodDuration.selector);
        vault.setPolicy(p);

        p = _defaultPolicy();
        p.perTxLimit = p.periodLimit + 1;
        vm.prank(owner);
        vm.expectRevert(IKuraVault.InvalidLimits.selector);
        vault.setPolicy(p);
    }

    function test_SetPolicy_LoweringLimitPreservesSpentWithoutUnderflow() public {
        _pull(PER_TX);
        _pull(PER_TX);
        (uint128 spentBefore, uint64 endBefore) = vault.periodState();

        IKuraVault.Policy memory p = _defaultPolicy();
        p.perTxLimit = 50e6;
        p.periodLimit = 100e6;
        _setPolicy(p);

        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, spentBefore);
        assertEq(end, endBefore);
        assertEq(vault.currentPeriodSpent(), 200e6);
        assertEq(vault.remainingInPeriod(), 0);
        assertEq(vault.maxPullable(), 0);
        vm.prank(spender);
        vm.expectRevert(IKuraVault.ExceedsPeriodLimit.selector);
        vault.pull(1);

        vm.warp(endBefore);
        assertEq(vault.maxPullable(), 50e6);
        _pull(50e6);
    }

    function test_SetPolicy_ShorterDurationCannotResetEarly() public {
        _pull(PER_TX);
        _pull(PER_TX);
        IKuraVault.Policy memory p = _defaultPolicy();
        p.periodDuration = 1 hours;
        _setPolicy(p);

        vm.warp(T0 + 2 hours);
        assertEq(vault.currentPeriodSpent(), 200e6);
        assertEq(vault.remainingInPeriod(), 50e6);
        vm.prank(spender);
        vm.expectRevert(IKuraVault.ExceedsPeriodLimit.selector);
        vault.pull(50e6 + 1);

        vm.warp(T0 + PERIOD);
        _pull(PER_TX);
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, PER_TX);
        assertEq(end, T0 + PERIOD + 1 hours, "new duration applies on next rollover");
    }

    function test_SetPolicy_WhilePaused() public {
        vm.startPrank(owner);
        vault.pause();
        IKuraVault.Policy memory p = _defaultPolicy();
        p.perTxLimit = 1e6;
        vault.setPolicy(p);
        vm.stopPrank();
        assertEq(vault.policy().perTxLimit, 1e6);
    }

    // -------------------------------------------------------------------------
    // pause / unpause
    // -------------------------------------------------------------------------

    function test_PauseUnpause() public {
        vm.expectEmit(true, false, false, false, address(vault));
        emit IKuraVault.Paused(owner);
        vm.prank(owner);
        vault.pause();
        assertTrue(vault.paused());
        assertEq(vault.maxPullable(), 0);

        vm.prank(owner);
        vm.expectRevert(IKuraVault.AlreadyPaused.selector);
        vault.pause();

        vm.expectEmit(true, false, false, false, address(vault));
        emit IKuraVault.Unpaused(owner);
        vm.prank(owner);
        vault.unpause();
        assertFalse(vault.paused());

        vm.prank(owner);
        vm.expectRevert(IKuraVault.NotPaused.selector);
        vault.unpause();

        _pull(1);
    }

    function test_PauseUnpause_OnlyOwner() public {
        vm.prank(spender);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        vault.pause();
        vm.prank(owner);
        vault.pause();
        vm.prank(spender);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        vault.unpause();
    }

    // -------------------------------------------------------------------------
    // emergencyWithdraw
    // -------------------------------------------------------------------------

    function test_EmergencyWithdraw_UsdcWhilePaused() public {
        _pull(PER_TX);
        (uint128 spentBefore, uint64 endBefore) = vault.periodState();
        vm.startPrank(owner);
        vault.pause();
        vm.expectEmit(true, true, true, true, address(vault));
        emit IKuraVault.EmergencyWithdrawn(owner, address(usdc), rescue, VAULT_FUNDS - PER_TX);
        vault.emergencyWithdraw(address(usdc), rescue, VAULT_FUNDS - PER_TX);
        vm.stopPrank();

        assertEq(usdc.balanceOf(rescue), VAULT_FUNDS - PER_TX);
        assertEq(usdc.balanceOf(address(vault)), 0);
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, spentBefore, "period accounting untouched");
        assertEq(end, endBefore);
        assertTrue(vault.paused());
    }

    function test_EmergencyWithdraw_OtherErc20() public {
        MockUSDC other = new MockUSDC();
        other.mint(address(vault), 5e6);
        vm.prank(owner);
        vault.emergencyWithdraw(address(other), rescue, 5e6);
        assertEq(other.balanceOf(rescue), 5e6);
    }

    function test_EmergencyWithdraw_NoReturnErc20WhilePaused() public {
        NoReturnERC20 noRet = new NoReturnERC20();
        noRet.mint(address(vault), 7e6);
        vm.startPrank(owner);
        vault.pause();
        vault.emergencyWithdraw(address(noRet), rescue, 7e6);
        vm.stopPrank();
        assertEq(noRet.balanceOf(rescue), 7e6);
        assertEq(noRet.balanceOf(address(vault)), 0);
    }

    function test_EmergencyWithdraw_ForcedEthWhilePaused() public {
        new ForceEthSender{value: 1 ether}(payable(address(vault)));
        assertEq(address(vault).balance, 1 ether);

        vm.startPrank(owner);
        vault.pause();
        vm.expectEmit(true, true, true, true, address(vault));
        emit IKuraVault.EmergencyWithdrawn(owner, address(0), rescue, 1 ether);
        vault.emergencyWithdraw(address(0), rescue, 1 ether);
        vm.stopPrank();
        assertEq(rescue.balance, 1 ether);
        assertEq(address(vault).balance, 0);
    }

    function test_EmergencyWithdraw_Reverts() public {
        vm.prank(spender);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        vault.emergencyWithdraw(address(usdc), spender, 1);

        vm.startPrank(owner);
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        vault.emergencyWithdraw(address(usdc), address(0), 1);
        vm.expectRevert(IKuraVault.InvalidDestination.selector);
        vault.emergencyWithdraw(address(usdc), address(vault), 1);
        vm.expectRevert(IKuraVault.ZeroAmount.selector);
        vault.emergencyWithdraw(address(usdc), rescue, 0);
        // Asset without code is rejected by SafeERC20.
        vm.expectRevert();
        vault.emergencyWithdraw(stranger, rescue, 1);
        vm.stopPrank();
    }

    function test_EmergencyWithdraw_EthTransferFailed() public {
        new ForceEthSender{value: 1 ether}(payable(address(vault)));
        EthRejecter rejecter = new EthRejecter();
        vm.startPrank(owner);
        vm.expectRevert(IKuraVault.EthTransferFailed.selector);
        vault.emergencyWithdraw(address(0), address(rejecter), 1 ether);
        vm.expectRevert(IKuraVault.EthTransferFailed.selector);
        vault.emergencyWithdraw(address(0), rescue, 1 ether + 1);
        vm.stopPrank();
        assertEq(address(vault).balance, 1 ether);
    }

    // -------------------------------------------------------------------------
    // Plain ETH is rejected
    // -------------------------------------------------------------------------

    function test_PlainEthTransferReverts() public {
        vm.deal(stranger, 3 ether);
        vm.startPrank(stranger);
        (bool ok,) = address(vault).call{value: 1 ether}("");
        assertFalse(ok, "receive");
        (ok,) = address(vault).call{value: 1 ether}(KURA_DATA_SUFFIX);
        assertFalse(ok, "eth transfer with bare ERC-8021 suffix");
        (ok,) = address(vault).call{value: 1 ether}(hex"deadbeef");
        assertFalse(ok, "fallback");
        (ok,) = factory.implementation().call{value: 1 ether}("");
        assertFalse(ok, "implementation");
        vm.stopPrank();
        assertEq(address(vault).balance, 0);
    }

    function test_UnknownSelectorReverts() public {
        (bool ok,) = address(vault).call(hex"deadbeef");
        assertFalse(ok);
    }

    // -------------------------------------------------------------------------
    // Ownership
    // -------------------------------------------------------------------------

    function test_Ownership_TwoStepTransfer() public {
        address newOwner = makeAddr("newOwner");
        vm.expectEmit(true, true, false, false, address(vault));
        emit IKuraVault.OwnershipTransferStarted(owner, newOwner);
        vm.prank(owner);
        vault.transferOwnership(newOwner);
        assertEq(vault.owner(), owner);
        assertEq(vault.pendingOwner(), newOwner);

        // Pending owner has no rights yet.
        vm.prank(newOwner);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        vault.pause();

        vm.expectEmit(true, true, false, false, address(vault));
        emit IKuraVault.OwnershipTransferred(owner, newOwner);
        vm.prank(newOwner);
        vault.acceptOwnership();
        assertEq(vault.owner(), newOwner);
        assertEq(vault.pendingOwner(), address(0));

        vm.prank(owner);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        vault.emergencyWithdraw(address(usdc), owner, 1);
        vm.prank(newOwner);
        vault.emergencyWithdraw(address(usdc), newOwner, 1);
    }

    function test_Ownership_CancelAndOverwrite() public {
        address first = makeAddr("first");
        address second = makeAddr("second");
        vm.startPrank(owner);
        vault.transferOwnership(first);
        vault.transferOwnership(second);
        vm.stopPrank();
        assertEq(vault.pendingOwner(), second);

        vm.prank(first);
        vm.expectRevert(IKuraVault.NotPendingOwner.selector);
        vault.acceptOwnership();

        vm.expectEmit(true, true, false, false, address(vault));
        emit IKuraVault.OwnershipTransferCanceled(owner, second);
        vm.prank(owner);
        vault.cancelOwnershipTransfer();
        assertEq(vault.pendingOwner(), address(0));

        vm.prank(second);
        vm.expectRevert(IKuraVault.NotPendingOwner.selector);
        vault.acceptOwnership();

        vm.prank(owner);
        vm.expectRevert(IKuraVault.NoPendingOwner.selector);
        vault.cancelOwnershipTransfer();
    }

    function test_Ownership_Reverts() public {
        vm.prank(stranger);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        vault.transferOwnership(stranger);
        vm.prank(owner);
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        vault.transferOwnership(address(0));
        vm.prank(stranger);
        vm.expectRevert(IKuraVault.NotOwner.selector);
        vault.cancelOwnershipTransfer();
        vm.prank(stranger);
        vm.expectRevert(IKuraVault.NotPendingOwner.selector);
        vault.acceptOwnership();
    }

    function test_NoRenounceOwnership() public {
        (bool ok,) = address(vault).call(abi.encodeWithSignature("renounceOwnership()"));
        assertFalse(ok);
    }

    // -------------------------------------------------------------------------
    // Reentrancy
    // -------------------------------------------------------------------------

    function _reentrantVault() internal returns (KuraVault rv, ReentrantERC20 rt) {
        rt = new ReentrantERC20();
        KuraVaultFactory f = new KuraVaultFactory(address(rt));
        rv = KuraVault(f.createVault(owner, _defaultPolicy(), bytes32(0)));
        rt.mint(address(rv), VAULT_FUNDS);
    }

    function test_Reentrancy_TokenCallbackIntoPull() public {
        (KuraVault rv, ReentrantERC20 rt) = _reentrantVault();
        rt.setHook(address(rv), abi.encodeCall(IKuraVault.pull, (1)));
        vm.prank(spender);
        vm.expectRevert(IKuraVault.Reentrancy.selector);
        rv.pull(10e6);
        (uint128 spent,) = rv.periodState();
        assertEq(spent, 0);
    }

    function test_Reentrancy_TokenCallbackIntoEmergencyWithdraw() public {
        (KuraVault rv, ReentrantERC20 rt) = _reentrantVault();
        rt.setHook(
            address(rv), abi.encodeCall(IKuraVault.emergencyWithdraw, (address(rt), stranger, 1))
        );
        vm.prank(spender);
        vm.expectRevert(IKuraVault.Reentrancy.selector);
        rv.pull(10e6);

        rt.setHook(address(rv), abi.encodeCall(IKuraVault.pull, (1)));
        vm.prank(owner);
        vm.expectRevert(IKuraVault.Reentrancy.selector);
        rv.emergencyWithdraw(address(rt), rescue, 1);
        assertEq(rt.balanceOf(address(rv)), VAULT_FUNDS);
    }

    function test_Reentrancy_EthCallbackIntoEmergencyWithdraw() public {
        ReentrantOwner attacker = new ReentrantOwner();
        KuraVault rv = KuraVault(factory.createVault(address(attacker), _defaultPolicy(), "eth"));
        attacker.setVault(address(rv));
        new ForceEthSender{value: 2 ether}(payable(address(rv)));

        attacker.setReentry(
            abi.encodeCall(IKuraVault.emergencyWithdraw, (address(0), address(attacker), 1 ether))
        );
        attacker.execute(
            abi.encodeCall(IKuraVault.emergencyWithdraw, (address(0), address(attacker), 1 ether))
        );

        assertFalse(attacker.reentrySucceeded());
        assertEq(attacker.reentryRevert(), abi.encodeWithSelector(IKuraVault.Reentrancy.selector));
        assertEq(attacker.receiveCount(), 1);
        assertEq(address(attacker).balance, 1 ether);
        assertEq(address(rv).balance, 1 ether);
    }

    function test_Reentrancy_EthCallbackIntoPull() public {
        ReentrantOwner attacker = new ReentrantOwner();
        IKuraVault.Policy memory p = _defaultPolicy();
        p.spender = address(attacker);
        KuraVault rv = KuraVault(factory.createVault(address(attacker), p, "eth-pull"));
        attacker.setVault(address(rv));
        usdc.mint(address(rv), 10e6);
        new ForceEthSender{value: 1 ether}(payable(address(rv)));

        attacker.setReentry(abi.encodeCall(IKuraVault.pull, (1e6)));
        attacker.execute(
            abi.encodeCall(IKuraVault.emergencyWithdraw, (address(0), address(attacker), 1 ether))
        );
        assertFalse(attacker.reentrySucceeded());
        assertEq(attacker.reentryRevert(), abi.encodeWithSelector(IKuraVault.Reentrancy.selector));
        assertEq(usdc.balanceOf(destination), 0);

        // The guard unlocks again after the outer call.
        attacker.execute(abi.encodeCall(IKuraVault.pull, (1e6)));
        assertEq(usdc.balanceOf(destination), 1e6);
    }
}
