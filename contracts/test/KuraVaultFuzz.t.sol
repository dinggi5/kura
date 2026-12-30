// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {IKuraVault} from "../src/IKuraVault.sol";
import {KuraVault} from "../src/KuraVault.sol";
import {VaultTestBase} from "./utils/VaultTestBase.sol";

contract KuraVaultFuzzTest is VaultTestBase {
    uint256 internal constant MAX_AMOUNT = 1e15;

    function _boundedPolicy(uint128 perTx, uint128 periodLimit, uint64 duration)
        internal
        view
        returns (IKuraVault.Policy memory p)
    {
        p = _defaultPolicy();
        p.perTxLimit = uint128(bound(perTx, 0, MAX_AMOUNT));
        p.periodLimit = uint128(bound(periodLimit, p.perTxLimit, 3 * MAX_AMOUNT));
        p.periodDuration = uint64(bound(duration, 1, vault.MAX_PERIOD_DURATION()));
        p.validUntil = type(uint64).max;
    }

    /// @dev Replays a pull sequence against a reference model of the period accounting.
    function testFuzz_Pull_MatchesModel(
        uint128 perTx,
        uint128 periodLimit,
        uint64 duration,
        uint256[4] memory amounts,
        uint64[4] memory gaps
    ) public {
        IKuraVault.Policy memory p = _boundedPolicy(perTx, periodLimit, duration);
        _setPolicy(p);
        usdc.mint(address(vault), 8 * MAX_AMOUNT);

        uint256 spent;
        uint256 end;
        uint256 pulledTotal;
        for (uint256 i; i < 4; i++) {
            vm.warp(vm.getBlockTimestamp() + bound(gaps[i], 0, 2 * uint256(p.periodDuration)));
            uint256 amount = bound(amounts[i], 0, 2 * uint256(p.perTxLimit) + 1);

            uint256 curSpent = vm.getBlockTimestamp() >= end ? 0 : spent;
            uint256 curEnd =
                vm.getBlockTimestamp() >= end ? vm.getBlockTimestamp() + p.periodDuration : end;

            vm.prank(spender);
            if (amount == 0) {
                vm.expectRevert(IKuraVault.ZeroAmount.selector);
                vault.pull(amount);
            } else if (amount > p.perTxLimit) {
                vm.expectRevert(IKuraVault.ExceedsPerTxLimit.selector);
                vault.pull(amount);
            } else if (curSpent + amount > p.periodLimit) {
                vm.expectRevert(IKuraVault.ExceedsPeriodLimit.selector);
                vault.pull(amount);
            } else {
                vault.pull(amount);
                assertGt(curEnd, vm.getBlockTimestamp(), "period ends in the future");
                spent = curSpent + amount;
                end = curEnd;
                pulledTotal += amount;
            }

            (uint128 s, uint64 e) = vault.periodState();
            assertEq(s, spent, "spent");
            assertEq(e, end, "end");
            assertLe(s, p.periodLimit, "period limit");
        }
        assertEq(usdc.balanceOf(destination), pulledTotal);
    }

    function testFuzz_Pull_PeriodEndAlwaysInFuture(uint64 duration, uint256 startOffset) public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.periodDuration = uint64(bound(duration, 1, vault.MAX_PERIOD_DURATION()));
        p.validUntil = type(uint64).max;
        _setPolicy(p);
        vm.warp(bound(startOffset, T0, uint256(type(uint64).max) - p.periodDuration));
        _pull(1);
        (, uint64 end) = vault.periodState();
        assertGt(uint256(end), vm.getBlockTimestamp());
        assertEq(uint256(end), vm.getBlockTimestamp() + p.periodDuration);
    }

    function testFuzz_Rollover_Boundary(uint64 duration, uint256 amount, uint256 offset) public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.periodDuration = uint64(bound(duration, 1, vault.MAX_PERIOD_DURATION()));
        p.validUntil = type(uint64).max;
        _setPolicy(p);
        amount = bound(amount, 1, PER_TX);
        _pull(amount);

        offset = bound(offset, 0, 2 * uint256(p.periodDuration));
        vm.warp(T0 + offset);
        uint256 expected = offset >= p.periodDuration ? 0 : amount;
        assertEq(vault.currentPeriodSpent(), expected);
        assertEq(vault.remainingInPeriod(), PERIOD_LIMIT - expected);
    }

    function testFuzz_SetPolicy_PreservesPeriodState(
        uint256 pulled,
        uint128 perTx,
        uint128 periodLimit,
        uint64 duration,
        uint256 warpBy
    ) public {
        pulled = bound(pulled, 1, PER_TX);
        _pull(pulled);
        vm.warp(vm.getBlockTimestamp() + bound(warpBy, 0, 2 days));
        (uint128 spentBefore, uint64 endBefore) = vault.periodState();

        IKuraVault.Policy memory p = _boundedPolicy(perTx, periodLimit, duration);
        _setPolicy(p);

        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, spentBefore, "spent preserved");
        assertEq(end, endBefore, "end preserved");

        uint256 active = vm.getBlockTimestamp() >= end ? 0 : spent;
        assertEq(vault.currentPeriodSpent(), active);
        uint256 remaining = p.periodLimit > active ? p.periodLimit - active : 0;
        assertEq(vault.remainingInPeriod(), remaining, "no underflow");
    }

    function testFuzz_SetPolicy_CumulativePreservation(uint128[3] memory limits, uint64[3] memory d)
        public
    {
        _pull(PER_TX);
        (uint128 spent0, uint64 end0) = vault.periodState();
        for (uint256 i; i < 3; i++) {
            _setPolicy(_boundedPolicy(limits[i], limits[(i + 1) % 3], d[i]));
            (uint128 s, uint64 e) = vault.periodState();
            assertEq(s, spent0);
            assertEq(e, end0);
        }
    }

    /// @dev maxPullable() is exactly the largest amount pull() would accept right now.
    function testFuzz_Views_MatchPull(
        uint128 perTx,
        uint128 periodLimit,
        uint256 balance,
        uint256 prePull,
        uint256 warpBy,
        uint64 validFor,
        bool pauseIt
    ) public {
        IKuraVault.Policy memory p = _boundedPolicy(perTx, periodLimit, PERIOD);
        p.validUntil = uint64(vm.getBlockTimestamp() + bound(validFor, 0, 4 days));
        _setPolicy(p);
        vm.prank(owner);
        vault.emergencyWithdraw(address(usdc), rescue, VAULT_FUNDS);
        usdc.mint(address(vault), bound(balance, 0, 4 * MAX_AMOUNT));

        prePull = bound(prePull, 0, p.perTxLimit);
        if (prePull > 0 && prePull <= usdc.balanceOf(address(vault))) _pull(prePull);
        vm.warp(vm.getBlockTimestamp() + bound(warpBy, 0, 3 days));
        if (pauseIt) {
            vm.prank(owner);
            vault.pause();
        }

        uint256 spentNow = vault.currentPeriodSpent();
        assertEq(vault.remainingInPeriod(), p.periodLimit > spentNow ? p.periodLimit - spentNow : 0);

        uint256 m = vault.maxPullable();
        uint256 destBefore = usdc.balanceOf(destination);
        uint256 snap = vm.snapshotState();
        if (m > 0) {
            _pull(m);
            assertEq(usdc.balanceOf(destination) - destBefore, m);
            vm.revertToState(snap);
        }
        vm.prank(spender);
        vm.expectRevert();
        vault.pull(m + 1);
    }

    function testFuzz_PullWithSuffix(uint256 amount) public {
        amount = bound(amount, 1, PER_TX);
        vm.prank(spender);
        (bool ok,) = address(vault).call(_withSuffix(abi.encodeCall(IKuraVault.pull, (amount))));
        assertTrue(ok);
        assertEq(usdc.balanceOf(destination), amount);
        (uint128 spent,) = vault.periodState();
        assertEq(spent, amount);
    }

    function testFuzz_PullWithArbitraryTrailingBytes(uint256 amount, bytes calldata extra) public {
        amount = bound(amount, 1, PER_TX);
        vm.prank(spender);
        (bool ok,) =
            address(vault).call(abi.encodePacked(abi.encodeCall(IKuraVault.pull, (amount)), extra));
        assertTrue(ok);
        assertEq(usdc.balanceOf(destination), amount);
    }

    function testFuzz_OnlySpenderCanPull(address caller, uint256 amount) public {
        vm.assume(caller != spender);
        vm.prank(caller);
        vm.expectRevert(IKuraVault.NotSpender.selector);
        vault.pull(bound(amount, 1, PER_TX));
    }

    function testFuzz_PredictAddress(address deployer, address vaultOwner, bytes32 salt) public {
        vm.assume(vaultOwner != address(0));
        address predicted = factory.predictVaultAddress(deployer, vaultOwner, salt);
        vm.assume(predicted.code.length == 0);
        vm.prank(deployer);
        address created = factory.createVault(vaultOwner, _defaultPolicy(), salt);
        assertEq(created, predicted);
        assertTrue(factory.isVault(created));
        assertEq(KuraVault(created).owner(), vaultOwner);
    }

    function testFuzz_InitValidation(IKuraVault.Policy memory p) public {
        KuraVault clone = _rawClone();
        if (p.spender == address(0) || p.destination == address(0)) {
            vm.expectRevert(IKuraVault.ZeroAddress.selector);
        } else if (p.destination == address(clone)) {
            vm.expectRevert(IKuraVault.InvalidDestination.selector);
        } else if (p.periodDuration == 0 || p.periodDuration > 365 days) {
            vm.expectRevert(IKuraVault.InvalidPeriodDuration.selector);
        } else if (p.perTxLimit > p.periodLimit) {
            vm.expectRevert(IKuraVault.InvalidLimits.selector);
        }
        clone.initialize(owner, address(usdc), p);
    }

    function testFuzz_EmergencyWithdraw_AlwaysAvailable(
        uint256 amount,
        uint256 warpBy,
        bool pauseIt,
        bool expireIt
    ) public {
        amount = bound(amount, 1, VAULT_FUNDS);
        if (expireIt) vm.warp(uint256(_defaultPolicy().validUntil) + 1);
        vm.warp(vm.getBlockTimestamp() + bound(warpBy, 0, 365 days));
        vm.startPrank(owner);
        if (pauseIt) vault.pause();
        vault.emergencyWithdraw(address(usdc), rescue, amount);
        vm.stopPrank();
        assertEq(usdc.balanceOf(rescue), amount);
    }
}
