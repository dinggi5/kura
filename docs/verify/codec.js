// Kura 검증기 코덱 — base64url, 링크 파싱, 위임장·영수증 정규화 및 서명 검증.
// 규칙 정본: packages/kura-shared/src/{agent,guard,verify_link}.rs 및 src-tauri/src/{agents/mandate,history/receipt}.rs.

import { recoverEip191, utf8 } from "./crypto.js";

export const AGENTS = {
  antigravity: "Antigravity", "claude-code": "Claude Code", codex: "Codex",
  "claude-desktop": "Claude Desktop", cursor: "Cursor", "kura-worker": "Kura Worker",
};

const CUSTOM_AGENT_RE = /^custom-[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$/;

export function agentIdOk(id) {
  return typeof id === "string" && (Object.hasOwn(AGENTS, id) || (CUSTOM_AGENT_RE.test(id) && !id.includes("--")));
}

export function agentLabel(id) {
  return typeof id === "string" && Object.hasOwn(AGENTS, id) ? AGENTS[id] : String(id ?? "");
}

const MAX_NOTE_B64_CHARS = 24 * 1024;
const MAX_RECEIPT_BYTES = 8 * 1024;
const MAX_MANDATE_BYTES = 16 * 1024;
const MAX_MANDATE_SELLERS = 16;
const U64_MAX = (1n << 64n) - 1n;

const MANDATE_KEYS = [
  "v", "kind", "id", "chain_id", "owner", "agent", "agent_address",
  "budget", "daily", "sellers", "expires_at", "issued_at", "prev", "revoked",
];

const RECEIPT_KEYS = new Set([
  "v", "kind", "chain_id", "nonce", "settle_tx", "pay_to", "amount",
  "method", "url", "received_at", "sha256", "bytes", "content_type", "project", "agent",
]);

export function b64urlDecode(str) {
  if (typeof str !== "string" || !str || str.length > MAX_NOTE_B64_CHARS) return null;
  if (!/^[A-Za-z0-9_-]+$/.test(str)) return null;
  const rem = str.length % 4;
  if (rem === 1) return null;
  const padded = str.replace(/-/g, "+").replace(/_/g, "/") + (rem ? "=".repeat(4 - rem) : "");
  try {
    const bin = atob(padded);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  } catch {
    return null;
  }
}

export function b64urlEncode(bytes) {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function normalizeEvmAddress(raw) {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  if (!/^0[xX][0-9a-fA-F]{40}$/.test(s)) return null;
  const lower = s.toLowerCase();
  if (lower === "0x0000000000000000000000000000000000000000") return null;
  return lower;
}

export function normalizeTxHash(raw) {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  if (!/^0[xX][0-9a-fA-F]{64}$/.test(s)) return null;
  return s.toLowerCase();
}

export const normalizeBytes32 = normalizeTxHash;

/** Rust `kura_shared::normalize_origin_parts` + `normalize_seller` 동일 규칙. */
export function normalizeOriginParts(schemeRaw, hostRaw, port, hasUserinfo) {
  if (hasUserinfo) return null;
  const scheme = String(schemeRaw).trim().toLowerCase();
  if (scheme !== "http" && scheme !== "https") return null;
  const raw = String(hostRaw).trim();
  if (!raw || /[^\x21-\x7e]/.test(raw)) return null;
  const lower = raw.toLowerCase();
  let hostRepr;
  if (lower.startsWith("[") || lower.includes(":")) {
    const inner = lower.startsWith("[") ? (lower.endsWith("]") ? lower.slice(1, -1) : "") : lower;
    if (!inner || !inner.includes(":") || !/^[0-9a-f:.]+$/.test(inner)) return null;
    try {
      hostRepr = new URL(`http://[${inner}]`).hostname.replace(
        /^\[::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})\]$/,
        (_, h, l) => `[::ffff:${parseInt(h, 16) >> 8}.${parseInt(h, 16) & 255}.${parseInt(l, 16) >> 8}.${parseInt(l, 16) & 255}]`,
      );
    } catch { return null; }
  } else {
    const bare = lower.endsWith(".") ? lower.slice(0, -1) : lower;
    if (!bare || !bare.split(".").every((l) => l.length > 0 && /^[a-z0-9-]+$/.test(l))) return null;
    hostRepr = bare;
  }
  const explicitPort = (scheme === "http" && port === 80) || (scheme === "https" && port === 443) ? null : port;
  return explicitPort != null ? `${scheme}://${hostRepr}:${explicitPort}` : `${scheme}://${hostRepr}`;
}

