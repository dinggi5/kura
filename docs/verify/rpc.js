// Base JSON-RPC 직접 조회 — 선택한 체인 ID를 먼저 대조한 뒤 tx·영수증·블록을 읽는다.

import { normalizeBytes32, normalizeTxHash, verifyMandateNote, verifyReceiptNote } from "./codec.js";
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

async function rpcCall(url, method, params, fetchImpl, signal) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), RPC_TIMEOUT_MS);
  const onAbort = () => ctrl.abort();
  if (signal) {
    if (signal.aborted) ctrl.abort();
    else signal.addEventListener("abort", onAbort, { once: true });
  }
  try {
    const res = await fetchImpl(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      credentials: "omit",
      referrerPolicy: "no-referrer",
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
      signal: ctrl.signal,
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (!data || typeof data !== "object" || data.error || !Object.hasOwn(data, "result")) {
      throw new Error(data?.error?.message || "Invalid JSON-RPC response");
    }
    return data.result;
  } finally {
    clearTimeout(timer);
    if (signal) signal.removeEventListener("abort", onAbort);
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
  signal = null,
  fetchImpl = globalThis.fetch,
}) {
  const chain = CHAINS[chainKey];
  if (!chain) return { error: "chain" };
  const targetRpc = rpcUrl ? rpcUrl.trim() : chain.rpc;
  if (!isValidRpcUrl(targetRpc)) return { error: "rpc-url" };

  let chainIdHex;
  try {
    chainIdHex = await rpcCall(targetRpc, "eth_chainId", [], fetchImpl, signal);
  } catch {
    return { error: signal?.aborted ? "aborted" : "rpc" };
  }
  if (typeof chainIdHex !== "string" || chainIdHex.toLowerCase() !== chain.chainIdHex) {
    return { error: "chain-mismatch" };
  }

  let tx;
  let receipt;
  try {
    [tx, receipt] = await Promise.all([
      rpcCall(targetRpc, "eth_getTransactionByHash", [txHash], fetchImpl, signal),
      rpcCall(targetRpc, "eth_getTransactionReceipt", [txHash], fetchImpl, signal),
    ]);
  } catch {
    return { error: signal?.aborted ? "aborted" : "rpc" };
  }
  if (!tx) return { error: "not-found" };
  if (!receipt || receipt.blockHash == null || receipt.blockNumber == null) {
    return { error: "pending" };
  }

  const blockHash = normalizeBytes32(receipt.blockHash);
  const blockNum = parseHexInt(receipt.blockNumber);
  if (
    !blockHash ||
    blockNum === null ||
    normalizeTxHash(tx.hash) !== txHash ||
    normalizeTxHash(receipt.transactionHash) !== txHash ||
    (tx.blockHash != null && normalizeBytes32(tx.blockHash) !== blockHash) ||
    (tx.blockNumber != null && parseHexInt(tx.blockNumber) !== blockNum)
  ) {
    return { error: "rpc" };
  }

  let block = null;
  let latestBlock = null;
  try {
    const [blk, latestHex] = await Promise.all([
      rpcCall(targetRpc, "eth_getBlockByHash", [blockHash, false], fetchImpl, signal),
      rpcCall(targetRpc, "eth_blockNumber", [], fetchImpl, signal),
    ]);
    if (
      blk &&
      normalizeBytes32(blk.hash) === blockHash &&
      parseHexInt(blk.number) === blockNum
    ) {
      block = blk;
    }
    latestBlock = parseHexInt(latestHex);
  } catch {
    if (signal?.aborted) return { error: "aborted" };
    // 블록 시각 조회 실패는 evaluate에서 time 경고로 정직하게 반영한다.
  }

  // 배치 정산 tx에서 특정 결제를 유일하게 좁히기 위해 검증 통과한 영수증·위임장 힌트를 넘긴다.
  const verifiedReceipt = receiptNote ? verifyReceiptNote(receiptNote) : null;
  const verifiedMandate = mandateNote ? verifyMandateNote(mandateNote) : null;
  const hint = verifiedReceipt
    ? {
        nonce: verifiedReceipt.body.nonce,
        payer: verifiedMandate?.signer ?? null,
        payTo: verifiedReceipt.body.pay_to,
        amount: verifiedReceipt.body.amountUnits,
      }
    : null;
  const txFact = readTx({ tx, receipt, block, latestBlock }, chain, hint);
  return {
    result: evaluate({ chain, txFact, mandateNote, receiptNote, badMandate, badReceipt }),
  };
}
