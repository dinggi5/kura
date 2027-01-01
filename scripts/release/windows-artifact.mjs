#!/usr/bin/env node
// Windows 릴리스 산출물 계약 — CI가 묶고 릴리스하는 맥이 같은 규칙으로 대조한다.
//
//   collect --out D                            (CI) 설치본을 점검해 SHA256SUMS와 함께 모은다
//   select  --run F --artifacts F --sha S --repo O/R   (맥) 실행·아티팩트를 확인하고 «ID 다이제스트» 출력
//   verify  --dir D --version V                (맥) 체크섬을 대조하고 설치본 sha256 출력

import { createHash } from "node:crypto";
import { appendFileSync, copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

export const ARTIFACT_NAME = "kura-windows-x64";
export const CHECKSUMS = "SHA256SUMS";
const WORKFLOW = ".github/workflows/build-windows.yml";
const EVENTS = ["workflow_dispatch", "push"];

export const installerName = (version) => {
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error(`버전 형식이 아니다: ${version}`);
  return `Kura_${version}_x64-setup.exe`;
};

export const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** 설치본 하나만 적힌 체크섬 파일을 해석한다. */
export function parseChecksums(text, version) {
  const m = text.match(/^([0-9a-f]{64}) {2}([^\s/\\]+)\n$/);
  if (!m || m[2] !== installerName(version)) throw new Error(`${CHECKSUMS} 내용이 기대와 다르다`);
  return m[1];
}

export function assertExe(bytes, name) {
  if (bytes.length < 1024 || bytes.toString("latin1", 0, 2) !== "MZ") {
    throw new Error(`${name}: Windows 실행 파일이 아니다`);
  }
}

/** 동적 C 런타임에 기대면 VC++ 재배포 패키지가 없는 PC에서 실행되지 않는다. */
export function assertStaticRuntime(bytes, name) {
  const hit = /(?:vcruntime|msvcp)\d+[\w]*\.dll/i.exec(bytes.toString("latin1"));
  if (hit) throw new Error(`${name}: ${hit[0]}에 의존한다`);
}

/** 이 저장소의 릴리스 워크플로가 바로 이 커밋에서 성공한 실행인지 확인하고 아티팩트를 고른다. */
export function selectArtifact(run, list, { sha, repo }) {
  const fail = (why) => {
    throw new Error(`Windows 빌드 실행 ${run.id}: ${why}`);
  };
  if (String(run.path).split("@")[0] !== WORKFLOW) fail(`다른 워크플로다 (${run.path})`);
  if (run.head_sha !== sha) fail(`다른 커밋이다 (${run.head_sha})`);
  if (!EVENTS.includes(run.event)) fail(`허용하지 않는 실행 계기다 (${run.event})`);
  if (run.repository?.full_name !== repo || run.head_repository?.full_name !== repo) {
    fail("다른 저장소에서 왔다");
  }
  if (run.status !== "completed" || run.conclusion !== "success") {
    fail(`성공한 실행이 아니다 (${run.status}/${run.conclusion})`);
  }
  const found = (list.artifacts ?? []).filter((a) => a.name === ARTIFACT_NAME);
  if (found.length !== 1) fail(`아티팩트 ${ARTIFACT_NAME}가 ${found.length}개다`);
  const [a] = found;
  if (a.expired) fail("아티팩트 보관 기간이 지났다");
  if (a.workflow_run?.id !== run.id || a.workflow_run?.head_sha !== sha) fail("아티팩트가 다른 실행의 것이다");
  const digest = /^sha256:([0-9a-f]{64})$/.exec(a.digest ?? "");
  if (!Number.isSafeInteger(a.id) || !digest) fail("아티팩트 다이제스트가 없다");
  return { id: a.id, digest: digest[1] };
}

export function verifyDir(dir, version) {
  const name = installerName(version);
  const names = readdirSync(dir).sort();
  if (names.join("\n") !== [name, CHECKSUMS].sort().join("\n")) {
    throw new Error(`산출물 구성이 다르다: ${names.join(", ")}`);
  }
  const want = parseChecksums(readFileSync(path.join(dir, CHECKSUMS), "utf8"), version);
  const bytes = readFileSync(path.join(dir, name));
  if (sha256(bytes) !== want) throw new Error(`${name}: SHA-256이 ${CHECKSUMS}와 다르다`);
  assertExe(bytes, name);
  return want;
}

function collect(out) {
  const { version } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
  const name = installerName(version);
  const release = path.join("src-tauri", "target", "release");
  const built = readdirSync(path.join(release, "bundle", "nsis")).filter((f) => f.endsWith(".exe"));
  if (built.length !== 1 || built[0] !== name) throw new Error(`설치본이 기대와 다르다: ${built.join(", ")}`);
  for (const exe of ["kura.exe", "kura-mcp.exe", "kura-cli.exe"]) {
    const bytes = readFileSync(path.join(release, exe));
    assertExe(bytes, exe);
    assertStaticRuntime(bytes, exe);
  }
  mkdirSync(out, { recursive: true });
  copyFileSync(path.join(release, "bundle", "nsis", name), path.join(out, name));
  const digest = sha256(readFileSync(path.join(out, name)));
  writeFileSync(path.join(out, CHECKSUMS), `${digest}  ${name}\n`);
  verifyDir(out, version);
  console.log(`${digest}  ${name}`);
  if (process.env.GITHUB_STEP_SUMMARY) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `\`${name}\`\n\n\`sha256 ${digest}\`\n`);
  }
}

function main([cmd, ...argv]) {
  const opts = {};
  for (let i = 0; i < argv.length; i += 2) opts[argv[i].replace(/^--/, "")] = argv[i + 1];
  const json = (key) => JSON.parse(readFileSync(opts[key], "utf8"));
  if (cmd === "collect") collect(opts.out);
  else if (cmd === "select") {
    const { id, digest } = selectArtifact(json("run"), json("artifacts"), opts);
    console.log(`${id} ${digest}`);
  } else if (cmd === "verify") console.log(verifyDir(opts.dir, opts.version));
  else throw new Error("사용법: windows-artifact.mjs collect|select|verify …");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(`  ${e.message}`);
    process.exit(1);
  }
}
