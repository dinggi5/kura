// 무서버 결제 검증기 단위 테스트 + Rust(alloy) 교차 골든 벡터 테스트.
// 실행: node --test docs/verify/test/verify.test.mjs

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { bytesToHex, eip191Hash, keccak256, recoverEip191, sha256Hex, utf8 } from "../crypto.js";
import {
  AGENTS,
  agentIdOk,
  agentLabel,
  b64urlDecode,
  b64urlEncode,
  formatUnits,
  mandateSigningBytes,
  normalizeEvmAddress,
  normalizeOriginParts,
  normalizeSeller,
  normalizeTxHash,
  originOfUrl,
  parseDecimalUnits,
  parseInput,
  receiptSigningBytes,
  verifyMandateNote,
  verifyReceiptNote,
} from "../codec.js";
import { COPY } from "../i18n.js";
import { isValidRpcUrl, verifyOnChain } from "../rpc.js";
import {
  AUTH_USED_TOPIC,
  CHAINS,
  KURA_ERC8021_SUFFIX,
  TRANSFER_TOPIC,
  evaluate,
  readTx,
} from "../verify.js";

const VEC = JSON.parse(readFileSync(new URL("./vectors.json", import.meta.url), "utf8"));

function padAddr(addr) {
  return "0x" + "0".repeat(24) + addr.slice(2).toLowerCase();
}

function padUint(n) {
  return "0x" + n.toString(16).padStart(64, "0");
}

function x402Fixture({
  txHash = VEC.tx,
  payer = VEC.owner,
  payTo = VEC.payTo,
  amount = BigInt(VEC.amountUnits),
  nonce = VEC.nonce,
  blockTime = 1_700_000_200,
  status = "0x1",
  usdc = CHAINS.mainnet.usdc,
  extraPairs = [],
} = {}) {
  const logs = [];
  for (const p of [{ payer, payTo, amount, nonce }, ...extraPairs]) {
    logs.push({
      address: usdc,
      topics: [AUTH_USED_TOPIC, padAddr(p.payer), p.nonce],
      data: "0x",
      removed: false,
    });
    logs.push({
      address: usdc,
      topics: [TRANSFER_TOPIC, padAddr(p.payer), padAddr(p.payTo)],
      data: padUint(p.amount),
      removed: false,
    });
  }
  return {
    tx: {
      hash: txHash,
      from: "0x9999999999999999999999999999999999999999",
      to: usdc,
      value: "0x0",
      input: "0xe3ee160e",
      blockHash: "0x" + "55".repeat(32),
    },
    receipt: {
      transactionHash: txHash,
      blockHash: "0x" + "55".repeat(32),
      blockNumber: "0x100",
      status,
      logs,
    },
    block: {
      hash: "0x" + "55".repeat(32),
      number: "0x100",
      timestamp: "0x" + blockTime.toString(16),
    },
    latestBlock: 0x110,
  };
}

test("Keccak-256 matches official Ethereum vectors", () => {
  assert.equal(
    bytesToHex(keccak256(new Uint8Array())),
    "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470",
  );
  assert.equal(
    bytesToHex(keccak256(utf8("abc"))),
    "4e03657aea45a94fc7d47ba826c8d667c0d1e6e33a64a036ec44f58fa12d6c45",
  );
  assert.equal("0x" + bytesToHex(keccak256(utf8("Transfer(address,address,uint256)"))), TRANSFER_TOPIC);
  assert.equal("0x" + bytesToHex(keccak256(utf8("AuthorizationUsed(address,bytes32)"))), AUTH_USED_TOPIC);
});

test("Rust alloy golden vector: mandate, receipt, and verifyLink match end-to-end", async () => {
  const parsed = parseInput(VEC.verifyLink);
  assert.ok(parsed);
  assert.equal(parsed.net, "mainnet");
  assert.equal(parsed.tx, VEC.tx);
  assert.deepEqual(parsed.mandate, VEC.mandate);
  assert.deepEqual(parsed.receipt, VEC.receipt);

  const m = verifyMandateNote(parsed.mandate);
  assert.ok(m);
  assert.equal(m.signer, VEC.owner);

  const r = verifyReceiptNote(parsed.receipt);
  assert.ok(r);
  assert.equal(r.signer, VEC.agentAddress);
  assert.equal(r.body.amountUnits, BigInt(VEC.amountUnits));

  // SHA-256("hello world") matches receipt fixture
  assert.equal(await sha256Hex(utf8("hello world")), r.body.sha256);

  const fx = x402Fixture();
  const txFact = readTx(fx, CHAINS.mainnet, { nonce: r.body.nonce });
  const res = evaluate({
    chain: CHAINS.mainnet,
    txFact,
    mandateNote: parsed.mandate,
    receiptNote: parsed.receipt,
  });
  assert.equal(res.verdict, "ok");
  assert.equal(res.rows.every((row) => row.status === "ok"), true);
});

