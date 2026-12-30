// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";
import {Clones} from "@openzeppelin/contracts/proxy/Clones.sol";
import {IKuraVault} from "../../src/IKuraVault.sol";
import {KuraVault} from "../../src/KuraVault.sol";
import {KuraVaultFactory} from "../../src/KuraVaultFactory.sol";
import {MockUSDC} from "../mocks/MockUSDC.sol";

abstract contract VaultTestBase is Test {
    /// @dev ERC-8021 Schema 0: "bc_gdvtjrbf" || 0x0b || 0x00 || 0x8021 x 8 (29 bytes).
    bytes internal constant KURA_DATA_SUFFIX =
        hex"62635f676476746a7262660b0080218021802180218021802180218021";

    uint256 internal constant T0 = 1_700_000_000;
    uint256 internal constant VAULT_FUNDS = 1000e6;
    uint64 internal constant PERIOD = 1 days;
    uint128 internal constant PER_TX = 100e6;
    uint128 internal constant PERIOD_LIMIT = 250e6;

    MockUSDC internal usdc;
    KuraVaultFactory internal factory;
    KuraVault internal vault;

    address internal owner = makeAddr("owner");
    address internal spender = makeAddr("spender");
    address internal destination = makeAddr("destination");
    address internal stranger = makeAddr("stranger");
    address internal rescue = makeAddr("rescue");

    function setUp() public virtual {
        vm.warp(T0);
        usdc = new MockUSDC();
        factory = new KuraVaultFactory(address(usdc));
        vault = KuraVault(factory.createVault(owner, _defaultPolicy(), bytes32(0)));
        usdc.mint(address(vault), VAULT_FUNDS);
    }

    function _defaultPolicy() internal view returns (IKuraVault.Policy memory) {
        return IKuraVault.Policy({
            spender: spender,
            periodDuration: PERIOD,
            destination: destination,
            validUntil: uint64(vm.getBlockTimestamp() + 30 days),
            perTxLimit: PER_TX,
            periodLimit: PERIOD_LIMIT
        });
    }

    /// @dev Bare clone of the sealed implementation, for exercising `initialize` directly.
    function _rawClone() internal returns (KuraVault) {
        return KuraVault(Clones.clone(factory.implementation()));
    }

    function _pull(uint256 amount) internal {
        vm.prank(spender);
        vault.pull(amount);
    }

    function _setPolicy(IKuraVault.Policy memory p) internal {
        vm.prank(owner);
        vault.setPolicy(p);
    }

    function _assertPolicy(IKuraVault.Policy memory a, IKuraVault.Policy memory b) internal pure {
        assertEq(a.spender, b.spender, "spender");
        assertEq(a.periodDuration, b.periodDuration, "periodDuration");
        assertEq(a.destination, b.destination, "destination");
        assertEq(a.validUntil, b.validUntil, "validUntil");
        assertEq(a.perTxLimit, b.perTxLimit, "perTxLimit");
        assertEq(a.periodLimit, b.periodLimit, "periodLimit");
    }

    function _withSuffix(bytes memory data) internal pure returns (bytes memory) {
        return abi.encodePacked(data, KURA_DATA_SUFFIX);
    }
}
