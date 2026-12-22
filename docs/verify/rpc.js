// Base JSON-RPC 직접 조회 — 선택한 체인 ID를 먼저 대조한 뒤 tx·영수증·블록을 읽는다.

import { normalizeTxHash, verifyReceiptNote } from "./codec.js";
import { CHAINS, evaluate, parseHexInt, readTx } from "./verify.js";

const RPC_TIMEOUT_MS = 12_000;

export function isValidRpcUrl(raw) {
  if (typeof raw !== "string") return false;
  try {
    const u = new URL(raw.trim());
    return u.protocol === "https:" && !u.username && !u.password && Boolean(u.hostname);
  } catch {
    return false;
  }
}

async function rpcCall(url, method, params, fetchImpl) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), RPC_TIMEOUT_MS);
  try {
    const res = await fetchImpl(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
      signal: ctrl.signal,
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (data?.error) throw new Error(data.error.message || "RPC error");
    return data.result;
  } finally {
    clearTimeout(timer);
  }
}

/**
 * 선택한 Base 네트워크 RPC에서 tx를 직접 조회해 검증 결과를 돌려준다.
 */
export async function verifyOnChain({
  chainKey,
  txHash,
  mandateNote = null,
  receiptNote = null,
  badMandate = false,
  badReceipt = false,
  rpcUrl = null,
  fetchImpl = globalThis.fetch,
}) {
  const chain = CHAINS[chainKey];
  if (!chain) return { error: "chain" };
  const targetRpc = rpcUrl ? rpcUrl.trim() : chain.rpc;
  if (!isValidRpcUrl(targetRpc)) return { error: "rpc-url" };

  let chainIdHex;
  try {
    chainIdHex = await rpcCall(targetRpc, "eth_chainId", [], fetchImpl);
  } catch {
    return { error: "rpc" };
  }
  if (typeof chainIdHex !== "string" || chainIdHex.toLowerCase() !== chain.chainIdHex) {
    return { error: "chain-mismatch" };
  }

  let tx;
  let receipt;
  try {
    [tx, receipt] = await Promise.all([
      rpcCall(targetRpc, "eth_getTransactionByHash", [txHash], fetchImpl),
      rpcCall(targetRpc, "eth_getTransactionReceipt", [txHash], fetchImpl),
    ]);
  } catch {
    return { error: "rpc" };
  }
  if (!tx) return { error: "not-found" };
  if (!receipt || !receipt.blockHash || !receipt.blockNumber) return { error: "pending" };
  if (
    normalizeTxHash(tx.hash) !== txHash ||
    normalizeTxHash(receipt.transactionHash) !== txHash ||
    (tx.blockHash && tx.blockHash.toLowerCase() !== receipt.blockHash.toLowerCase())
  ) {
    return { error: "rpc" };
  }

  let block = null;
  let latestBlock = null;
  try {
    const [blk, latestHex] = await Promise.all([
      rpcCall(targetRpc, "eth_getBlockByHash", [receipt.blockHash, false], fetchImpl),
      rpcCall(targetRpc, "eth_blockNumber", [], fetchImpl),
    ]);
    if (
      blk &&
      blk.hash?.toLowerCase() === receipt.blockHash.toLowerCase() &&
      blk.number?.toLowerCase() === receipt.blockNumber.toLowerCase()
    ) {
      block = blk;
    }
    latestBlock = parseHexInt(latestHex);
  } catch {
    // 블록 시각 조회 실패는 evaluate에서 time 경고로 정직하게 반영한다.
  }

  // 배치 정산 tx에서 특정 결제를 찾기 위해 검증 통과한 영수증의 nonce를 힌트로 넘긴다.
  const verifiedReceipt = receiptNote ? verifyReceiptNote(receiptNote) : null;
  const expectedNonce = verifiedReceipt?.body.nonce ?? null;
  const txFact = readTx({ tx, receipt, block, latestBlock }, chain, expectedNonce);
  return {
    result: evaluate({ chain, txFact, mandateNote, receiptNote, badMandate, badReceipt }),
  };
}