test("parseInput rejects JSON null notes and preserves raw fragment", () => {
  // base64url("null") = "bnVsbA"
  const bad = parseInput(`#v=1&net=mainnet&tx=${VEC.tx}&m=bnVsbA&r=bnVsbA`);
  assert.ok(bad);
  assert.equal(bad.badMandate, true);
  assert.equal(bad.badReceipt, true);
  assert.equal(bad.mandate, null);
  assert.equal(bad.receipt, null);
  const plainFrag = parseInput(`v=1&net=mainnet&tx=${VEC.tx}&m=bnVsbA`);
  assert.ok(plainFrag?.frag?.includes("&m=bnVsbA"));
});

test("ecrecover enforces low-s, v in {27,28}, and lowercase hex", () => {
  const msg = utf8("Kura/mandate/v1\0" + VEC.mandate.message);
  const sig = VEC.mandate.sig;
  assert.equal(recoverEip191(msg, sig), VEC.owner);

  // Uppercase hex rejected
  assert.equal(recoverEip191(msg, "0x" + sig.slice(2).toUpperCase()), null);

  // v = 00 / 01 rejected (must be 27 or 28)
  const badV = sig.slice(0, 130) + "00";
  assert.equal(recoverEip191(msg, badV), null);

  // High-s malleable twin (N - s, flipped v) must be rejected
  const N = 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n;
  const s = BigInt("0x" + sig.slice(66, 130));
  const highS = (N - s).toString(16).padStart(64, "0");
  const flippedV = sig.endsWith("1b") ? "1c" : "1b";
  assert.equal(recoverEip191(msg, sig.slice(0, 66) + highS + flippedV), null);
});

test("codec rejects non-canonical mandate JSON, tampered body, and bad base64url", () => {
  const spaced = { ...VEC.mandate, message: VEC.mandate.message.replace(",", ", ") };
  assert.equal(verifyMandateNote(spaced), null);

  const tamperedReceipt = {
    ...VEC.receipt,
    message: VEC.receipt.message.replace("0.25", "0.26"),
  };
  assert.equal(verifyReceiptNote(tamperedReceipt), null);

  assert.equal(b64urlDecode("abc="), null);
  assert.equal(b64urlDecode("a"), null);
  assert.equal(b64urlEncode(utf8("foobar")), "Zm9vYmFy");
  assert.equal(parseDecimalUnits("0.25", 6), 250000n);
  assert.equal(parseDecimalUnits("0.1234567", 6), null);
  assert.equal(formatUnits(250000n, 6), "0.25");
  assert.equal(normalizeSeller("HTTPS://API.Example.com:443/"), "https://api.example.com");
  assert.equal(normalizeSeller("https://api.example.com/path"), null);
});