export function normalizeSeller(raw) {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  if (s.startsWith("0x") || s.startsWith("0X")) return normalizeEvmAddress(s);
  const sep = s.indexOf("://");
  if (sep < 1) return null;
  const scheme = s.slice(0, sep);
  let rest = s.slice(sep + 3);
  if (rest.endsWith("/")) rest = rest.slice(0, -1);
  if (!rest || /[/?#@]/.test(rest)) return null;
  let splitAt = -1;
  if (rest.startsWith("[")) {
    const end = rest.indexOf("]");
    if (end >= 0 && rest[end + 1] === ":") splitAt = end + 1;
  } else {
    if (rest.indexOf(":") !== rest.lastIndexOf(":")) return null;
    splitAt = rest.lastIndexOf(":");
  }
  let host = rest;
  let port = null;
  if (splitAt >= 0 && splitAt < rest.length && rest[splitAt] === ":") {
    const portStr = rest.slice(splitAt + 1);
    if (!/^\d{1,5}$/.test(portStr)) return null;
    const p = Number(portStr);
    if (!Number.isInteger(p) || p < 0 || p > 65535) return null;
    host = rest.slice(0, splitAt);
    port = p;
  }
  return normalizeOriginParts(scheme, host, port, false);
}

/** 영수증 URL에서 정규화된 판매자 origin 추출. */
export function originOfUrl(rawUrl) {
  if (typeof rawUrl !== "string" || !rawUrl.trim()) return null;
  const sep = rawUrl.indexOf("://");
  const auth = sep < 1 ? "" : rawUrl.slice(sep + 3).replace(/^[/\\]+/, "").split(/[/?#\\]/, 1)[0];
  if (!auth || auth.includes("@")) return null;
  try {
    const u = new URL(rawUrl);
    return normalizeOriginParts(u.protocol.replace(/:$/, ""), u.hostname, u.port ? Number(u.port) : null, Boolean(u.username || u.password));
  } catch { return null; }
}

function prefixedBytes(prefix, message) {
  const p = utf8(prefix);
  const b = utf8(message);
  const out = new Uint8Array(p.length + b.length);
  out.set(p, 0);
  out.set(b, p.length);
  return out;
}

export const mandateSigningBytes = (message) => prefixedBytes("Kura/mandate/v1\0", message);
export const receiptSigningBytes = (message) => prefixedBytes("Kura/receipt/v1\0", message);

const isPlainObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const isNonNegSafeInt = (v) => typeof v === "number" && Number.isSafeInteger(v) && v >= 0;

function unitsOk(s) {
  if (typeof s !== "string" || !s || s.length > 20 || !/^\d+$/.test(s)) return false;
  if (s !== "0" && s.startsWith("0")) return false;
  try {
    return BigInt(s) <= U64_MAX;
  } catch {
    return false;
  }
}

/** 십진수 금액 문자열(예: "0.01", "10")을 지정 소수 자릿수의 정확한 BigInt로 바꾼다. */
export function parseDecimalUnits(raw, decimals) {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  const m = /^(\d+)(?:\.(\d+))?$/.exec(s);
  if (!m) return null;
  const intPart = m[1];
  const fracPart = m[2] ?? "";
  if (fracPart.length > decimals) return null;
  return BigInt(intPart + fracPart.padEnd(decimals, "0"));
}

/** 최소 단위 BigInt를 사람이 읽는 십진 문자열(끝 0 제거)로 바꾼다. */
export function formatUnits(value, decimals) {
  if (typeof value !== "bigint" || value < 0n) return "0";
  const s = value.toString().padStart(decimals + 1, "0");
  const head = s.slice(0, s.length - decimals);
  const tail = s.slice(s.length - decimals).replace(/0+$/, "");
  return tail ? `${head}.${tail}` : head;
}

function checkSignedNoteShape(note, maxMsgBytes) {
  if (!isPlainObject(note)) return false;
  const keys = Object.keys(note);
  if (keys.length !== 3 || !keys.includes("message") || !keys.includes("signer") || !keys.includes("sig")) {
    return false;
  }
  if (typeof note.message !== "string" || typeof note.signer !== "string" || typeof note.sig !== "string") {
    return false;
  }
  const msgBytes = utf8(note.message).length;
  return msgBytes > 0 && msgBytes <= maxMsgBytes;
}

/**
 * 위임장(SignedNote) 서명·정규화·스키마를 Rust `mandate::parse_note`와 동일하게 검증한다.
 * 통과하면 `{ body, signer }`, 실패하면 `null`.
 */
export function verifyMandateNote(note) {
  if (!checkSignedNoteShape(note, MAX_MANDATE_BYTES)) return null;
  let raw;
  try {
    raw = JSON.parse(note.message);
  } catch {
    return null;
  }
  if (!isPlainObject(raw)) return null;
  const keys = Object.keys(raw);
  const hasAuto = Object.hasOwn(raw, "auto_per_tx");
  if (
    keys.length !== MANDATE_KEYS.length + (hasAuto ? 1 : 0) ||
    !MANDATE_KEYS.every((k) => Object.hasOwn(raw, k))
  ) {
    return null;
  }
  if (
    raw.v !== 1 ||
    raw.kind !== "kura.mandate" ||
    typeof raw.id !== "string" ||
    !raw.id.startsWith("m-") ||
    !isNonNegSafeInt(raw.chain_id) ||
    typeof raw.owner !== "string" ||
    normalizeEvmAddress(raw.owner) !== raw.owner ||
    note.signer !== raw.owner ||
    !agentIdOk(raw.agent) ||
    typeof raw.agent_address !== "string" ||
    normalizeEvmAddress(raw.agent_address) !== raw.agent_address ||
    !unitsOk(raw.budget) ||
    !unitsOk(raw.daily) ||
    (hasAuto && (!unitsOk(raw.auto_per_tx) || raw.auto_per_tx === "0")) ||
    typeof raw.revoked !== "boolean" ||
    (!raw.revoked && raw.budget === "0") ||
    !Array.isArray(raw.sellers) ||
    raw.sellers.length > MAX_MANDATE_SELLERS ||
    !isNonNegSafeInt(raw.expires_at) ||
    !isNonNegSafeInt(raw.issued_at) ||
    typeof raw.prev !== "string"
  ) {
    return null;
  }
  for (let i = 0; i < raw.sellers.length; i++) {
    const s = raw.sellers[i];
    if (typeof s !== "string" || normalizeSeller(s) !== s) return null;
    if (i > 0 && !(raw.sellers[i - 1] < s)) return null;
  }
  const canonObj = {
    v: raw.v, kind: raw.kind, id: raw.id, chain_id: raw.chain_id, owner: raw.owner,
    agent: raw.agent, agent_address: raw.agent_address, budget: raw.budget, daily: raw.daily,
    sellers: raw.sellers, expires_at: raw.expires_at, issued_at: raw.issued_at, prev: raw.prev, revoked: raw.revoked,
  };
  if (hasAuto) canonObj.auto_per_tx = raw.auto_per_tx;
  if (JSON.stringify(canonObj) !== note.message) return null;
  const recovered = recoverEip191(mandateSigningBytes(note.message), note.sig);
  if (!recovered || recovered !== raw.owner) return null;
  return { body: raw, signer: recovered };
}

/**
 * 조달 영수증(SignedNote) 서명과 스키마를 Rust `receipt::verify`와 동일하게 검증한다.
 * 통과하면 `{ body, signer }`, 실패하면 `null`.
 */
export function verifyReceiptNote(note) {
  if (!checkSignedNoteShape(note, MAX_RECEIPT_BYTES)) return null;
  let raw;
  try {
    raw = JSON.parse(note.message);
  } catch {
    return null;
  }
  if (!isPlainObject(raw)) return null;
  for (const k of Object.keys(raw)) {
    if (!RECEIPT_KEYS.has(k)) return null;
  }
  const settleTx = raw.settle_tx === undefined ? "" : raw.settle_tx;
  const project = raw.project === undefined ? "" : raw.project;
  const payTo = normalizeEvmAddress(raw.pay_to);
  const nonce = normalizeBytes32(raw.nonce);
  const amountUnits = parseDecimalUnits(raw.amount, 6);
  if (
    raw.v !== 1 ||
    raw.kind !== "kura.receipt" ||
    !isNonNegSafeInt(raw.chain_id) ||
    !nonce ||
    typeof settleTx !== "string" ||
    (settleTx !== "" && !normalizeTxHash(settleTx)) ||
    !payTo ||
    amountUnits === null ||
    typeof raw.method !== "string" ||
    !raw.method.trim() ||
    typeof raw.url !== "string" ||
    !isNonNegSafeInt(raw.received_at) ||
    typeof raw.sha256 !== "string" ||
    !/^[0-9a-f]{64}$/.test(raw.sha256) ||
    !isNonNegSafeInt(raw.bytes) ||
    typeof raw.content_type !== "string" ||
    typeof project !== "string" ||
    !agentIdOk(raw.agent)
  ) {
    return null;
  }
  const claimedSigner = normalizeEvmAddress(note.signer);
  if (!claimedSigner) return null;
  const recovered = recoverEip191(receiptSigningBytes(note.message), note.sig);
  if (!recovered || recovered !== claimedSigner) return null;
  return {
    body: {
      ...raw,
      nonce,
      pay_to: payTo,
      settle_tx: settleTx ? normalizeTxHash(settleTx) : "",
      project,
      amountUnits,
    },
    signer: recovered,
  };
}

function decodeNoteParam(b64) {
  const bytes = b64urlDecode(b64);
  if (!bytes) return { ok: false };
  try {
    const parsed = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    return isPlainObject(parsed) ? { ok: true, value: parsed } : { ok: false };
  } catch {
    return { ok: false };
  }
}

/**
 * 사용자 입력(검증 링크 전체, `#...` 프래그먼트, 또는 순수 `0x` 64-hex tx 해시)을 해석한다.
 */
export function parseInput(raw) {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  if (!s) return null;

  const directTx = normalizeTxHash(s);
  if (directTx) {
    return { tx: directTx, net: null, mandate: null, receipt: null, badMandate: false, badReceipt: false, frag: null };
  }

  let frag = null;
  if (s.startsWith("#")) {
    frag = s.slice(1);
  } else if (s.includes("#")) {
    try {
      const u = new URL(s);
      frag = u.hash.startsWith("#") ? u.hash.slice(1) : "";
    } catch {
      return null;
    }
  } else if (s.startsWith("v=") || s.startsWith("tx=") || s.startsWith("net=")) {
    frag = s;
  } else {
    return null;
  }

  const params = new URLSearchParams(frag);
  const seen = new Set();
  for (const [k] of params) { if (seen.has(k)) return null; seen.add(k); }
  const v = params.get("v");
  if (v !== null && v !== "1") return null;
  const tx = normalizeTxHash(params.get("tx") ?? "");
  if (!tx) return null;
  const netRaw = params.get("net");
  let net = null;
  if (netRaw !== null) {
    if (netRaw !== "mainnet" && netRaw !== "sepolia") return null;
    net = netRaw;
  }
  let mandate = null;
  let receipt = null;
  let badMandate = false;
  let badReceipt = false;
  if (params.has("m")) {
    const dec = decodeNoteParam(params.get("m"));
    if (dec.ok) mandate = dec.value;
    else badMandate = true;
  }
  if (params.has("r")) {
    const dec = decodeNoteParam(params.get("r"));
    if (dec.ok) receipt = dec.value;
    else badReceipt = true;
  }
  return { tx, net, mandate, receipt, badMandate, badReceipt, frag };
}
