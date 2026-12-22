// 순수 JavaScript(외부 의존성 없음) Keccak-256 · EIP-191 · secp256k1 ecrecover · SHA-256.
// 개인정보 보호 정책상 CDN을 부르지 않고 브라우저와 Node에서 동일하게 동작한다.

const MASK64 = (1n << 64n) - 1n;

// Keccak-f[1600] 24라운드 상수.
const RC = [
  0x0000000000000001n, 0x0000000000008082n, 0x800000000000808an, 0x8000000080008000n,
  0x000000000000808bn, 0x0000000080000001n, 0x8000000080008081n, 0x8000000000008009n,
  0x000000000000008an, 0x0000000000000088n, 0x0000000080008009n, 0x000000008000000an,
  0x000000008000808bn, 0x800000000000008bn, 0x8000000000008089n, 0x8000000000008003n,
  0x8000000000008002n, 0x8000000000000080n, 0x000000000000800an, 0x800000008000000an,
  0x8000000080008081n, 0x8000000000008080n, 0x0000000080000001n, 0x8000000080008008n,
];

const RHO = [
  0, 1, 62, 28, 27, 36, 44, 6, 55, 20, 3, 10, 43, 25, 39, 41, 45, 15, 21, 8, 18, 2, 61, 56, 14,
];

const PI = [
  0, 10, 20, 5, 15, 16, 1, 11, 21, 6, 7, 17, 2, 12, 22, 23, 8, 18, 3, 13, 14, 24, 9, 19, 4,
];

function rotl64(x, n) {
  if (n === 0) return x;
  const s = BigInt(n);
  return ((x << s) | (x >> (64n - s))) & MASK64;
}

function keccakF1600(st) {
  const c = new Array(5);
  const b = new Array(25);
  for (let round = 0; round < 24; round++) {
    for (let x = 0; x < 5; x++) {
      c[x] = st[x] ^ st[x + 5] ^ st[x + 10] ^ st[x + 15] ^ st[x + 20];
    }
    for (let x = 0; x < 5; x++) {
      const d = c[(x + 4) % 5] ^ rotl64(c[(x + 1) % 5], 1);
      for (let y = 0; y < 25; y += 5) st[x + y] ^= d;
    }
    for (let i = 0; i < 25; i++) {
      b[PI[i]] = rotl64(st[i], RHO[i]);
    }
    for (let y = 0; y < 25; y += 5) {
      for (let x = 0; x < 5; x++) {
        st[y + x] = b[y + x] ^ ((~b[y + ((x + 1) % 5)] & MASK64) & b[y + ((x + 2) % 5)]);
      }
    }
    st[0] ^= RC[round];
  }
}

/** 이더리움 Keccak-256 (0x01 패딩). */
export function keccak256(bytes) {
  const rate = 136;
  const st = new Array(25).fill(0n);
  const absorb = (block) => {
    for (let i = 0; i < 17; i++) {
      let lane = 0n;
      const off = i * 8;
      for (let j = 7; j >= 0; j--) lane = (lane << 8n) | BigInt(block[off + j]);
      st[i] ^= lane;
    }
    keccakF1600(st);
  };
  let off = 0;
  while (off + rate <= bytes.length) {
    absorb(bytes.subarray(off, off + rate));
    off += rate;
  }
  const tail = new Uint8Array(rate);
  tail.set(bytes.subarray(off));
  tail[bytes.length - off] = 0x01;
  tail[rate - 1] |= 0x80;
  absorb(tail);
  const out = new Uint8Array(32);
  for (let i = 0; i < 4; i++) {
    let lane = st[i];
    for (let j = 0; j < 8; j++) {
      out[i * 8 + j] = Number(lane & 0xffn);
      lane >>= 8n;
    }
  }
  return out;
}

export function bytesToHex(bytes) {
  let s = "";
  for (const b of bytes) s += b.toString(16).padStart(2, "0");
  return s;
}

export function utf8(str) {
  return new TextEncoder().encode(str);
}

/** EIP-191 personal_sign 다이제스트(keccak256("\x19Ethereum Signed Message:\n" + len + msg)). */
export function eip191Hash(message) {
  const prefix = utf8(`\x19Ethereum Signed Message:\n${message.length}`);
  const buf = new Uint8Array(prefix.length + message.length);
  buf.set(prefix, 0);
  buf.set(message, prefix.length);
  return keccak256(buf);
}

// ── secp256k1 ecrecover (Jacobian 좌표 BigInt 연산) ───────────────────────────────────────────

const P = 0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffefffffc2fn;
const N = 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n;
const HALF_N = N >> 1n;
const SQRT_EXP = (P + 1n) >> 2n;
const GX = 0x79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798n;
const GY = 0x483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8n;

function mod(a, m) {
  const r = a % m;
  return r >= 0n ? r : r + m;
}

function modPow(base, exp, m) {
  let r = 1n;
  let b = mod(base, m);
  let e = exp;
  while (e > 0n) {
    if (e & 1n) r = (r * b) % m;
    b = (b * b) % m;
    e >>= 1n;
  }
  return r;
}

