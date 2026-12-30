// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

/// @dev Has no receive/fallback, so every ETH transfer to it fails.
contract EthRejecter {}
