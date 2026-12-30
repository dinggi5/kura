// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Script, console2} from "forge-std/Script.sol";
import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {IKuraVault} from "../src/IKuraVault.sol";
import {KuraVaultFactory} from "../src/KuraVaultFactory.sol";

/// @notice End-to-end smoke run on Base Sepolia against a deployed factory. Every broadcast
///         call carries the 29-byte ERC-8021 attribution suffix; expected reverts are checked
///         as local dry-runs and never broadcast.
/// @dev Env: FACTORY_ADDRESS (required), SMOKE_SALT (optional bytes32),
///      PRIVATE_KEY (optional; otherwise pass --account, --private-key, or --ledger to forge).
///      The broadcaster needs ~0.2 test USDC and a little Base Sepolia ETH.
contract SmokeBaseSepolia is Script {
    bytes internal constant KURA_DATA_SUFFIX =
        hex"62635f676476746a7262660b0080218021802180218021802180218021";

    uint128 internal constant PER_TX = 100_000; // 0.10 USDC
    uint128 internal constant PERIOD_LIMIT = 150_000; // 0.15 USDC
    uint256 internal constant DEPOSIT = 200_000; // 0.20 USDC

    error WrongChain(uint256 chainId);
    error SmokeFailed(string step);

    address internal me;
    uint256 internal pk;

    function run() external {
        KuraVaultFactory factory = KuraVaultFactory(vm.envAddress("FACTORY_ADDRESS"));
        bytes32 salt = vm.envOr("SMOKE_SALT", keccak256(abi.encode(block.timestamp)));
        uint256 envPk = vm.envOr("PRIVATE_KEY", uint256(0));
        smoke(factory, salt, envPk);
    }

    function smoke(KuraVaultFactory factory, bytes32 salt, uint256 privateKey) public {
        if (block.chainid != 84532) revert WrongChain(block.chainid);
        pk = privateKey;
        IERC20 usdc = IERC20(factory.usdc());

        // 1. Start broadcast first so vm.readCallers() resolves the actual CLI signer
        //    even when --account/--ledger is passed without an explicit --sender.
        _start();
        (, me,) = vm.readCallers();

        IKuraVault.Policy memory p = IKuraVault.Policy({
            spender: me,
            periodDuration: 1 days,
            destination: me,
            validUntil: uint64(block.timestamp + 1 days),
            perTxLimit: PER_TX,
            periodLimit: PERIOD_LIMIT
        });

        // createVault + deposit
        bytes memory ret =
            _send(address(factory), abi.encodeCall(KuraVaultFactory.createVault, (me, p, salt)));
        address vault = abi.decode(ret, (address));
        ret = _send(address(usdc), abi.encodeCall(IERC20.transfer, (vault, DEPOSIT)));
        _check(abi.decode(ret, (bool)), "deposit");

        // 2. pull within limits
        _send(vault, abi.encodeCall(IKuraVault.pull, (PER_TX)));
        vm.stopBroadcast();
        _check(IKuraVault(vault).currentPeriodSpent() == PER_TX, "pull accounting");

        // 3. limit breaches must revert (dry-run only)
        _expectRevert(
            vault,
            abi.encodeCall(IKuraVault.pull, (PER_TX + 1)),
            IKuraVault.ExceedsPerTxLimit.selector
        );
        _expectRevert(
            vault, abi.encodeCall(IKuraVault.pull, (PER_TX)), IKuraVault.ExceedsPeriodLimit.selector
        );

        // 4. pause, then pull must revert (dry-run only)
        _start();
        _send(vault, abi.encodeCall(IKuraVault.pause, ()));
        vm.stopBroadcast();
        _expectRevert(vault, abi.encodeCall(IKuraVault.pull, (1)), IKuraVault.VaultPaused.selector);

        // 5. emergencyWithdraw works while paused
        uint256 remaining = usdc.balanceOf(vault);
        _start();
        _send(vault, abi.encodeCall(IKuraVault.emergencyWithdraw, (address(usdc), me, remaining)));
        vm.stopBroadcast();
        _check(usdc.balanceOf(vault) == 0, "emergency withdraw");

        console2.log("vault", vault);
        console2.log("withdrawn", remaining);
        console2.log("smoke ok");
    }

    function _start() internal {
        if (pk == 0) vm.startBroadcast();
        else vm.startBroadcast(pk);
    }

    function _send(address target, bytes memory data) internal returns (bytes memory ret) {
        bool ok;
        (ok, ret) = target.call(abi.encodePacked(data, KURA_DATA_SUFFIX));
        if (!ok) {
            assembly ("memory-safe") {
                revert(add(ret, 0x20), mload(ret))
            }
        }
    }

    function _expectRevert(address target, bytes memory data, bytes4 selector) internal {
        // Snapshot & revert so dry-run revert probes never advance the signer's simulated nonce
        // between broadcast segments.
        uint256 snap = vm.snapshotState();
        vm.prank(me);
        (bool ok, bytes memory ret) = target.call(abi.encodePacked(data, KURA_DATA_SUFFIX));
        vm.revertToState(snap);
        _check(!ok && ret.length >= 4 && bytes4(ret) == selector, "expected revert");
    }

    function _check(bool cond, string memory step) internal pure {
        if (!cond) revert SmokeFailed(step);
    }
}
