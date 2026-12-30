// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Script, console2} from "forge-std/Script.sol";
import {KuraVaultFactory} from "../src/KuraVaultFactory.sol";

/// @notice Deploys KuraVaultFactory through the CREATE2 deployer so the address is
///         reproducible for the same salt, bytecode, and USDC address.
/// @dev Env: USDC_ADDRESS (optional, auto-selected on Base), DEPLOY_SALT (optional, bytes32).
contract DeployKuraVaultFactory is Script {
    address internal constant USDC_BASE_SEPOLIA = 0x036CbD53842c5426634e7929541eC2318f3dCF7e;
    address internal constant USDC_BASE = 0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913;

    error UnsupportedChain(uint256 chainId);

    function run() external returns (KuraVaultFactory factory) {
        address usdc = vm.envOr("USDC_ADDRESS", address(0));
        bytes32 deploySalt = vm.envOr("DEPLOY_SALT", bytes32(0));
        return deploy(usdc, deploySalt);
    }

    function deploy(address usdc, bytes32 deploySalt) public returns (KuraVaultFactory factory) {
        if (usdc == address(0)) usdc = _defaultUsdc();

        vm.startBroadcast();
        factory = new KuraVaultFactory{salt: deploySalt}(usdc);
        vm.stopBroadcast();

        console2.log("chainId", block.chainid);
        console2.log("usdc", usdc);
        console2.log("factory", address(factory));
        console2.log("implementation", factory.implementation());
    }

    function _defaultUsdc() internal view returns (address) {
        if (block.chainid == 84532) return USDC_BASE_SEPOLIA;
        if (block.chainid == 8453) return USDC_BASE;
        revert UnsupportedChain(block.chainid);
    }
}
