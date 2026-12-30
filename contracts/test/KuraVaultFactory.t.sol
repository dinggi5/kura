// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Errors} from "@openzeppelin/contracts/utils/Errors.sol";
import {IKuraVault} from "../src/IKuraVault.sol";
import {KuraVault} from "../src/KuraVault.sol";
import {KuraVaultFactory} from "../src/KuraVaultFactory.sol";
import {VaultTestBase} from "./utils/VaultTestBase.sol";

contract KuraVaultFactoryTest is VaultTestBase {
    bytes32 internal constant SALT = keccak256("kura");

    function test_Constructor_SetsState() public view {
        assertEq(factory.usdc(), address(usdc));
        address impl = factory.implementation();
        assertGt(impl.code.length, 0);
        assertEq(KuraVault(impl).owner(), address(0));
        assertEq(KuraVault(impl).token(), address(0));
        assertFalse(factory.isVault(impl));
    }

    function test_Constructor_RevertsOnZeroUsdc() public {
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        new KuraVaultFactory(address(0));
    }

    function test_Constructor_RevertsOnEoaUsdc() public {
        vm.expectRevert(IKuraVault.InvalidToken.selector);
        new KuraVaultFactory(stranger);
    }

    function test_Implementation_CannotBeInitialized() public {
        KuraVault impl = KuraVault(factory.implementation());
        IKuraVault.Policy memory p = _defaultPolicy();
        vm.prank(stranger);
        vm.expectRevert(IKuraVault.AlreadyInitialized.selector);
        impl.initialize(stranger, address(usdc), p);
    }

    function test_CreateVault_MatchesPrediction() public {
        address predicted = factory.predictVaultAddress(stranger, owner, SALT);
        assertEq(predicted.code.length, 0);

        vm.expectEmit(true, true, true, true, address(factory));
        emit KuraVaultFactory.VaultCreated(predicted, owner, stranger, address(usdc), SALT);
        vm.prank(stranger);
        address created = factory.createVault(owner, _defaultPolicy(), SALT);

        assertEq(created, predicted);
        assertTrue(factory.isVault(created));
        assertEq(KuraVault(created).owner(), owner);
        assertEq(KuraVault(created).token(), address(usdc));
        _assertPolicy(KuraVault(created).policy(), _defaultPolicy());
    }

    function test_CreateVault_IsEip1167Clone() public view {
        bytes memory expected = abi.encodePacked(
            hex"363d3d373d3d3d363d73", factory.implementation(), hex"5af43d82803e903d91602b57fd5bf3"
        );
        assertEq(address(vault).code, expected);
        assertEq(address(vault).code.length, 45);
    }

    function test_CreateVault_SaltDerivation() public view {
        bytes32 salt = keccak256(abi.encode(stranger, owner, address(usdc), SALT));
        bytes32 initHash = keccak256(
            abi.encodePacked(
                hex"3d602d80600a3d3981f3363d3d373d3d3d363d73",
                factory.implementation(),
                hex"5af43d82803e903d91602b57fd5bf3"
            )
        );
        address expected = address(
            uint160(
                uint256(keccak256(abi.encodePacked(bytes1(0xff), address(factory), salt, initHash)))
            )
        );
        assertEq(factory.predictVaultAddress(stranger, owner, SALT), expected);
    }

    function test_IsVault_FalseForOthers() public view {
        assertTrue(factory.isVault(address(vault)));
        assertFalse(factory.isVault(stranger));
        assertFalse(factory.isVault(address(factory)));
        assertFalse(factory.isVault(factory.predictVaultAddress(stranger, owner, SALT)));
    }

    function test_CreateVault_SameSaltReverts() public {
        vm.startPrank(stranger);
        factory.createVault(owner, _defaultPolicy(), SALT);
        vm.expectRevert(Errors.FailedDeployment.selector);
        factory.createVault(owner, _defaultPolicy(), SALT);
        vm.stopPrank();
    }

    function test_CreateVault_FrontRunCannotSquatAddress() public {
        address victim = makeAddr("victim");
        address attacker = makeAddr("attacker");
        address predicted = factory.predictVaultAddress(victim, victim, SALT);

        // Same owner and salt from a different caller land elsewhere.
        IKuraVault.Policy memory evil = _defaultPolicy();
        evil.spender = attacker;
        evil.destination = attacker;
        vm.prank(attacker);
        address squat = factory.createVault(victim, evil, SALT);
        assertTrue(squat != predicted);
        assertEq(predicted.code.length, 0);

        vm.prank(victim);
        address created = factory.createVault(victim, _defaultPolicy(), SALT);
        assertEq(created, predicted);
        assertEq(KuraVault(created).policy().spender, spender);
    }

    function test_CreateVault_DistinctInputsDistinctAddresses() public view {
        address a = factory.predictVaultAddress(stranger, owner, SALT);
        assertTrue(a != factory.predictVaultAddress(owner, owner, SALT), "deployer");
        assertTrue(a != factory.predictVaultAddress(stranger, stranger, SALT), "owner");
        assertTrue(a != factory.predictVaultAddress(stranger, owner, bytes32(0)), "salt");
    }

    function test_CreateVault_InvalidPolicyDeploysNothing() public {
        IKuraVault.Policy memory p = _defaultPolicy();
        p.perTxLimit = p.periodLimit + 1;
        address predicted = factory.predictVaultAddress(stranger, owner, SALT);
        vm.prank(stranger);
        vm.expectRevert(IKuraVault.InvalidLimits.selector);
        factory.createVault(owner, p, SALT);
        assertEq(predicted.code.length, 0);
        assertFalse(factory.isVault(predicted));

        vm.prank(stranger);
        vm.expectRevert(IKuraVault.ZeroAddress.selector);
        factory.createVault(address(0), _defaultPolicy(), SALT);
    }
}
