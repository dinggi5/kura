// Kura Base 결제 검증 엔진 — 브라우저·Node 공용(의존성 없음).
//
// 신뢰 경계:
// · 믿는 것: 선택한 Base 네트워크의 RPC가 돌려준 온체인 tx·영수증·블록(먼저 eth_chainId로 체인을 확인한다)과
//   로컬 secp256k1 ecrecover · Keccak-256 · Web Crypto SHA-256.
// · 안 믿는 것: 검증 링크(#)에 담긴 위임장·영수증 — 모두 서명·정규화·체인 사실과 대조한 뒤에만 인정한다.

import {
  normalizeBytes32,
  normalizeEvmAddress,
  normalizeTxHash,
  originOfUrl,
  verifyMandateNote,
  verifyReceiptNote,
} from "./codec.js";

export const CHAINS = {
  mainnet: {
    key: "mainnet",
    name: "Base",
    chainId: 8453,
    chainIdHex: "0x2105",
    usdc: "0x833589fcd6edb6e08f4c7c32d4f71b54bda02913",
    rpc: "https://mainnet.base.org",
    explorerTx: "https://basescan.org/tx/",
    testnet: false,
  },
  sepolia: {
    key: "sepolia",
    name: "Base Sepolia",
    chainId: 84532,
    chainIdHex: "0x14a34",
    usdc: "0x036cbd53842c5426634e7929541ec2318f3dcf7e",
    rpc: "https://sepolia.base.org",
    explorerTx: "https://sepolia.basescan.org/tx/",
    testnet: true,
  },
};

export const AUTH_USED_TOPIC =
  "0x98de503528ee59b575ef0c0a2576a82497bfc029a5685b209e9ec333479b10a5";
export const TRANSFER_TOPIC =
  "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
// Kura 직접 송금에 붙이는 ERC-8021 Schema 0 공개 빌더 코드 접미사(bc_gdvtjrbf, 29B).
export const KURA_ERC8021_SUFFIX =
  "0x62635f676476746a7262660b0080218021802180218021802180218021";

// EIP-3009 서명 후 페이실리테이터 정산까지 지연을 고려한 만료 여유(10분)와 로컬 시계 오차 여유(1분).
const EXPIRY_SLACK_SECS = 600;
const CLOCK_SKEW_SECS = 60;

function parseHexBigInt(raw) {
  if (typeof raw !== "string" || !/^0x[0-9a-fA-F]+$/.test(raw)) return null;
  try {
    return BigInt(raw);
  } catch {
    return null;
  }
}

export function parseHexInt(raw) {
  const n = parseHexBigInt(raw);
  if (n === null || n > BigInt(Number.MAX_SAFE_INTEGER)) return null;
  return Number(n);
}

function topicAddress(topic) {
  if (typeof topic !== "string" || !/^0x0{24}[0-9a-fA-F]{40}$/.test(topic)) return null;
  return normalizeEvmAddress("0x" + topic.slice(26));
}

function uint256Data(data) {
  if (typeof data !== "string" || !/^0x[0-9a-fA-F]{64}$/.test(data)) return null;
  return BigInt(data);
}

function parseAuthUsed(log) {
  const topics = Array.isArray(log?.topics) ? log.topics : [];
  if (topics.length !== 3 || topics[0]?.toLowerCase() !== AUTH_USED_TOPIC) return null;
  if ((log.data ?? "0x").toLowerCase() !== "0x") return null;
  const authorizer = topicAddress(topics[1]);
  const nonce = normalizeBytes32(topics[2]);
  if (!authorizer || !nonce) return null;
  return { authorizer, nonce };
}

function parseTransfer(log) {
  const topics = Array.isArray(log?.topics) ? log.topics : [];
  if (topics.length !== 3 || topics[0]?.toLowerCase() !== TRANSFER_TOPIC) return null;
  const from = topicAddress(topics[1]);
  const to = topicAddress(topics[2]);
  const value = uint256Data(log.data);
  if (!from || !to || value === null || value <= 0n) return null;
  return { from, to, value };
}

/**
 * RPC 응답(tx·receipt·block·latestBlock)에서 Kura 결제 사실을 추출한다.
 * 단건 x402 거래는 `hint`와 무관하게 추출해 불일치 판정을 evaluate가 정확히 맡도록 한다.
 * 배치 정산(2건 이상)에서는 `hint`(nonce·payer·payTo·amount)로 해당 결제를 유일하게 좁힌다.
 */
