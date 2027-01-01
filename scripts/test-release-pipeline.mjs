// 릴리스 파이프라인 단위 테스트 — minisign 대조, latest.json 스키마, Windows 산출물 계약, CI 워크플로 규칙.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { verifyMinisign } from "./release/minisign.mjs";
import { buildManifest, droppedPlatforms, validateManifest } from "./release/updater-manifest.mjs";
import {
  ARTIFACT_NAME, assertStaticRuntime, installerName, parseChecksums, selectArtifact, sha256, verifyDir,
} from "./release/windows-artifact.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const VERSION = "9.8.7";
const EXE = installerName(VERSION);
const BASE = `https://github.com/dinggi5/kura/releases/download/v${VERSION}`;
const SHA = "a".repeat(40);
const REPO = "dinggi5/kura";

// Tauri 서명 도구(tauri signer)로 만든 일회용 키와 서명. 자체 구현끼리만 맞는 일을 막는 기준값이다.
const REAL = {
  bytes: Buffer.from("MZ kura updater fixture\n"),
  pubkey:
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDIyMjBBNzIwREIyMDk4MQpSV1NCQ2JJTmNnb2lBbklLbWl0REl5R2xhV3BOTVZ0MTJnaU5tVnhpYTFLVVB5VHdMQTJEY2x5OQo=",
  signature:
    "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTQkNiSU5jZ29pQWxJa0laK0xoODhNRmU5Mk1oQzdpWHhKQmpxMW0zdFYveXcyNjQvL2hRME02M3gxUTBENWw3aDNJdHVnU0hiQzdPVFIvWC9LVVVpQ0JQWG16WEJ4Q0FJPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NzgxMjIxCWZpbGU6S3VyYV85LjguN194NjQtc2V0dXAuZXhlCi82dlMwbW0xWS9WSDloRnhFRmJLWnNGcERJcHdGa0FmTDI0MUM1Mk5kZngyNjdSVG1IVkZTanNwZWoyRGg5Y296R05IeTRKVnp6UXdyOXdZMGMva0FBPT0K",
};

const b64 = (s) => Buffer.from(s).toString("base64");

function makeKey(id = "0011223344556677") {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const keyId = Buffer.from(id, "hex");
  const raw = Buffer.from(publicKey.export({ format: "jwk" }).x, "base64url");
  const body = Buffer.concat([Buffer.from("Ed"), keyId, raw]).toString("base64");
  return {
    pubkey: b64(`untrusted comment: minisign public key\n${body}\n`),
    sign(bytes, file) {
      const sig = sign(null, createHash("blake2b512").update(bytes).digest(), privateKey);
      const comment = `timestamp:1\tfile:${file}`;
      const global = sign(null, Buffer.concat([sig, Buffer.from(comment)]), privateKey);
      const head = Buffer.concat([Buffer.from("ED"), keyId, sig]).toString("base64");
      return b64(
        `untrusted comment: signature\n${head}\ntrusted comment: ${comment}\n${global.toString("base64")}\n`,
      );
    },
  };
}

function bothPlatforms(key = makeKey()) {
  const tar = Buffer.from("mac update");
  const exe = Buffer.from("windows update");
  const entry = (target, name, bytes) => ({ target, name, bytes, signature: key.sign(bytes, name) });
  return {
    version: VERSION,
    notes: "바뀐 것",
    baseUrl: BASE,
    pubkey: key.pubkey,
    entries: [entry("darwin-aarch64", "Kura.app.tar.gz", tar), entry("windows-x86_64", EXE, exe)],
  };
}

test("실제 서명 도구의 서명을 검증하고 변조는 거부한다", () => {
  assert.match(verifyMinisign(REAL.bytes, REAL.signature, REAL.pubkey), new RegExp(`file:${EXE}$`));
  const changed = Buffer.from(REAL.bytes);
  changed[3] ^= 1;
  assert.throws(() => verifyMinisign(changed, REAL.signature, REAL.pubkey), /파일 내용/);
  const forged = b64(Buffer.from(REAL.signature, "base64").toString().replace("9.8.7", "9.9.9"));
  assert.throws(() => verifyMinisign(REAL.bytes, forged, REAL.pubkey), /trusted comment/);
  assert.throws(() => verifyMinisign(REAL.bytes, REAL.signature, makeKey().pubkey), /공개키/);
  // 키 ID만 같은 다른 키도 통과하면 안 된다.
  const id = Buffer.from(Buffer.from(REAL.pubkey, "base64").toString().split("\n")[1], "base64");
  const twin = makeKey(id.subarray(2, 10).toString("hex"));
  assert.throws(() => verifyMinisign(REAL.bytes, REAL.signature, twin.pubkey), /파일 내용/);
  for (const bad of ["", "%%%", b64("한 줄"), REAL.pubkey]) {
    assert.throws(() => verifyMinisign(REAL.bytes, bad, REAL.pubkey));
  }
});

