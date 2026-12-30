// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

/// @dev Contract owner whose receive() tries to re-enter the vault and records the outcome.
contract ReentrantOwner {
    address public vault;
    bytes public reentryData;
    bool public reentrySucceeded;
    bytes public reentryRevert;
    uint256 public receiveCount;

    function setVault(address vault_) external {
        vault = vault_;
    }

    function setReentry(bytes calldata data) external {
        reentryData = data;
    }

    function execute(bytes calldata data) external {
        (bool ok, bytes memory ret) = vault.call(data);
        if (!ok) {
            assembly ("memory-safe") {
                revert(add(ret, 0x20), mload(ret))
            }
        }
    }

    receive() external payable {
        receiveCount++;
        bytes memory data = reentryData;
        if (data.length == 0) return;
        delete reentryData;
        (bool ok, bytes memory ret) = vault.call(data);
        reentrySucceeded = ok;
        reentryRevert = ret;
    }
}