test("readTx handles x402 batch, direct USDC, direct ETH, self-transfer, and fake token", () => {
  const otherNonce = "0x" + "dd".repeat(32);
  const batchFx = x402Fixture({
    extraPairs: [
      {
        payer: "0x2222222222222222222222222222222222222222",
        payTo: "0x3333333333333333333333333333333333333333",
        amount: 500000n,
        nonce: otherNonce,
      },
    ],
  });
  // Without hint -> batch warning
  const amb = readTx(batchFx, CHAINS.mainnet, null);
  assert.equal(amb.shape, "batch");
  assert.equal(amb.batchCount, 2);
  // With nonce hint -> exact match
  const matched = readTx(batchFx, CHAINS.mainnet, { nonce: VEC.nonce });
  assert.equal(matched.kind, "x402");
  assert.equal(matched.amount, 250000n);

  // Batch with same nonce from two different authorizers -> narrowed by payer hint
  const sameNonceBatch = x402Fixture({
    extraPairs: [
      {
        payer: "0x2222222222222222222222222222222222222222",
        payTo: "0x3333333333333333333333333333333333333333",
        amount: 500000n,
        nonce: VEC.nonce,
      },
    ],
  });
  assert.equal(readTx(sameNonceBatch, CHAINS.mainnet, { nonce: VEC.nonce }).shape, "batch");
  const narrowed = readTx(sameNonceBatch, CHAINS.mainnet, { nonce: VEC.nonce, payer: VEC.owner });
  assert.equal(narrowed.kind, "x402");
  assert.equal(narrowed.payer, VEC.owner);

  // Single x402 with mismatched receipt nonce -> readTx still extracts tx; evaluate reports receipt:nonce
  const wrongNonceFx = x402Fixture({ nonce: otherNonce });
  const wrongNonceFact = readTx(wrongNonceFx, CHAINS.mainnet, { nonce: VEC.nonce });
  assert.equal(wrongNonceFact.kind, "x402");
  const wrongNonceEval = evaluate({
    chain: CHAINS.mainnet,
    txFact: wrongNonceFact,
    mandateNote: VEC.mandate,
    receiptNote: VEC.receipt,
  });
  assert.equal(wrongNonceEval.verdict, "fail");
  assert.ok(wrongNonceEval.rows.some((r) => r.id === "receipt" && r.code === "nonce"));

  // Fake token contract address ignored -> unsupported
  const fakeFx = x402Fixture({ usdc: "0x1234567890123456789012345678901234567890" });
  assert.equal(readTx(fakeFx, CHAINS.mainnet, { nonce: VEC.nonce }).shape, "unsupported");

  // Self-transfer rejected
  const selfFx = x402Fixture({ payTo: VEC.owner });
  assert.equal(readTx(selfFx, CHAINS.mainnet, { nonce: VEC.nonce }).shape, "self");

  // Direct USDC transfer
  const usdcTx = {
    tx: {
      hash: VEC.tx,
      from: VEC.owner,
      to: CHAINS.mainnet.usdc,
      value: "0x0",
      input: "0xa9059cbb",
    },
    receipt: {
      transactionHash: VEC.tx,
      blockNumber: "0x10",
      status: "0x1",
      logs: [
        {
          address: CHAINS.mainnet.usdc,
          topics: [TRANSFER_TOPIC, padAddr(VEC.owner), padAddr(VEC.payTo)],
          data: padUint(1_000_000n),
          removed: false,
        },
      ],
    },
    block: { timestamp: "0x6553f100" },
    latestBlock: 0x20,
  };
  const usdcFact = readTx(usdcTx, CHAINS.mainnet);
  assert.equal(usdcFact.kind, "usdc");
  assert.equal(usdcFact.amount, 1_000_000n);

  // Direct ETH transfer
  const ethTx = {
    tx: {
      hash: VEC.tx,
      from: VEC.owner,
      to: VEC.payTo,
      value: "0xde0b6b3a7640000", // 1 ETH
      input: "0x",
    },
    receipt: { transactionHash: VEC.tx, blockNumber: "0x10", status: "0x1", logs: [] },
    block: { timestamp: "0x6553f100" },
    latestBlock: 0x20,
  };
  const ethFact = readTx(ethTx, CHAINS.mainnet);
  assert.equal(ethFact.kind, "eth");
  assert.equal(ethFact.decimals, 18);
  assert.equal(formatUnits(ethFact.amount, 18), "1");

  // Direct ETH transfer with Kura ERC-8021 Schema 0 suffix (cross-checked against Rust vector)
  assert.equal(KURA_ERC8021_SUFFIX, VEC.erc8021Suffix);
  const eth8021 = readTx(
    { ...ethTx, tx: { ...ethTx.tx, input: KURA_ERC8021_SUFFIX } },
    CHAINS.mainnet,
  );
  assert.equal(eth8021.kind, "eth");
  assert.equal(formatUnits(eth8021.amount, 18), "1");

  // Arbitrary calldata, foreign builder code, or contract-emitted logs must stay unsupported
  assert.equal(
    readTx({ ...ethTx, tx: { ...ethTx.tx, input: "0xdeadbeef" } }, CHAINS.mainnet).shape,
    "unsupported",
  );
  assert.equal(
    readTx(
      {
        ...ethTx,
        tx: { ...ethTx.tx, input: KURA_ERC8021_SUFFIX },
        receipt: { ...ethTx.receipt, logs: [{ address: VEC.payTo, topics: [], data: "0x" }] },
      },
      CHAINS.mainnet,
    ).shape,
    "unsupported",
  );
});