test("latest.json에 두 플랫폼을 함께 싣는다", () => {
  const opts = bothPlatforms();
  const doc = buildManifest({ ...opts, now: new Date("2027-01-01T05:21:14.123Z") });
  assert.deepEqual(Object.keys(doc.platforms), ["darwin-aarch64", "windows-x86_64"]);
  assert.equal(doc.pub_date, "2027-01-01T05:21:14Z");
  assert.equal(doc.platforms["darwin-aarch64"].url, `${BASE}/Kura.app.tar.gz`);
  assert.equal(doc.platforms["windows-x86_64"].url, `${BASE}/${EXE}`);
  validateManifest(JSON.parse(JSON.stringify(doc)), opts);
});

test("macOS 단독 릴리스는 이전과 같은 모양이다", () => {
  const opts = bothPlatforms();
  opts.entries.pop();
  const doc = buildManifest(opts);
  assert.deepEqual(Object.keys(doc), ["version", "notes", "pub_date", "platforms"]);
  assert.deepEqual(Object.keys(doc.platforms), ["darwin-aarch64"]);
});

test("어긋난 latest.json은 거부한다", () => {
  const opts = bothPlatforms();
  const good = buildManifest(opts);
  const broken = (edit, re) => {
    const doc = structuredClone(good);
    edit(doc);
    assert.throws(() => validateManifest(doc, opts), re);
  };
  const win = (d) => d.platforms["windows-x86_64"];
  broken((d) => delete d.platforms["windows-x86_64"], /플랫폼/);
  broken((d) => (d.platforms["linux-x86_64"] = win(d)), /플랫폼/);
  broken((d) => (d.version = "9.8.8"), /버전/);
  broken((d) => (d.pub_date = "어제"), /pub_date/);
  broken((d) => (d.notes = " "), /노트/);
  broken((d) => (d.extra = 1), /필드/);
  broken((d) => (win(d).url = "http://example.com/x.exe"), /주소/);
  broken((d) => (win(d).signature = d.platforms["darwin-aarch64"].signature), /파일 내용/);
});

test("다른 키나 다른 파일의 서명은 싣지 않는다", () => {
  const opts = bothPlatforms();
  const exe = opts.entries[1];
  const signWith = (key, file) => ({
    ...opts,
    entries: [opts.entries[0], { ...exe, signature: key.sign(exe.bytes, file) }],
  });
  assert.throws(() => buildManifest(signWith(makeKey("ffffffffffffffff"), EXE)), /공개키/);
  const key = makeKey();
  const old = { ...bothPlatforms(key) };
  old.entries[1].signature = key.sign(old.entries[1].bytes, "Kura_9.8.6_x64-setup.exe");
  assert.throws(() => buildManifest(old), /다른 파일/);
});

test("업데이트를 받던 플랫폼이 빠지면 알아챈다", () => {
  const live = { version: "1.0.0", platforms: { "darwin-aarch64": {}, "windows-x86_64": {} } };
  assert.deepEqual(droppedPlatforms(live, ["darwin-aarch64"]), ["windows-x86_64"]);
  assert.deepEqual(droppedPlatforms(live, ["darwin-aarch64", "windows-x86_64"]), []);
  assert.throws(() => droppedPlatforms({}, ["darwin-aarch64"]));
});

const run = () => ({
  id: 7, path: ".github/workflows/build-windows.yml", head_sha: SHA, event: "workflow_dispatch",
  status: "completed", conclusion: "success",
  repository: { full_name: REPO }, head_repository: { full_name: REPO },
});
const artifacts = (digest = "b".repeat(64)) => ({
  artifacts: [{
    id: 42, name: ARTIFACT_NAME, expired: false, digest: `sha256:${digest}`,
    workflow_run: { id: 7, head_sha: SHA },
  }],
});

test("이 커밋의 릴리스 워크플로가 만든 아티팩트만 고른다", () => {
  const want = { sha: SHA, repo: REPO };
  assert.deepEqual(selectArtifact(run(), artifacts(), want), { id: 42, digest: "b".repeat(64) });
  for (const change of [
    { path: ".github/workflows/check.yml" }, { head_sha: "c".repeat(40) }, { event: "pull_request" },
    { conclusion: "failure" }, { status: "in_progress" }, { head_repository: { full_name: "x/kura" } },
  ]) {
    assert.throws(() => selectArtifact({ ...run(), ...change }, artifacts(), want), JSON.stringify(change));
  }
  for (const change of [{ expired: true }, { digest: null }, { name: "x" }, { workflow_run: { id: 8 } }]) {
    const list = artifacts();
    Object.assign(list.artifacts[0], change);
    assert.throws(() => selectArtifact(run(), list, want), JSON.stringify(change));
  }
});