export function readTx({ tx, receipt, block, latestBlock }, chain, hint = null) {
  const txHash = normalizeTxHash(tx?.hash ?? receipt?.transactionHash ?? "");
  const out = {
    txHash: txHash ?? "",
    blockNumber: parseHexInt(receipt?.blockNumber),
    blockTime: parseHexInt(block?.timestamp),
    confirmations: null,
    succeeded: receipt?.status === "0x1",
    kind: null, // "x402" | "usdc" | "eth"
    token: "",
    decimals: 6,
    payer: "",
    payTo: "",
    amount: null,
    nonce: "",
    batchCount: 0,
    shape: "",
  };

  if (out.blockNumber !== null && typeof latestBlock === "number" && latestBlock >= out.blockNumber) {
    out.confirmations = latestBlock - out.blockNumber + 1;
  }
  if (!out.succeeded) {
    out.shape = "failed";
    return out;
  }

  const logs = Array.isArray(receipt?.logs) ? receipt.logs : [];
  const usdcLogs = logs.filter(
    (l) => l && !l.removed && typeof l.address === "string" && l.address.toLowerCase() === chain.usdc,
  );

  // 1) x402 EIP-3009 정산: Circle USDC는 AuthorizationUsed 직후 같은 authorizer의 Transfer를 발생시킨다.
  const x402Pairs = [];
  for (let i = 0; i + 1 < usdcLogs.length; i++) {
    const auth = parseAuthUsed(usdcLogs[i]);
    if (!auth) continue;
    const xfer = parseTransfer(usdcLogs[i + 1]);
    if (xfer && xfer.from === auth.authorizer) {
      x402Pairs.push({ ...auth, to: xfer.to, value: xfer.value });
      i++;
    }
  }

  if (x402Pairs.length > 0) {
    out.batchCount = x402Pairs.length;
    let picked = null;
    if (x402Pairs.length === 1) {
      picked = x402Pairs[0];
    } else if (hint?.nonce) {
      let cands = x402Pairs.filter((p) => p.nonce === hint.nonce);
      if (cands.length === 0) {
        out.shape = "nonce";
        return out;
      }
      if (cands.length > 1 && hint.payer) {
        const byPayer = cands.filter((p) => p.authorizer === hint.payer);
        if (byPayer.length > 0) cands = byPayer;
      }
      if (cands.length > 1 && hint.payTo && hint.amount != null) {
        const byTerms = cands.filter((p) => p.to === hint.payTo && p.value === hint.amount);
        if (byTerms.length > 0) cands = byTerms;
      }
      if (cands.length !== 1) {
        out.shape = "batch";
        return out;
      }
      picked = cands[0];
    } else {
      out.shape = "batch";
      return out;
    }
    if (picked.authorizer === picked.to) {
      out.shape = "self";
      return out;
    }
    out.kind = "x402";
    out.token = "USDC";
    out.decimals = 6;
    out.payer = picked.authorizer;
    out.payTo = picked.to;
    out.amount = picked.value;
    out.nonce = picked.nonce;
    return out;
  }

  // 2) 직접 USDC 송금: tx.to가 공식 USDC 컨트랙트이고 tx.from에서 나간 Transfer가 정확히 1건.
  const txFrom = normalizeEvmAddress(tx?.from ?? "");
  const txTo = normalizeEvmAddress(tx?.to ?? "");
  if (txFrom && txTo === chain.usdc) {
    const xfers = usdcLogs.map(parseTransfer).filter((x) => x && x.from === txFrom);
    if (xfers.length === 1) {
      if (xfers[0].from === xfers[0].to) {
        out.shape = "self";
        return out;
      }
      out.kind = "usdc";
      out.token = "USDC";
      out.decimals = 6;
      out.payer = xfers[0].from;
      out.payTo = xfers[0].to;
      out.amount = xfers[0].value;
      return out;
    }
  }

  // 3) 직접 ETH 송금: 데이터 없는 EOA 송금(0x) 또는 Kura ERC-8021 접미사만 있는 로그 없는 EOA 송금에 value > 0.
  const input = typeof tx?.input === "string" ? tx.input.toLowerCase() : "";
  const val = parseHexBigInt(tx?.value);
  const ethInputOk = (input === "0x" || input === KURA_ERC8021_SUFFIX) && logs.length === 0;
  if (txFrom && txTo && ethInputOk && val !== null && val > 0n) {
    if (txFrom === txTo) {
      out.shape = "self";
      return out;
    }
    out.kind = "eth";
    out.token = "ETH";
    out.decimals = 18;
    out.payer = txFrom;
    out.payTo = txTo;
    out.amount = val;
    return out;
  }

  out.shape = "unsupported";
  return out;
}

/**
 * 온체인 사실(txFact)과 선택 위임장·영수증을 대조해 결정적 판정을 만든다.
 */