test("evaluate catches missing notes, expiry slack, signer mismatch, and scope violations", () => {
  const baseFact = readTx(x402Fixture(), CHAINS.mainnet, { nonce: VEC.nonce });

  // Receipt without mandate -> warn (no-mandate)
  const onlyReceipt = evaluate({ chain: CHAINS.mainnet, txFact: baseFact, receiptNote: VEC.receipt });
  assert.equal(onlyReceipt.verdict, "warn");
  assert.ok(onlyReceipt.rows.some((r) => r.id === "link" && r.code === "no-mandate"));

  // Mandate without receipt -> warn (no-receipt + seller-unknown because sellers has an origin)
  const onlyMandate = evaluate({ chain: CHAINS.mainnet, txFact: baseFact, mandateNote: VEC.mandate });
  assert.equal(onlyMandate.verdict, "warn");
  assert.ok(onlyMandate.rows.some((r) => r.id === "link" && r.code === "no-receipt"));
  assert.ok(onlyMandate.rows.some((r) => r.id === "scope" && r.code === "seller-unknown"));

  // Direct USDC transfer against origin-only mandate sellers -> fail (not warn)
  const directUsdcFact = { ...baseFact, kind: "usdc", nonce: "" };
  const directUsdcEval = evaluate({ chain: CHAINS.mainnet, txFact: directUsdcFact, mandateNote: VEC.mandate });
  assert.equal(directUsdcEval.verdict, "fail");
  assert.ok(directUsdcEval.rows.some((r) => r.id === "scope" && r.code === "seller"));

  // Clock skew tolerance before issued_at: -60s allowed, -61s rejected
  const skewOk = readTx(x402Fixture({ blockTime: 1_700_000_000 - 60 }), CHAINS.mainnet, { nonce: VEC.nonce });
  assert.equal(
    evaluate({ chain: CHAINS.mainnet, txFact: skewOk, mandateNote: VEC.mandate, receiptNote: VEC.receipt }).verdict,
    "ok",
  );
  const skewFail = readTx(x402Fixture({ blockTime: 1_700_000_000 - 61 }), CHAINS.mainnet, { nonce: VEC.nonce });
  const beforeEval = evaluate({ chain: CHAINS.mainnet, txFact: skewFail, mandateNote: VEC.mandate, receiptNote: VEC.receipt });
  assert.equal(beforeEval.verdict, "fail");
  assert.ok(beforeEval.rows.some((r) => r.id === "scope" && r.code === "before"));

  // Expiry boundary: +600s allowed, +601s rejected
  const atSlack = readTx(x402Fixture({ blockTime: 1_700_086_400 + 600 }), CHAINS.mainnet, { nonce: VEC.nonce });
  assert.equal(
    evaluate({ chain: CHAINS.mainnet, txFact: atSlack, mandateNote: VEC.mandate, receiptNote: VEC.receipt }).verdict,
    "ok",
  );
  const pastSlack = readTx(x402Fixture({ blockTime: 1_700_086_400 + 601 }), CHAINS.mainnet, { nonce: VEC.nonce });
  const exp = evaluate({ chain: CHAINS.mainnet, txFact: pastSlack, mandateNote: VEC.mandate, receiptNote: VEC.receipt });
  assert.equal(exp.verdict, "fail");
  assert.ok(exp.rows.some((r) => r.id === "scope" && r.code === "expired"));

  // Different on-chain payer than mandate owner -> fail
  const wrongPayer = readTx(
    x402Fixture({ payer: "0x3c44cdddb6a900fa2b585dd299e03d12fa4293bc" }),
    CHAINS.mainnet,
    { nonce: VEC.nonce },
  );
  const mismatch = evaluate({
    chain: CHAINS.mainnet,
    txFact: wrongPayer,
    mandateNote: VEC.mandate,
    receiptNote: VEC.receipt,
  });
  assert.equal(mismatch.verdict, "fail");
  assert.ok(mismatch.rows.some((r) => r.id === "mandate" && r.code === "signer"));

  // Reverted tx with receipt -> settled:fail, receipt:skip(failed) instead of not-x402
  const reverted = readTx(x402Fixture({ status: "0x0" }), CHAINS.mainnet, { nonce: VEC.nonce });
  const revEval = evaluate({ chain: CHAINS.mainnet, txFact: reverted, receiptNote: VEC.receipt });
  assert.equal(revEval.verdict, "fail");
  assert.ok(revEval.rows.some((r) => r.id === "receipt" && r.status === "skip" && r.code === "failed"));

  // Batch tx with wrong-chain mandate -> scope:chain fail even without paymentOk
  const batchFact = readTx(
    x402Fixture({
      extraPairs: [
        {
          payer: "0x2222222222222222222222222222222222222222",
          payTo: "0x3333333333333333333333333333333333333333",
          amount: 500000n,
          nonce: "0x" + "dd".repeat(32),
        },
      ],
    }),
    CHAINS.mainnet,
    null,
  );
  const wrongChainBatch = evaluate({ chain: CHAINS.sepolia, txFact: batchFact, mandateNote: VEC.mandate });
  assert.equal(wrongChainBatch.verdict, "fail");
  assert.ok(wrongChainBatch.rows.some((r) => r.id === "scope" && r.status === "fail" && r.code === "chain"));

  // Unlinked receipt (wrong signer key) must not pass x402 seller scope
  const badLinkEval = evaluate({
    chain: CHAINS.mainnet,
    txFact: baseFact,
    mandateNote: VEC.mandate,
    receiptNote: VEC.unlinkedReceipt,
  });
  assert.equal(badLinkEval.verdict, "fail");
  assert.ok(badLinkEval.rows.some((r) => r.id === "link" && r.status === "fail" && r.code === "agent"));
  assert.ok(badLinkEval.rows.some((r) => r.id === "scope" && r.status === "warn" && r.code === "seller-unknown"));
});

