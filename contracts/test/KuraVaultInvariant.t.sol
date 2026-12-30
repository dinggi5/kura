// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";
import {CommonBase} from "forge-std/Base.sol";
import {StdCheats} from "forge-std/StdCheats.sol";
import {StdUtils} from "forge-std/StdUtils.sol";
import {IKuraVault} from "../src/IKuraVault.sol";
import {KuraVault} from "../src/KuraVault.sol";
import {KuraVaultFactory} from "../src/KuraVaultFactory.sol";
import {MockUSDC} from "./mocks/MockUSDC.sol";

/// @dev Drives the vault through every role while tracking a reference model. Each action
///      predicts its own outcome and never reverts, so `fail_on_revert = true` holds.
contract VaultHandler is CommonBase, StdCheats, StdUtils {
    KuraVault public immutable vault;
    MockUSDC public immutable usdc;

    address[2] public spenders;
    address[2] public dests;
    address[2] public owners;
    address public immutable rescue;

    uint256 public ghostDeposited;
    uint256 public ghostPulled;
    uint256 public ghostEmergencyOut;
    uint256 public ghostEthForced;
    uint256 public ghostEthRescued;
    mapping(address => uint256) public ghostPulledTo;

    uint256 public ghostSpent;
    uint256 public ghostEnd;

    uint256 public ghostUnexpectedPull;
    uint256 public ghostPullWhileBlocked;
    uint256 public ghostPerTxViolations;
    uint256 public ghostPeriodViolations;
    uint256 public ghostWrongDestination;
    uint256 public ghostAdminFailures;
    uint256 public ghostEmergencyFailures;
    uint256 public ghostUnauthorizedAdminSucceeded;

    constructor(
        KuraVault vault_,
        MockUSDC usdc_,
        address[2] memory spenders_,
        address[2] memory dests_,
        address[2] memory owners_,
        address rescue_,
        uint256 initialFunds
    ) {
        vault = vault_;
        usdc = usdc_;
        spenders = spenders_;
        dests = dests_;
        owners = owners_;
        rescue = rescue_;
        ghostDeposited = initialFunds;
    }

    function deposit(uint256 amount) external {
        amount = bound(amount, 0, 1e12);
        usdc.mint(address(vault), amount);
        ghostDeposited += amount;
    }

    function warp(uint256 secs) external {
        vm.warp(vm.getBlockTimestamp() + bound(secs, 0, 3 days));
    }

    function pull(uint256 amountSeed, uint256 callerSeed) external {
        IKuraVault.Policy memory p = vault.policy();
        address caller = callerSeed % 5 == 0 ? spenders[callerSeed % 2] : p.spender;
        uint256 amount = bound(amountSeed, 0, uint256(p.perTxLimit) * 2 + 1);

        bool blocked = vault.paused() || vm.getBlockTimestamp() > p.validUntil;
        bool rolled = vm.getBlockTimestamp() >= ghostEnd;
        uint256 curSpent = rolled ? 0 : ghostSpent;
        uint256 curEnd = rolled ? vm.getBlockTimestamp() + p.periodDuration : ghostEnd;
        bool expectOk = !blocked && caller == p.spender && amount != 0 && amount <= p.perTxLimit
            && curSpent + amount <= p.periodLimit && amount <= usdc.balanceOf(address(vault));
        uint256 destBefore = usdc.balanceOf(p.destination);

        vm.prank(caller);
        try vault.pull(amount) {
            if (!expectOk) ghostUnexpectedPull++;
            if (blocked) ghostPullWhileBlocked++;
            if (amount > p.perTxLimit) ghostPerTxViolations++;
            if (curSpent + amount > p.periodLimit) ghostPeriodViolations++;
            if (usdc.balanceOf(p.destination) != destBefore + amount) ghostWrongDestination++;
            ghostSpent = curSpent + amount;
            ghostEnd = curEnd;
            ghostPulled += amount;
            ghostPulledTo[p.destination] += amount;
        } catch {
            if (expectOk) ghostUnexpectedPull++;
        }
    }

    function setPolicy(
        uint256 seed,
        uint64 duration,
        uint256 validSeed,
        uint128 perTx,
        uint128 periodLimit
    ) external {
        IKuraVault.Policy memory p;
        p.spender = spenders[seed % 2];
        p.destination = dests[(seed >> 1) % 2];
        p.periodDuration = uint64(bound(duration, 1, 30 days));
        uint256 mode = (seed >> 2) % 4;
        if (mode == 0) {
            p.validUntil = 0;
        } else if (mode == 1) {
            p.validUntil = type(uint64).max;
        } else {
            p.validUntil = uint64(
                bound(validSeed, vm.getBlockTimestamp() - 1 days, vm.getBlockTimestamp() + 10 days)
            );
        }
        p.perTxLimit = uint128(bound(perTx, 0, 1e9));
        p.periodLimit = uint128(bound(periodLimit, p.perTxLimit, 3e9));

        vm.prank(vault.owner());
        try vault.setPolicy(p) {}
        catch {
            ghostAdminFailures++;
        }
    }

    function togglePause() external {
        bool wasPaused = vault.paused();
        vm.prank(vault.owner());
        if (wasPaused) {
            try vault.unpause() {}
            catch {
                ghostAdminFailures++;
            }
        } else {
            try vault.pause() {}
            catch {
                ghostAdminFailures++;
            }
        }
    }

    function emergencyWithdraw(uint256 amountSeed) external {
        uint256 bal = usdc.balanceOf(address(vault));
        if (bal == 0) return;
        uint256 amount = bound(amountSeed, 1, bal);
        vm.prank(vault.owner());
        try vault.emergencyWithdraw(address(usdc), rescue, amount) {
            ghostEmergencyOut += amount;
        } catch {
            ghostEmergencyFailures++;
        }
    }

    function forceEth(uint256 amountSeed) external {
        uint256 amount = bound(amountSeed, 1, 10 ether);
        vm.deal(address(vault), address(vault).balance + amount);
        ghostEthForced += amount;
    }

    function rescueEth(uint256 amountSeed) external {
        uint256 bal = address(vault).balance;
        if (bal == 0) return;
        uint256 amount = bound(amountSeed, 1, bal);
        vm.prank(vault.owner());
        try vault.emergencyWithdraw(address(0), rescue, amount) {
            ghostEthRescued += amount;
        } catch {
            ghostEmergencyFailures++;
        }
    }

    function startOwnershipTransfer(uint256 seed) external {
        address current = vault.owner();
        address candidate = seed % 2 == 0 ? owners[0] : owners[1];
        if (candidate == current) candidate = current == owners[0] ? owners[1] : owners[0];
        vm.prank(current);
        try vault.transferOwnership(candidate) {}
        catch {
            ghostAdminFailures++;
        }
    }

    function cancelOwnershipTransfer() external {
        if (vault.pendingOwner() == address(0)) return;
        vm.prank(vault.owner());
        try vault.cancelOwnershipTransfer() {}
        catch {
            ghostAdminFailures++;
        }
    }

    function acceptOwnership() external {
        address pending = vault.pendingOwner();
        if (pending == address(0)) return;
        vm.prank(pending);
        try vault.acceptOwnership() {}
        catch {
            ghostAdminFailures++;
        }
    }

    function probePendingOwnerBlocked() external {
        address pending = vault.pendingOwner();
        if (pending == address(0) || pending == vault.owner()) return;
        bool isPaused = vault.paused();
        vm.prank(pending);
        if (isPaused) {
            try vault.unpause() {
                ghostUnauthorizedAdminSucceeded++;
            } catch {}
        } else {
            try vault.pause() {
                ghostUnauthorizedAdminSucceeded++;
            } catch {}
        }
    }
}