test("체크섬 파일은 설치본 한 줄만 허용한다", () => {
  const hex = "d".repeat(64);
  assert.equal(parseChecksums(`${hex}  ${EXE}\n`, VERSION), hex);
  for (const bad of [
    "", `${hex} ${EXE}\n`, `${hex}  ../${EXE}\n`, `${hex}  ${EXE}\n${hex}  x\n`, `${hex}  Kura_1.0.0_x64-setup.exe\n`,
  ]) {
    assert.throws(() => parseChecksums(bad, VERSION));
  }
  assert.throws(() => installerName("1.0.0/../x"));
});

test("동적 C 런타임에 기대는 실행 파일을 잡는다", () => {
  assertStaticRuntime(Buffer.from("KERNEL32.dll\0api-ms-win-crt-heap-l1-1-0.dll"), "a");
  assert.throws(() => assertStaticRuntime(Buffer.from("\0VCRUNTIME140.dll\0"), "a"), /VCRUNTIME140/);
  assert.throws(() => assertStaticRuntime(Buffer.from("\0vcruntime140_1.dll\0"), "a"));
});

function tempDir(t) {
  const dir = mkdtempSync(path.join(tmpdir(), "kura-release-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

const fakeExe = Buffer.concat([Buffer.from("MZ"), Buffer.alloc(2048, 7)]);

test("내려받은 폴더의 구성과 해시를 대조한다", (t) => {
  const dir = tempDir(t);
  writeFileSync(path.join(dir, EXE), fakeExe);
  writeFileSync(path.join(dir, "SHA256SUMS"), `${sha256(fakeExe)}  ${EXE}\n`);
  assert.equal(verifyDir(dir, VERSION), sha256(fakeExe));
  writeFileSync(path.join(dir, EXE), Buffer.concat([fakeExe, Buffer.from("x")]));
  assert.throws(() => verifyDir(dir, VERSION), /SHA-256/);
  writeFileSync(path.join(dir, "extra"), "");
  assert.throws(() => verifyDir(dir, VERSION), /구성/);
});

// 릴리스는 맥에서만 돈다. gh만 흉내 내고 나머지는 실제 셸 경로를 그대로 탄다.
test("받기 단계가 정상 묶음만 통과시킨다", { skip: process.platform === "win32" }, (t) => {
  const attempt = (files, { tamper = false } = {}) => {
    const dir = tempDir(t);
    const src = path.join(dir, "src");
    for (const [name, body] of Object.entries(files)) {
      mkdirSync(path.dirname(path.join(src, name)), { recursive: true });
      writeFileSync(path.join(src, name), body);
    }
    const zip = path.join(dir, "a.zip");
    assert.equal(spawnSync("zip", ["-qr", zip, "."], { cwd: src }).status, 0);
    writeFileSync(path.join(dir, "run.json"), JSON.stringify(run()));
    const digest = tamper ? "0".repeat(64) : sha256(readFileSync(zip));
    writeFileSync(path.join(dir, "artifacts.json"), JSON.stringify(artifacts(digest)));
    const script = `
      set -euo pipefail
      gh() { case "$*" in
        "run list"*) echo 7 ;;
        *artifacts/42/zip) cat "$T/a.zip" ;;
        *runs/7/artifacts*) cat "$T/artifacts.json" ;;
        *runs/7) cat "$T/run.json" ;;
        *) return 1 ;; esac; }
      UNIVERSAL=0 WINDOWS=1 WINDOWS_RUN="" WIN_TMP="" GH_REPO_SLUG=${REPO} HEAD_BEFORE=${SHA}
      GIT_SHA=aaaaaaa VERSION_CONF=${VERSION}
      . scripts/release/lib.sh; . scripts/release/windows.sh
      WIN_DIR="$T/out"
      windows_fetch
      echo "RESULT $WIN_SHA $(shasum -a 256 "$WIN_EXE" | cut -d' ' -f1)"`;
    return spawnSync("bash", ["-c", script], { cwd: root, encoding: "utf8", env: { ...process.env, T: dir } });
  };
  const sums = `${sha256(fakeExe)}  ${EXE}\n`;
  const ok = attempt({ [EXE]: fakeExe, SHA256SUMS: sums });
  assert.equal(ok.status, 0, ok.stderr);
  assert.match(ok.stdout, new RegExp(`RESULT ${sha256(fakeExe)} ${sha256(fakeExe)}`));
  const refuse = (res, re) => {
    assert.notEqual(res.status, 0);
    assert.match(res.stderr, re);
    assert.doesNotMatch(res.stdout, /RESULT/);
  };
  refuse(attempt({ [EXE]: fakeExe, SHA256SUMS: sums }, { tamper: true }), /GitHub 기록/);
  refuse(attempt({ [EXE]: Buffer.concat([fakeExe, fakeExe]), SHA256SUMS: sums }), /대조 실패/);
  refuse(attempt({ [EXE]: fakeExe, SHA256SUMS: sums, "x/evil": "x" }), /구성/);
});

test("누락 점검은 끊긴 복구만 직전 릴리스로 대조하고 나머지는 멈춘다", { skip: process.platform === "win32" }, (t) => {
  const dir = tempDir(t);
  const manifest = (...targets) => JSON.stringify({ version: "1.0.0", platforms: Object.fromEntries(targets.map((k) => [k, {}])) });
  writeFileSync(path.join(dir, "mac.json"), manifest("darwin-aarch64"));
  writeFileSync(path.join(dir, "both.json"), manifest("darwin-aarch64", "windows-x86_64"));
  const guard = ({ http, latest = "", prev = "mac", targets = "darwin-aarch64" }) =>
    spawnSync("bash", ["-c", `
      set -euo pipefail
      out_of() { while [[ $1 != "$F" ]]; do shift; done; echo "$2"; }
      curl() { [[ $HTTP != 000 ]] || return 7; cp "$T/$PREV.json" "$(F=-o out_of "$@")"; printf %s "$HTTP"; }
      gh() { case "$*" in
        "release view"*) printf "$LATEST" ;;
        "release list"*) printf 'v1.0.1\\nv1.0.0\\nv0.9.3\\n' ;;
        "release download v1.0.0 "*) cp "$T/$PREV.json" "$(F=-O out_of "$@")" ;;
        *) return 1 ;; esac; }
      UNIVERSAL=0 WINDOWS=0 WIN_TMP="" GH_REPO_SLUG=${REPO} VERSION_TAG=v1.0.1
      . scripts/release/lib.sh; . scripts/release/windows.sh
      guard_live_platforms ${targets}
      echo PASSED`], {
      cwd: root, encoding: "utf8",
      env: { ...process.env, T: dir, HTTP: http, LATEST: latest, PREV: prev },
    });
  const pass = (o) => { const r = guard(o); assert.equal(r.status, 0, r.stderr); assert.match(r.stdout, /PASSED/); };
  const stop = (o, re) => { const r = guard(o); assert.notEqual(r.status, 0); assert.match(r.stderr, re); assert.doesNotMatch(r.stdout, /PASSED/); };
  const cut = "v1.0.1\\tfalse\\tfalse\\n";
  const cutWin = "v1.0.1\\tfalse\\ttrue\\n";
  pass({ http: "200" });
  stop({ http: "200", prev: "both" }, /플랫폼이 빠진다/);
  pass({ http: "404", latest: cut });
  stop({ http: "404", latest: cut, prev: "both" }, /플랫폼이 빠진다/);
  pass({ http: "404", latest: cut, prev: "both", targets: "darwin-aarch64 windows-x86_64" });
  stop({ http: "404", latest: "v1.0.0\\tfalse\\tfalse\\n" }, /404/);
  stop({ http: "404", latest: "v1.0.1\\ttrue\\tfalse\\n" }, /404/);
  // 첫 Windows 릴리스는 직전 릴리스가 맥 전용이라 설치본 자산으로 알아챈다.
  stop({ http: "404", latest: cutWin }, /Windows 설치본이 있는데/);
  pass({ http: "404", latest: cutWin, targets: "darwin-aarch64 windows-x86_64" });
  stop({ http: "503" }, /HTTP 503/);
  stop({ http: "000" }, /네트워크/);
});

test("Windows 빌드 워크플로는 최소 권한·고정 액션이고 비밀을 모른다", () => {
  const yml = readFileSync(path.join(root, ".github/workflows/build-windows.yml"), "utf8").replace(/\r\n/g, "\n");
  assert.doesNotMatch(yml, /secrets\s*[.[]|TAURI_SIGNING|pull_request_target|id-token|: write/);
  assert.match(yml, /^permissions:\n {2}contents: read\n\n/m);
  const uses = [...yml.matchAll(/uses: (\S+)/g)].map((m) => m[1]);
  assert.ok(uses.length > 0);
  for (const u of uses) assert.match(u, /^actions\/[\w-]+@[0-9a-f]{40}$/);
  // 셸에 표현식을 직접 끼우면 태그·브랜치 이름이 명령이 된다.
  for (const m of yml.matchAll(/\$\{\{([^}]*)\}\}/g)) assert.equal(m[1].trim(), "github.ref");
  assert.match(yml, /group: build-windows-\$\{\{ github\.ref \}\}/);
  assert.doesNotMatch(yml, /rust-cache|actions\/cache|cache: npm/);
  assert.match(yml, new RegExp(`name: ${ARTIFACT_NAME}\\b`));
});