test("verifyOnChain checks eth_chainId and rejects non-https RPC URLs", async () => {
  assert.equal(isValidRpcUrl("https://mainnet.base.org"), true);
  assert.equal(isValidRpcUrl("http://mainnet.base.org"), false);
  assert.equal(isValidRpcUrl("https://user:pass@mainnet.base.org"), false);

  const fx = x402Fixture();
  const mockFetch = (chainIdHex) => async (_url, opts) => {
    const { method } = JSON.parse(opts.body);
    const map = {
      eth_chainId: chainIdHex,
      eth_getTransactionByHash: fx.tx,
      eth_getTransactionReceipt: fx.receipt,
      eth_getBlockByHash: fx.block,
      eth_blockNumber: "0x110",
    };
    return { ok: true, json: async () => ({ jsonrpc: "2.0", id: 1, result: map[method] }) };
  };

  const wrongChain = await verifyOnChain({
    chainKey: "mainnet",
    txHash: VEC.tx,
    fetchImpl: mockFetch("0x14a34"), // Base Sepolia instead of Base Mainnet
  });
  assert.equal(wrongChain.error, "chain-mismatch");

  const okRes = await verifyOnChain({
    chainKey: "mainnet",
    txHash: VEC.tx,
    mandateNote: VEC.mandate,
    receiptNote: VEC.receipt,
    fetchImpl: mockFetch("0x2105"),
  });
  assert.equal(okRes.result?.verdict, "ok");

  // Malformed JSON-RPC envelope (missing result key) -> rpc error
  const badEnvelope = await verifyOnChain({
    chainKey: "mainnet",
    txHash: VEC.tx,
    fetchImpl: async () => ({ ok: true, json: async () => ({ jsonrpc: "2.0", id: 1 }) }),
  });
  assert.equal(badEnvelope.error, "rpc");
});

function signTestEip191(
  messageBytes,
  privKey = 0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80n,
) {
  const P = 0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffefffffc2fn;
  const N = 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n;
  const GX = 0x79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798n;
  const GY = 0x483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8n;
  const D = privKey;
  const K = 0x0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20n;
  const mod = (a, m) => ((a % m) + m) % m;
  const inv = (a, m) => {
    let [t, nt, r, nr] = [0n, 1n, m, mod(a, m)];
    while (nr !== 0n) {
      const q = r / nr;
      [t, nt, r, nr] = [nt, t - q * nt, nr, r - q * nr];
    }
    return mod(t, m);
  };
  const add = (p1, p2) => {
    if (!p1) return p2;
    if (!p2) return p1;
    const [x1, y1] = p1;
    const [x2, y2] = p2;
    if (x1 === x2 && y1 !== y2) return null;
    const lam =
      x1 === x2
        ? mod(3n * x1 * x1 * inv(2n * y1, P), P)
        : mod((y2 - y1) * inv(x2 - x1, P), P);
    const x3 = mod(lam * lam - x1 - x2, P);
    return [x3, mod(lam * (x1 - x3) - y1, P)];
  };
  let acc = null;
  let cur = [GX, GY];
  for (let n = K; n > 0n; n >>= 1n) {
    if (n & 1n) acc = add(acc, cur);
    cur = add(cur, cur);
  }
  const [rx, ry] = acc;
  const r = rx % N;
  const z = BigInt("0x" + bytesToHex(eip191Hash(messageBytes)));
  let s = mod(inv(K, N) * (z + r * D), N);
  let v = 27 + Number(ry & 1n);
  if (s > N >> 1n) {
    s = N - s;
    v = v === 27 ? 28 : 27;
  }
  return "0x" + r.toString(16).padStart(64, "0") + s.toString(16).padStart(64, "0") + v.toString(16);
}

