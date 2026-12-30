// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Clones} from "@openzeppelin/contracts/proxy/Clones.sol";
import {IKuraVault} from "./IKuraVault.sol";
import {KuraVault} from "./KuraVault.sol";

/// @title KuraVaultFactory
/// @notice Deploys KuraVault EIP-1167 clones at deterministic addresses bound to one USDC.
contract KuraVaultFactory {
    address public immutable implementation;
    address public immutable usdc;

    mapping(address vault => bool) public isVault;

    event VaultCreated(
        address indexed vault,
        address indexed owner,
        address indexed deployer,
        address token,
        bytes32 userSalt
    );

    constructor(address usdc_) {
        if (usdc_ == address(0)) revert IKuraVault.ZeroAddress();
        if (usdc_.code.length == 0) revert IKuraVault.InvalidToken();
        usdc = usdc_;
        implementation = address(new KuraVault());
    }

    function predictVaultAddress(address deployer, address owner, bytes32 userSalt)
        external
        view
        returns (address)
    {
        return Clones.predictDeterministicAddress(
            implementation, _deriveSalt(deployer, owner, userSalt)
        );
    }

    /// @dev Clone and initialize happen atomically, so no third party can initialize first.
    function createVault(address owner, IKuraVault.Policy calldata initialPolicy, bytes32 userSalt)
        external
        returns (address vault)
    {
        vault = Clones.cloneDeterministic(implementation, _deriveSalt(msg.sender, owner, userSalt));
        isVault[vault] = true;
        IKuraVault(vault).initialize(owner, usdc, initialPolicy);
        // The only external call is into the freshly cloned vault, which makes no calls back.
        // forge-lint: disable-next-line(reentrancy-events)
        emit VaultCreated(vault, owner, msg.sender, usdc, userSalt);
    }

    /// @dev Binding the caller into the salt stops others from squatting a predicted address.
    function _deriveSalt(address deployer, address owner, bytes32 userSalt)
        internal
        view
        returns (bytes32)
    {
        return keccak256(abi.encode(deployer, owner, usdc, userSalt));
    }
}
