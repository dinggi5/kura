// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {IKuraVault} from "../src/IKuraVault.sol";
import {KuraVault} from "../src/KuraVault.sol";
import {KuraVaultFactory} from "../src/KuraVaultFactory.sol";
import {VaultTestBase} from "./utils/VaultTestBase.sol";
import {ForceEthSender} from "./mocks/ForceEthSender.sol";

/// @notice Every state-changing entry point must accept calldata carrying the 29-byte
///         ERC-8021 Schema 0 attribution suffix and behave exactly as without it.
contract KuraVaultErc8021Test is VaultTestBase {
    bytes16 internal constant MARKER = 0x80218021802180218021802180218021;

    function _callSuffixed(address caller, address target, bytes memory data)
        internal
        returns (bytes memory)
    {
        bytes memory full = _withSuffix(data);
        assertEq(full.length, data.length + 29);
        vm.prank(caller);
        (bool ok, bytes memory ret) = target.call(full);
        assertTrue(ok, "suffixed call failed");
        return ret;
    }

    function test_Suffix_MatchesSchema0Layout() public pure {
        assertEq(KURA_DATA_SUFFIX.length, 29);
        assertEq(KURA_DATA_SUFFIX, abi.encodePacked("bc_gdvtjrbf", uint8(11), uint8(0x00), MARKER));
    }

    function test_Suffix_CreateVault() public {
        bytes32 salt = "suffix";
        address predicted = factory.predictVaultAddress(stranger, owner, salt);
        vm.expectEmit(true, true, true, true, address(factory));
        emit KuraVaultFactory.VaultCreated(predicted, owner, stranger, address(usdc), salt);
        bytes memory ret = _callSuffixed(
            stranger,
            address(factory),
            abi.encodeCall(KuraVaultFactory.createVault, (owner, _defaultPolicy(), salt))
        );
        assertEq(abi.decode(ret, (address)), predicted);
        assertTrue(factory.isVault(predicted));
        _assertPolicy(KuraVault(predicted).policy(), _defaultPolicy());
    }

    function test_Suffix_Pull() public {
        vm.expectEmit(true, true, false, true, address(vault));
        emit IKuraVault.Pulled(spender, destination, 40e6, 40e6, uint64(T0 + PERIOD));
        _callSuffixed(spender, address(vault), abi.encodeCall(IKuraVault.pull, (40e6)));
        assertEq(usdc.balanceOf(destination), 40e6);
        (uint128 spent,) = vault.periodState();
        assertEq(spent, 40e6);
    }

    function test_Suffix_DoesNotBypassChecks() public {
        bytes memory data = _withSuffix(abi.encodeCall(IKuraVault.pull, (1)));
        vm.prank(stranger);
        (bool ok, bytes memory ret) = address(vault).call(data);
        assertFalse(ok);
        assertEq(ret, abi.encodeWithSelector(IKuraVault.NotSpender.selector));

        data = _withSuffix(abi.encodeCall(IKuraVault.pull, (uint256(PER_TX) + 1)));
        vm.prank(spender);
        (ok, ret) = address(vault).call(data);
        assertFalse(ok);
        assertEq(ret, abi.encodeWithSelector(IKuraVault.ExceedsPerTxLimit.selector));
    }

    function test_Suffix_SetPolicy() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.perTxLimit = 1e6;
        _pull(10e6);
        (uint128 spentBefore, uint64 endBefore) = vault.periodState();
        vm.expectEmit(true, false, false, true, address(vault));
        emit IKuraVault.PolicyUpdated(owner, p);
        _callSuffixed(owner, address(vault), abi.encodeCall(IKuraVault.setPolicy, (p)));
        _assertPolicy(vault.policy(), p);
        (uint128 spent, uint64 end) = vault.periodState();
        assertEq(spent, spentBefore);
        assertEq(end, endBefore);
    }

    function test_Suffix_PauseUnpause() public {
        vm.expectEmit(true, false, false, false, address(vault));
        emit IKuraVault.Paused(owner);
        _callSuffixed(owner, address(vault), abi.encodeCall(IKuraVault.pause, ()));
        assertTrue(vault.paused());

        vm.expectEmit(true, false, false, false, address(vault));
        emit IKuraVault.Unpaused(owner);
        _callSuffixed(owner, address(vault), abi.encodeCall(IKuraVault.unpause, ()));
        assertFalse(vault.paused());
    }

    function test_Suffix_EmergencyWithdrawErc20() public {
        vm.prank(owner);
        vault.pause();
        vm.expectEmit(true, true, true, true, address(vault));
        emit IKuraVault.EmergencyWithdrawn(owner, address(usdc), rescue, VAULT_FUNDS);
        _callSuffixed(
            owner,
            address(vault),
            abi.encodeCall(IKuraVault.emergencyWithdraw, (address(usdc), rescue, VAULT_FUNDS))
        );
        assertEq(usdc.balanceOf(rescue), VAULT_FUNDS);
        assertEq(usdc.balanceOf(address(vault)), 0);
    }

    function test_Suffix_EmergencyWithdrawEth() public {
        new ForceEthSender{value: 0.5 ether}(payable(address(vault)));
        vm.expectEmit(true, true, true, true, address(vault));
        emit IKuraVault.EmergencyWithdrawn(owner, address(0), rescue, 0.5 ether);
        _callSuffixed(
            owner,
            address(vault),
            abi.encodeCall(IKuraVault.emergencyWithdraw, (address(0), rescue, 0.5 ether))
        );
        assertEq(rescue.balance, 0.5 ether);
        assertEq(address(vault).balance, 0);
    }

    function test_Suffix_OwnershipFlow() public {
        address first = makeAddr("first");
        address second = makeAddr("second");

        vm.expectEmit(true, true, false, false, address(vault));
        emit IKuraVault.OwnershipTransferStarted(owner, first);
        _callSuffixed(owner, address(vault), abi.encodeCall(IKuraVault.transferOwnership, (first)));
        assertEq(vault.pendingOwner(), first);

        vm.expectEmit(true, true, false, false, address(vault));
        emit IKuraVault.OwnershipTransferCanceled(owner, first);
        _callSuffixed(owner, address(vault), abi.encodeCall(IKuraVault.cancelOwnershipTransfer, ()));
        assertEq(vault.pendingOwner(), address(0));

        _callSuffixed(owner, address(vault), abi.encodeCall(IKuraVault.transferOwnership, (second)));
        vm.expectEmit(true, true, false, false, address(vault));
        emit IKuraVault.OwnershipTransferred(owner, second);
        _callSuffixed(second, address(vault), abi.encodeCall(IKuraVault.acceptOwnership, ()));
        assertEq(vault.owner(), second);
        assertEq(vault.pendingOwner(), address(0));
    }
}