test("verifyMandateNote accepts official 6 + custom-<slug> and rejects unknown or malformed agent IDs", () => {
  assert.equal(AGENTS["claude-desktop"], "Claude Desktop");
  assert.equal(AGENTS.cursor, "Cursor");
  assert.equal(AGENTS["kura-worker"], "Kura Worker");

  const base = JSON.parse(VEC.mandate.message);
  const signedMandate = (agent) => {
    const message = JSON.stringify({ ...base, agent });
    return { message, signer: VEC.owner, sig: signTestEip191(mandateSigningBytes(message)) };
  };

  for (const ok of ["antigravity", "claude-code", "codex", "claude-desktop", "cursor", "kura-worker", "custom-research", "custom-a", "custom-" + "a".repeat(32)]) {
    assert.equal(agentIdOk(ok), true, ok);
    const res = verifyMandateNote(signedMandate(ok));
    assert.ok(res, ok);
    assert.equal(res.body.agent, ok);
  }
  for (const bad of ["other", "claude", "nobody", "custom-", "custom--a", "custom-a-", "custom-a--b", "custom-A", "toString", "constructor", "__proto__", "custom-" + "a".repeat(33)]) {
    assert.equal(agentIdOk(bad), false, bad);
    assert.equal(verifyMandateNote(signedMandate(bad)), null, bad);
  }

  // verifyReceiptNote도 동일한 agentIdOk 규칙을 적용하고, agentLabel은 프로토타입 키를 반환하지 않는다.
  const AGENT_PRIV = 0x59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690dn;
  const baseReceipt = JSON.parse(VEC.receipt.message);
  const signedReceipt = (agent) => {
    const message = JSON.stringify({ ...baseReceipt, agent });
    return { message, signer: VEC.agentAddress, sig: signTestEip191(receiptSigningBytes(message), AGENT_PRIV) };
  };
  for (const ok of ["antigravity", "claude-code", "codex", "claude-desktop", "cursor", "kura-worker", "custom-research"]) {
    const res = verifyReceiptNote(signedReceipt(ok));
    assert.ok(res, ok);
    assert.equal(res.body.agent, ok);
  }
  for (const bad of ["other", "custom-", "custom-A", "toString", "constructor", "__proto__", "   "]) {
    assert.equal(verifyReceiptNote(signedReceipt(bad)), null, bad);
  }
  assert.equal(agentLabel("claude-desktop"), "Claude Desktop");
  assert.equal(agentLabel("cursor"), "Cursor");
  assert.equal(agentLabel("kura-worker"), "Kura Worker");
  assert.equal(agentLabel("custom-research"), "custom-research");
  assert.equal(agentLabel("toString"), "toString");
  assert.equal(agentLabel("constructor"), "constructor");
  assert.equal(agentLabel("__proto__"), "__proto__");
});