export function evaluate({ chain, txFact, mandateNote = null, receiptNote = null, badMandate = false, badReceipt = false }) {
  const rows = [];
  const push = (id, status, code, data = null) => rows.push({ id, status, code, data });

  // 1) 체인 정산
  if (!txFact.succeeded) {
    push("settled", "fail", "failed");
  } else {
    push("settled", "ok", "", {
      blockNumber: txFact.blockNumber,
      blockTime: txFact.blockTime,
      confirmations: txFact.confirmations,
    });
  }

  // 2) 결제 내용
  const paymentOk = txFact.succeeded && !txFact.shape && txFact.amount !== null;
  if (!txFact.succeeded) {
    push("payment", "skip", "failed");
  } else if (txFact.shape === "batch") {
    push("payment", "warn", "batch", { count: txFact.batchCount });
  } else if (txFact.shape) {
    push("payment", "fail", txFact.shape);
  } else {
    push("payment", "ok", "", {
      kind: txFact.kind,
      token: txFact.token,
      decimals: txFact.decimals,
      amount: txFact.amount,
      payer: txFact.payer,
      payTo: txFact.payTo,
      nonce: txFact.nonce,
    });
  }

  // 3) AI 예산(위임장) 서명
  let mandate = null;
  if (badMandate) {
    push("mandate", "fail", "signature");
  } else if (mandateNote !== null) {
    const v = verifyMandateNote(mandateNote);
    if (!v) {
      push("mandate", "fail", "signature");
    } else if (paymentOk && v.signer !== txFact.payer) {
      push("mandate", "fail", "signer", { signer: v.signer, payer: txFact.payer });
    } else {
      mandate = v;
      push("mandate", "ok", "", { body: v.body, signer: v.signer });
    }
  }

  // 4) 조달 영수증
  let receipt = null;
  let receiptOrigin = null;
  if (badReceipt) {
    push("receipt", "fail", "signature");
  } else if (receiptNote !== null) {
    const v = verifyReceiptNote(receiptNote);
    if (!v) {
      push("receipt", "fail", "signature");
    } else if (v.body.chain_id !== chain.chainId) {
      push("receipt", "fail", "chain");
    } else if (v.body.settle_tx && v.body.settle_tx !== txFact.txHash) {
      push("receipt", "fail", "tx");
    } else if (!txFact.succeeded) {
      push("receipt", "skip", "failed");
    } else if (txFact.shape === "nonce") {
      push("receipt", "fail", "nonce");
    } else if (txFact.shape === "batch") {
      push("receipt", "warn", "batch");
    } else if (!paymentOk || txFact.kind !== "x402") {
      push("receipt", "fail", "not-x402");
    } else if (v.body.nonce !== txFact.nonce) {
      push("receipt", "fail", "nonce");
    } else if (v.body.pay_to !== txFact.payTo || v.body.amountUnits !== txFact.amount) {
      push("receipt", "fail", "terms");
    } else {
      receipt = v;
      receiptOrigin = originOfUrl(v.body.url);
      push("receipt", "ok", "", { body: v.body, signer: v.signer });
    }
  }

  // 5) 결제 ↔ AI 예산 연결
  let linkOk = false;
  if (mandate && receipt) {
    if (receipt.signer !== mandate.body.agent_address || receipt.body.agent !== mandate.body.agent) {
      push("link", "fail", "agent");
    } else {
      linkOk = true;
      push("link", "ok", "receipt-signed", { agent: mandate.body.agent, signer: receipt.signer });
    }
  } else if (mandate && !receipt && receiptNote === null && !badReceipt) {
    push("link", "warn", "no-receipt");
  } else if (!mandate && receipt && mandateNote === null && !badMandate) {
    push("link", "warn", "no-mandate", { signer: receipt.signer });
  }

  // 6) AI 예산 범위 안
  if (mandate) {
    const m = mandate.body;
    if (m.revoked) {
      push("scope", "fail", "revoked");
    } else if (m.chain_id !== chain.chainId) {
      push("scope", "fail", "chain");
    } else if (paymentOk) {
      const budget = BigInt(m.budget);
      const daily = BigInt(m.daily);
      if (txFact.token !== "USDC") {
        push("scope", "fail", "token");
      } else if (txFact.amount > budget) {
        push("scope", "fail", "budget");
      } else if (daily > 0n && txFact.amount > daily) {
        push("scope", "fail", "daily");
      } else if (txFact.blockTime === null) {
        push("scope", "warn", "time");
      } else if (txFact.blockTime + CLOCK_SKEW_SECS < m.issued_at) {
        push("scope", "fail", "before");
      } else if (m.expires_at > 0 && txFact.blockTime > m.expires_at + EXPIRY_SLACK_SECS) {
        push("scope", "fail", "expired");
      } else if (m.sellers.length > 0) {
        // Kura 앱 규칙(agent_gate::seller_of)과 동일: x402는 승인된 에이전트 영수증의 origin, 직접 송금은 받는 주소만 대조한다.
        if (txFact.kind === "x402") {
          const originMatch = linkOk && receiptOrigin !== null && m.sellers.includes(receiptOrigin);
          const hasOriginRule = m.sellers.some((s) => !s.startsWith("0x"));
          if (originMatch) push("scope", "ok", "");
          else if (!linkOk && hasOriginRule) push("scope", "warn", "seller-unknown");
          else push("scope", "fail", "seller");
        } else if (m.sellers.includes(txFact.payTo)) {
          push("scope", "ok", "");
        } else {
          push("scope", "fail", "seller");
        }
      } else {
        push("scope", "ok", "");
      }
    }
  }

  const hasFail = rows.some((r) => r.status === "fail");
  const hasWarn = rows.some((r) => r.status === "warn");
  const verdict = hasFail ? "fail" : hasWarn ? "warn" : "ok";
  return {
    verdict,
    chain,
    txFact,
    mandate: mandate?.body ?? null,
    receipt: receipt?.body ?? null,
    receiptSigner: receipt?.signer ?? null,
    rows,
  };
}
