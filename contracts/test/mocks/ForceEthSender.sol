// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

/// @dev Pushes ETH into a contract without calling it, bypassing the missing receive().
contract ForceEthSender {
    constructor(address payable target) payable {
        selfdestruct(target);
    }
}