test("verifyMandateNote supports optional auto_per_tx and rejects invalid values, key order, or unknown keys", () => {
  const base = JSON.parse(VEC.mandate.message);
  const sign = (obj) => {
    const message = JSON.stringify(obj);
    return { message, signer: VEC.owner, sig: signTestEip191(mandateSigningBytes(message)) };
  };

  // auto_per_tx 포함 신규 판: verifyMandateNote 통과 + evaluate verdict "ok" + i18n 문구 표시
  const withAuto = sign({ ...base, auto_per_tx: "1000000" });
  const verified = verifyMandateNote(withAuto);
  assert.ok(verified);
  assert.equal(verified.signer, VEC.owner);
  assert.equal(verified.body.auto_per_tx, "1000000");

  const txFact = readTx(x402Fixture(), CHAINS.mainnet, { nonce: VEC.nonce });
  const res = evaluate({
    chain: CHAINS.mainnet,
    txFact,
    mandateNote: withAuto,
    receiptNote: VEC.receipt,
  });
  assert.equal(res.verdict, "ok");
  assert.equal(res.mandate?.auto_per_tx, "1000000");
  assert.equal(res.rows.every((row) => row.status === "ok"), true);

  const mandateRow = res.rows.find((row) => row.id === "mandate");
  assert.ok(COPY.ko.why["mandate:"](mandateRow.data).includes(" · 자율 건당 1 USDC · "));
  assert.ok(COPY.en.why["mandate:"](mandateRow.data).includes(" · autopay 1 USDC/tx · "));
  assert.equal(COPY.ko.d.autoPerTx, "자율 건당 한도");
  assert.equal(COPY.en.d.autoPerTx, "Autopay per tx");

  // 기존 v1 판(auto_per_tx 없음)은 자율 건당 문구 미포함
  const v1Row = evaluate({ chain: CHAINS.mainnet, txFact, mandateNote: VEC.mandate, receiptNote: VEC.receipt })
    .rows.find((row) => row.id === "mandate");
  assert.equal(COPY.ko.why["mandate:"](v1Row.data).includes("자율 건당"), false);
  assert.equal(COPY.en.why["mandate:"](v1Row.data).includes("autopay"), false);

  // 잘못된 auto_per_tx 값 거부 ("0", null, "", "01", 음수, 숫자, u64 초과)
  for (const bad of ["0", null, "", "01", "-1", 1000000, "18446744073709551616"]) {
    assert.equal(verifyMandateNote(sign({ ...base, auto_per_tx: bad })), null, `bad=${String(bad)}`);
  }

  // 키 순서 뒤바뀜 (auto_per_tx가 revoked 앞) 거부
  const { revoked, ...beforeRevoked } = base;
  const wrongOrder = sign({ ...beforeRevoked, auto_per_tx: "1000000", revoked });
  assert.equal(verifyMandateNote(wrongOrder), null);

  // 알 수 없는 키 포함 거부 (auto_per_tx 유무 모두)
  assert.equal(verifyMandateNote(sign({ ...base, extra: "1" })), null);
  assert.equal(verifyMandateNote(sign({ ...base, auto_per_tx: "1000000", extra: "1" })), null);
});

test("normalizeSeller and normalizeOriginParts enforce strict ASCII/IPv6 host rules", () => {
  // 와일드카드·비-ASCII·빈 레이블·역슬래시·쉼표·공백/제어문자·잘못된 IPv6 거부
  for (const bad of [
    "https://*.example.com",
    "https://api.*.example.com",
    "https://한글.kr",
    "https://\u212a.example.com",
    "https://a..b.com",
    "https://.example.com",
    "https://a.com\\b",
    "https://a.com,b.com",
    "http://[::1*]:8080",
    "http://[]/",
    "https://[cafe]",
    "https://[::::]",
    "https://[:]",
    "https://[::1].",
    "https://::1",
    "https://api.example.com..",
    "https://[::1",
    "https://[::1]extra",
  ]) {
    assert.equal(normalizeSeller(bad), null, bad);
  }
  assert.equal(normalizeOriginParts("https", "a b.com", null, false), null);
  assert.equal(normalizeOriginParts("https", "a\x00.com", null, false), null);
  assert.equal(normalizeOriginParts("https", "a\\b.com", null, false), null);
  assert.equal(normalizeOriginParts("https", "한글.kr", null, false), null);
  assert.equal(normalizeOriginParts("https", "*.example.com", null, false), null);
  assert.equal(normalizeOriginParts("https", "a..b.com", null, false), null);
  assert.equal(normalizeOriginParts("https", "api.example.com..", null, false), null);
  assert.equal(normalizeOriginParts("https", ".example.com", null, false), null);
  assert.equal(normalizeOriginParts("https", "[::::]", null, false), null);
  assert.equal(normalizeOriginParts("https", "[:]", null, false), null);
  assert.equal(originOfUrl("https://@api.example.com/pay"), null);
  assert.equal(originOfUrl("https:///@api.example.com/pay"), null);
  assert.equal(originOfUrl("https://\\@api.example.com/pay"), null);
  assert.equal(originOfUrl("https://user@api.example.com/pay"), null);
  assert.equal(originOfUrl("https://api.example.com/@user?a=x@y"), "https://api.example.com");
  assert.equal(
    normalizeEvmAddress("0XAbCdEF0123456789aBcDeF0123456789AbCdEf01"),
    "0xabcdef0123456789abcdef0123456789abcdef01",
  );
  assert.equal(
    normalizeSeller("0XAbCdEF0123456789aBcDeF0123456789AbCdEf01"),
    "0xabcdef0123456789abcdef0123456789abcdef01",
  );

  // Punycode ASCII 및 IPv6 리터럴 정상 통과(RFC 5952 압축 포함)
  assert.equal(normalizeSeller("https://xn--80ak6aa92e.com"), "https://xn--80ak6aa92e.com");
  assert.equal(normalizeSeller("https://XN--80AK6AA92E.COM:443/"), "https://xn--80ak6aa92e.com");
  assert.equal(normalizeSeller("http://[::1]:8080"), "http://[::1]:8080");
  assert.equal(normalizeSeller("http://[::1]:80/"), "http://[::1]");
  assert.equal(normalizeSeller("https://[2001:0db8::1]:443/"), "https://[2001:db8::1]");
  assert.equal(normalizeSeller("https://[2001:db8::1]:443/"), "https://[2001:db8::1]");
  assert.equal(normalizeSeller("https://[::ffff:127.0.0.1]/"), "https://[::ffff:127.0.0.1]");
  assert.equal(normalizeSeller("https://[::ffff:7f00:1]/"), "https://[::ffff:127.0.0.1]");
  assert.equal(normalizeSeller("https://[::ffff:0:0]/"), "https://[::ffff:0.0.0.0]");
  assert.equal(originOfUrl("https://[::ffff:127.0.0.1]/pay"), "https://[::ffff:127.0.0.1]");
  assert.equal(normalizeSeller("https://api.example.com."), "https://api.example.com");
  assert.equal(normalizeOriginParts("http", "::1", 8080, false), "http://[::1]:8080");
  assert.equal(normalizeOriginParts("https", "2001:0db8::1", null, false), "https://[2001:db8::1]");
});