contract KuraVaultInvariantTest is Test {
    uint256 internal constant FUNDS = 1000e6;

    MockUSDC internal usdc;
    KuraVault internal vault;
    VaultHandler internal handler;
    address internal rescue = makeAddr("rescue");
    address[2] internal spenders = [makeAddr("spenderA"), makeAddr("spenderB")];
    address[2] internal dests = [makeAddr("destA"), makeAddr("destB")];
    address[2] internal owners = [makeAddr("ownerA"), makeAddr("ownerB")];

    function setUp() public {
        vm.warp(1_700_000_000);
        usdc = new MockUSDC();
        KuraVaultFactory factory = new KuraVaultFactory(address(usdc));
        IKuraVault.Policy memory p = IKuraVault.Policy({
            spender: spenders[0],
            periodDuration: 1 days,
            destination: dests[0],
            validUntil: uint64(vm.getBlockTimestamp() + 30 days),
            perTxLimit: 100e6,
            periodLimit: 250e6
        });
        vault = KuraVault(factory.createVault(owners[0], p, bytes32(0)));
        usdc.mint(address(vault), FUNDS);

        handler = new VaultHandler(vault, usdc, spenders, dests, owners, rescue, FUNDS);
        targetContract(address(handler));
    }

    function invariant_FundsConserved() public view {
        assertEq(
            usdc.balanceOf(address(vault)),
            handler.ghostDeposited() - handler.ghostPulled() - handler.ghostEmergencyOut()
        );
        assertEq(rescue.balance, handler.ghostEthRescued());
        assertEq(address(vault).balance, handler.ghostEthForced() - handler.ghostEthRescued());
    }

    function invariant_RecipientsFixed() public view {
        assertEq(usdc.balanceOf(dests[0]), handler.ghostPulledTo(dests[0]));
        assertEq(usdc.balanceOf(dests[1]), handler.ghostPulledTo(dests[1]));
        assertEq(usdc.balanceOf(dests[0]) + usdc.balanceOf(dests[1]), handler.ghostPulled());
        assertEq(usdc.balanceOf(rescue), handler.ghostEmergencyOut());
        assertEq(usdc.balanceOf(spenders[0]) + usdc.balanceOf(spenders[1]), 0);
        assertEq(handler.ghostWrongDestination(), 0);
    }

    function invariant_LimitsEnforced() public view {
        assertEq(handler.ghostPerTxViolations(), 0);
        assertEq(handler.ghostPeriodViolations(), 0);
        assertEq(handler.ghostUnexpectedPull(), 0);
    }

    function invariant_PeriodStateMatchesModel() public view {
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, handler.ghostSpent(), "setPolicy must not touch spent");
        assertEq(end, handler.ghostEnd(), "setPolicy must not touch end");
        if (end != 0) assertGt(spent, 0);
    }

    function invariant_NoPullWhilePausedOrExpired() public view {
        assertEq(handler.ghostPullWhileBlocked(), 0);
        if (vault.paused() || vm.getBlockTimestamp() > vault.policy().validUntil) {
            assertEq(vault.maxPullable(), 0);
        }
    }

    function invariant_OwnerAndPolicyValid() public view {
        address o = vault.owner();
        address pending = vault.pendingOwner();
        assertTrue(o != address(0));
        assertTrue(o == owners[0] || o == owners[1]);
        assertTrue(pending == address(0) || pending == owners[0] || pending == owners[1]);
        assertEq(handler.ghostUnauthorizedAdminSucceeded(), 0);
        assertEq(vault.token(), address(usdc));

        IKuraVault.Policy memory p = vault.policy();
        assertTrue(p.spender != address(0));
        assertTrue(p.destination != address(0) && p.destination != address(vault));
        assertGt(p.periodDuration, 0);
        assertLe(p.periodDuration, vault.MAX_PERIOD_DURATION());
        assertLe(p.perTxLimit, p.periodLimit);
    }

    function invariant_ViewsConsistent() public view {
        IKuraVault.Policy memory p = vault.policy();
        uint256 m = vault.maxPullable();
        assertLe(m, p.perTxLimit);
        assertLe(m, vault.remainingInPeriod());
        assertLe(m, usdc.balanceOf(address(vault)));
        assertLe(vault.remainingInPeriod(), p.periodLimit);
    }

    function invariant_EmergencyWithdrawAlwaysAvailable() public {
        assertEq(handler.ghostEmergencyFailures(), 0);
        assertEq(handler.ghostAdminFailures(), 0);

        uint256 bal = usdc.balanceOf(address(vault));
        if (bal == 0) return;
        uint256 snap = vm.snapshotState();
        vm.prank(vault.owner());
        vault.emergencyWithdraw(address(usdc), rescue, bal);
        assertEq(usdc.balanceOf(address(vault)), 0);
        vm.revertToState(snap);
    }
}
