#!/usr/bin/env node
// latest.json 생성·검증 — 서명이 앱에 든 공개키로 실제 검증된 파일만 싣는다.
//
//   create --out F --conf tauri.conf.json --version V --base-url U --notes F <타깃>=<파일> ...
//   guard  --live F <타깃> ...    지금 배포 중인 latest.json에서 빠지는 플랫폼이 있으면 실패

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { verifyMinisign } from "./minisign.mjs";

const SEMVER = /^\d+\.\d+\.\d+$/;
const DEFAULT_NOTES =
  "자세한 변경 내용은 릴리스 페이지를 확인하세요: https://github.com/dinggi5/kura/releases";

/** 타깃별 업데이트 파일 이름. 여기 없는 타깃은 싣지 않는다. */
export function expectedFile(target, version) {
  switch (target) {
    case "darwin-aarch64":
    case "darwin-x86_64":
      return "Kura.app.tar.gz";
    case "windows-x86_64":
      return `Kura_${version}_x64-setup.exe`;
    default:
      throw new Error(`모르는 타깃: ${target}`);
  }
}

/** entries: [{ target, name, bytes, signature }] */
export function buildManifest({ version, notes, baseUrl, pubkey, entries, now = new Date() }) {
  const platforms = {};
  for (const { target, name, signature } of entries) {
    if (platforms[target]) throw new Error(`타깃이 겹친다: ${target}`);
    platforms[target] = { signature: signature.trim(), url: `${baseUrl}/${name}` };
  }
  const doc = {
    version,
    notes,
    pub_date: now.toISOString().replace(/\.\d{3}Z$/, "Z"),
    platforms,
  };
  validateManifest(doc, { version, baseUrl, pubkey, entries });
  return doc;
}

/** 스키마와 서명을 함께 본다. 문서에 든 서명을 실제 파일 바이트로 검증한다. */
export function validateManifest(doc, { version, baseUrl, pubkey, entries }) {
  const keys = Object.keys(doc).sort().join(",");
  if (keys !== "notes,platforms,pub_date,version") throw new Error(`latest.json 필드가 다르다: ${keys}`);
  if (!SEMVER.test(version) || doc.version !== version) {
    throw new Error(`버전이 다르다: ${doc.version} (기대 ${version})`);
  }
  if (typeof doc.notes !== "string" || !doc.notes.trim()) throw new Error("릴리스 노트가 비었다");
  if (!/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test(doc.pub_date) || Number.isNaN(Date.parse(doc.pub_date))) {
    throw new Error(`pub_date 형식이 다르다: ${doc.pub_date}`);
  }
  if (!baseUrl.startsWith("https://")) throw new Error("내려받기 주소가 https가 아니다");
  const want = entries.map((e) => e.target).sort().join(",");
  const got = Object.keys(doc.platforms).sort().join(",");
  if (!want || want !== got) throw new Error(`플랫폼이 다르다: ${got} (기대 ${want})`);
  for (const { target, name, bytes } of entries) {
    const p = doc.platforms[target];
    if (Object.keys(p).sort().join(",") !== "signature,url") throw new Error(`${target}: 필드가 다르다`);
    if (name !== expectedFile(target, version)) throw new Error(`${target}: 파일 이름이 다르다: ${name}`);
    if (p.url !== `${baseUrl}/${name}`) throw new Error(`${target}: 주소가 다르다: ${p.url}`);
    let comment;
    try {
      comment = verifyMinisign(bytes, p.signature, pubkey);
    } catch (e) {
      throw new Error(`${target}: ${e.message}`);
    }
    // 서명에 봉인된 파일 이름까지 맞아야 다른 플랫폼·버전의 서명이 섞이지 않는다.
    if (!comment.split("\t").includes(`file:${name}`)) {
      throw new Error(`${target}: 서명이 다른 파일의 것이다 (${comment})`);
    }
  }
}

/** 지금 업데이트를 받는 플랫폼 가운데 이번 배포에서 빠지는 것. */
export function droppedPlatforms(live, targets) {
  const platforms = live?.platforms;
  if (typeof live?.version !== "string" || !platforms || typeof platforms !== "object") {
    throw new Error("배포 중인 latest.json을 해석하지 못했다");
  }
  return Object.keys(platforms).filter((t) => !targets.includes(t));
}

function parseArgs(argv) {
  const opts = {};
  const rest = [];
  for (let i = 0; i < argv.length; i++) {
    if (!argv[i].startsWith("--")) rest.push(argv[i]);
    else if (i + 1 < argv.length) opts[argv[i].slice(2)] = argv[++i];
    else throw new Error(`값이 없다: ${argv[i]}`);
  }
  return { opts, rest };
}

function need(opts, key) {
  if (!opts[key]) throw new Error(`--${key}가 필요하다`);
  return opts[key];
}

function create(opts, rest) {
  const version = need(opts, "version");
  const baseUrl = need(opts, "base-url");
  const out = need(opts, "out");
  const conf = JSON.parse(readFileSync(need(opts, "conf"), "utf8"));
  const pubkey = conf.plugins.updater.pubkey;
  const entries = rest.map((arg) => {
    const at = arg.indexOf("=");
    if (at < 1) throw new Error(`«타깃=파일» 형식이 아니다: ${arg}`);
    const file = arg.slice(at + 1);
    return {
      target: arg.slice(0, at),
      name: path.basename(file),
      bytes: readFileSync(file),
      signature: readFileSync(`${file}.sig`, "utf8"),
    };
  });
  const notes = existsSync(need(opts, "notes")) ? readFileSync(opts.notes, "utf8").trim() : DEFAULT_NOTES;
  const doc = buildManifest({ version, notes, baseUrl, pubkey, entries });
  writeFileSync(out, `${JSON.stringify(doc, null, 2)}\n`);
  validateManifest(JSON.parse(readFileSync(out, "utf8")), { version, baseUrl, pubkey, entries });
  console.log(`  서명 검증 통과: ${entries.map((e) => e.target).join(", ")}`);
}

function guard(opts, targets) {
  const dropped = droppedPlatforms(JSON.parse(readFileSync(need(opts, "live"), "utf8")), targets);
  if (dropped.length > 0) {
    throw new Error(`지금 업데이트를 받는 ${dropped.join(", ")}가 이번 배포에서 빠진다`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [cmd, ...argv] = process.argv.slice(2);
  try {
    const { opts, rest } = parseArgs(argv);
    if (cmd === "create") create(opts, rest);
    else if (cmd === "guard") guard(opts, rest);
    else throw new Error("사용법: updater-manifest.mjs create|guard …");
  } catch (e) {
    console.error(`  ${e.message}`);
    process.exit(1);
  }
}