test("readTx rejects 0x-input ETH calls with logs (e.g. WETH receive deposit)", () => {
  const wethDepositTopic = "0xe1fffcc4923d04b559f4d29a8bfc6cda04eb5b0d3c460751c2402c5c5cc9109c";
  const baseTx = {
    hash: VEC.tx,
    from: VEC.owner,
    to: "0x4200000000000000000000000000000000000006",
    input: "0x",
    value: "0xde0b6b3a7640000",
  };
  const withLogs = readTx(
    {
      tx: baseTx,
      receipt: {
        transactionHash: VEC.tx,
        status: "0x1",
        blockNumber: "0x10",
        logs: [
          {
            address: baseTx.to,
            topics: [wethDepositTopic, padAddr(VEC.owner)],
            data: padUint(10n ** 18n),
          },
        ],
      },
      block: { timestamp: "0x6553f100" },
      latestBlock: 20,
    },
    CHAINS.mainnet,
  );
  assert.equal(withLogs.shape, "unsupported");
  assert.equal(withLogs.kind, null);

  const plainEoa = readTx(
    {
      tx: baseTx,
      receipt: { transactionHash: VEC.tx, status: "0x1", blockNumber: "0x10", logs: [] },
      block: { timestamp: "0x6553f100" },
      latestBlock: 20,
    },
    CHAINS.mainnet,
  );
  assert.equal(plainEoa.shape, "");
  assert.equal(plainEoa.kind, "eth");
  assert.equal(plainEoa.amount, 10n ** 18n);
});

test("normalizeTxHash accepts uppercase 0X prefix and parseInput rejects duplicate query keys", () => {
  const upperHash = "0X" + VEC.tx.slice(2).toUpperCase();
  assert.equal(normalizeTxHash(upperHash), VEC.tx);

  const direct = parseInput(upperHash);
  assert.equal(direct?.tx, VEC.tx);

  const viaFrag = parseInput(`#v=1&net=mainnet&tx=${upperHash}`);
  assert.equal(viaFrag?.tx, VEC.tx);
  assert.equal(viaFrag?.net, "mainnet");

  // 중복 쿼리 키(v · tx · net · m · r) 모두 거부
  assert.equal(parseInput(`#v=1&v=1&tx=${VEC.tx}`), null);
  assert.equal(parseInput(`#v=1&tx=${VEC.tx}&tx=${VEC.tx}`), null);
  assert.equal(parseInput(`#v=1&net=mainnet&net=sepolia&tx=${VEC.tx}`), null);
  assert.equal(parseInput(`#v=1&tx=${VEC.tx}&m=abc&m=def`), null);
  assert.equal(parseInput(`#v=1&tx=${VEC.tx}&r=abc&r=def`), null);
});