function modInv(a, m) {
  let t = 0n;
  let newT = 1n;
  let r = m;
  let newR = mod(a, m);
  while (newR !== 0n) {
    const q = r / newR;
    [t, newT] = [newT, t - q * newT];
    [r, newR] = [newR, r - q * newR];
  }
  if (r !== 1n) return null;
  return mod(t, m);
}

const INF = [0n, 1n, 0n];

function pointDouble([x1, y1, z1]) {
  if (z1 === 0n || y1 === 0n) return INF;
  const y1Sq = (y1 * y1) % P;
  const s = (4n * x1 * y1Sq) % P;
  const m = (3n * x1 * x1) % P; // secp256k1은 a = 0
  const x3 = mod(m * m - 2n * s, P);
  const y3 = mod(m * (s - x3) - 8n * y1Sq * y1Sq, P);
  const z3 = (2n * y1 * z1) % P;
  return [x3, y3, z3];
}

function pointAdd(p1, p2) {
  const [x1, y1, z1] = p1;
  const [x2, y2, z2] = p2;
  if (z1 === 0n) return p2;
  if (z2 === 0n) return p1;
  const z1Sq = (z1 * z1) % P;
  const z2Sq = (z2 * z2) % P;
  const u1 = (x1 * z2Sq) % P;
  const u2 = (x2 * z1Sq) % P;
  const s1 = (y1 * z2Sq * z2) % P;
  const s2 = (y2 * z1Sq * z1) % P;
  if (u1 === u2) return s1 === s2 ? pointDouble(p1) : INF;
  const h = mod(u2 - u1, P);
  const r = mod(s2 - s1, P);
  const h2 = (h * h) % P;
  const h3 = (h2 * h) % P;
  const u1h2 = (u1 * h2) % P;
  const x3 = mod(r * r - h3 - 2n * u1h2, P);
  const y3 = mod(r * (u1h2 - x3) - s1 * h3, P);
  const z3 = (h * z1 * z2) % P;
  return [x3, y3, z3];
}

function pointMul(p, k) {
  let acc = INF;
  let cur = p;
  let n = k;
  while (n > 0n) {
    if (n & 1n) acc = pointAdd(acc, cur);
    cur = pointDouble(cur);
    n >>= 1n;
  }
  return acc;
}

function toAffine([x, y, z]) {
  if (z === 0n) return null;
  const zInv = modInv(z, P);
  if (zInv === null) return null;
  const zInv2 = (zInv * zInv) % P;
  const zInv3 = (zInv2 * zInv) % P;
  return [(x * zInv2) % P, (y * zInv3) % P];
}

function bigintTo32Bytes(n) {
  const out = new Uint8Array(32);
  let v = n;
  for (let i = 31; i >= 0; i--) {
    out[i] = Number(v & 0xffn);
    v >>= 8n;
  }
  return out;
}

/**
 * EIP-191 서명(`0x` + 130자리 소문자 hex, v∈{27,28}, low-s)에서 소문자 EVM 주소를 복원한다.
 * Kura Rust(`agents::recover`)와 동일한 정규화 조건을 적용한다.
 */
export function recoverEip191(message, sigHex) {
  if (typeof sigHex !== "string" || !/^0x[0-9a-f]{130}$/.test(sigHex)) return null;
  const r = BigInt("0x" + sigHex.slice(2, 66));
  const s = BigInt("0x" + sigHex.slice(66, 130));
  const v = parseInt(sigHex.slice(130, 132), 16);
  if (v !== 27 && v !== 28) return null;
  if (r < 1n || r >= N || s < 1n || s > HALF_N) return null;

  const x = r;
  const y2 = mod(modPow(x, 3n, P) + 7n, P);
  let y = modPow(y2, SQRT_EXP, P);
  if ((y * y) % P !== y2) return null;
  const recId = BigInt(v - 27);
  if ((y & 1n) !== recId) y = P - y;

  const digest = eip191Hash(message);
  const e = BigInt("0x" + bytesToHex(digest)) % N;
  const rInv = modInv(r, N);
  if (rInv === null) return null;
  const u1 = mod(-e * rInv, N);
  const u2 = mod(s * rInv, N);
  const q = toAffine(pointAdd(pointMul([GX, GY, 1n], u1), pointMul([x, y, 1n], u2)));
  if (!q) return null;

  const pub = new Uint8Array(64);
  pub.set(bigintTo32Bytes(q[0]), 0);
  pub.set(bigintTo32Bytes(q[1]), 32);
  const hash = keccak256(pub);
  return "0x" + bytesToHex(hash.subarray(12));
}

/** Web Crypto SHA-256 (브라우저 및 Node 20+ 공용). */
export async function sha256Hex(bytes) {
  const buf = await globalThis.crypto.subtle.digest("SHA-256", bytes);
  return bytesToHex(new Uint8Array(buf));
}
