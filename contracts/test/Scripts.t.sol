// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";
import {KuraVaultFactory} from "../src/KuraVaultFactory.sol";
import {DeployKuraVaultFactory} from "../script/DeployKuraVaultFactory.s.sol";
import {SmokeBaseSepolia} from "../script/SmokeBaseSepolia.s.sol";
import {MockUSDC} from "./mocks/MockUSDC.sol";

/// @notice Runs the deployment and smoke scripts against local mocks posing as Base chains.
contract ScriptsTest is Test {
    address internal constant USDC_BASE_SEPOLIA = 0x036CbD53842c5426634e7929541eC2318f3dCF7e;
    address internal constant USDC_BASE = 0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913;

    function test_Deploy_PicksBaseSepoliaUsdc() public {
        vm.chainId(84532);
        vm.etch(USDC_BASE_SEPOLIA, address(new MockUSDC()).code);
        KuraVaultFactory factory =
            new DeployKuraVaultFactory().deploy(address(0), bytes32(uint256(1)));
        assertEq(factory.usdc(), USDC_BASE_SEPOLIA);
        assertGt(factory.implementation().code.length, 0);
    }

    function test_Deploy_PicksBaseMainnetUsdc() public {
        vm.chainId(8453);
        vm.etch(USDC_BASE, address(new MockUSDC()).code);
        KuraVaultFactory factory =
            new DeployKuraVaultFactory().deploy(address(0), bytes32(uint256(2)));
        assertEq(factory.usdc(), USDC_BASE);
        assertGt(factory.implementation().code.length, 0);
    }

    function test_Deploy_UsesExplicitUsdcOverride() public {
        vm.chainId(1);
        MockUSDC custom = new MockUSDC();
        KuraVaultFactory factory =
            new DeployKuraVaultFactory().deploy(address(custom), bytes32(uint256(3)));
        assertEq(factory.usdc(), address(custom));
    }

    function test_Deploy_RevertsOnUnknownChain() public {
        vm.chainId(1);
        DeployKuraVaultFactory deployer = new DeployKuraVaultFactory();
        vm.expectRevert(abi.encodeWithSelector(DeployKuraVaultFactory.UnsupportedChain.selector, 1));
        deployer.deploy(address(0), bytes32(0));
    }

    function test_Smoke_RevertsOnWrongChain() public {
        vm.chainId(8453);
        SmokeBaseSepolia smokeScript = new SmokeBaseSepolia();
        vm.expectRevert(abi.encodeWithSelector(SmokeBaseSepolia.WrongChain.selector, 8453));
        smokeScript.smoke(KuraVaultFactory(address(0)), bytes32(0), 0);
    }

    function test_Smoke_FullFlowWithPrivateKey() public {
        vm.chainId(84532);
        vm.warp(1_700_000_000);
        (address me, uint256 pk) = makeAddrAndKey("smoke");
        MockUSDC usdc = new MockUSDC();
        KuraVaultFactory factory = new KuraVaultFactory(address(usdc));
        usdc.mint(me, 1e6);
        vm.deal(me, 1 ether);

        new SmokeBaseSepolia().smoke(factory, bytes32("smoke-pk"), pk);

        address vault = factory.predictVaultAddress(me, me, bytes32("smoke-pk"));
        assertTrue(factory.isVault(vault));
        assertEq(usdc.balanceOf(vault), 0);
        assertEq(usdc.balanceOf(me), 1e6);
    }

    function test_Smoke_FullFlowWithoutPrivateKey() public {
        vm.chainId(84532);
        vm.warp(1_700_000_000);
        MockUSDC usdc = new MockUSDC();
        KuraVaultFactory factory = new KuraVaultFactory(address(usdc));
        // Without a privateKey argument, vm.startBroadcast() uses tx.origin in forge tests
        // (and the active --account/--private-key/--ledger signer in `forge script`).
        address signer = tx.origin;
        usdc.mint(signer, 1e6);
        vm.deal(signer, 1 ether);

        new SmokeBaseSepolia().smoke(factory, bytes32("smoke-no-pk"), 0);

        address vault = factory.predictVaultAddress(signer, signer, bytes32("smoke-no-pk"));
        assertTrue(factory.isVault(vault));
        assertEq(usdc.balanceOf(vault), 0);
        assertEq(usdc.balanceOf(signer), 1e6);
    }
}
