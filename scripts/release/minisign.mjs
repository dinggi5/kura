// Tauri 업데이터가 쓰는 minisign 공개키·서명 해석과 검증(앱의 검증과 같은 규칙).
// 형식: base64(텍스트 파일) — 공개키 본문 42바이트, 서명 본문 74바이트, 전역 서명 64바이트.

import { createHash, createPublicKey, verify } from "node:crypto";

const B64 = /^[A-Za-z0-9+/]+={0,2}$/;

function decode(b64, what) {
  const text = b64.trim();
  if (!B64.test(text) || text.length % 4 !== 0) throw new Error(`${what}: base64 형식이 아니다`);
  return Buffer.from(text, "base64");
}

function lines(b64, count, what) {
  const text = decode(b64, what).toString("utf8").replace(/\r\n/g, "\n").replace(/\n$/, "");
  const out = text.split("\n");
  if (out.length !== count) throw new Error(`${what}: 줄 수가 ${count}이 아니다`);
  if (!out[0].startsWith("untrusted comment: ")) throw new Error(`${what}: 머리말이 없다`);
  return out;
}

export function parsePublicKey(pubkey) {
  const raw = decode(lines(pubkey, 2, "공개키")[1], "공개키 본문");
  if (raw.length !== 42 || raw.toString("latin1", 0, 2) !== "Ed") {
    throw new Error("공개키: Ed25519 minisign 키가 아니다");
  }
  return {
    keyId: raw.subarray(2, 10).toString("hex"),
    key: createPublicKey({
      key: { kty: "OKP", crv: "Ed25519", x: raw.subarray(10).toString("base64url") },
      format: "jwk",
    }),
  };
}

export function parseSignature(signature) {
  const [, body, trusted, global] = lines(signature, 4, "서명");
  const raw = decode(body, "서명 본문");
  // «ED»는 BLAKE2b-512 해시에 서명한 형식이다. Tauri 서명 도구는 항상 이 형식을 쓴다.
  if (raw.length !== 74 || raw.toString("latin1", 0, 2) !== "ED") {
    throw new Error("서명: 해시 서명(ED) 형식이 아니다");
  }
  const prefix = "trusted comment: ";
  if (!trusted.startsWith(prefix)) throw new Error("서명: trusted comment가 없다");
  const globalSig = decode(global, "전역 서명");
  if (globalSig.length !== 64) throw new Error("서명: 전역 서명 길이가 다르다");
  return {
    keyId: raw.subarray(2, 10).toString("hex"),
    sig: raw.subarray(10),
    comment: trusted.slice(prefix.length),
    globalSig,
  };
}

/** 실패하면 던진다. 성공하면 서명에 봉인된 trusted comment를 돌려준다. */
export function verifyMinisign(bytes, signature, pubkey) {
  const pub = parsePublicKey(pubkey);
  const sig = parseSignature(signature);
  if (sig.keyId !== pub.keyId) {
    throw new Error(`서명 키 ${sig.keyId}가 앱에 든 공개키 ${pub.keyId}와 다르다`);
  }
  const hash = createHash("blake2b512").update(bytes).digest();
  if (!verify(null, hash, pub.key, sig.sig)) throw new Error("서명이 파일 내용과 맞지 않는다");
  const sealed = Buffer.concat([sig.sig, Buffer.from(sig.comment, "utf8")]);
  if (!verify(null, sealed, pub.key, sig.globalSig)) throw new Error("trusted comment가 바뀌었다");
  return sig.comment;
}
