#!/usr/bin/env node
// kura-mcp 크레이트의 바이너리를 Tauri 사이드카(externalBin) 경로에 배치한다.
//
//   node scripts/build-sidecars.mjs                                         호스트 아키텍처
//   node scripts/build-sidecars.mjs aarch64-apple-darwin x86_64-apple-darwin  유니버설 빌드
//
// Tauri v2 규칙상 `binaries/<이름>-<타깃트리플>[.exe]` 로 두면 번들링 시 앱 실행 파일 옆에 배치된다.
// CLI 는 앱 본체 실행 파일(`kura`/`kura.exe`)과의 이름 충돌을 피하기 위해 `kura-cli` 로 넣는다.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
process.chdir(root);

const ok = (msg) => console.log(`  \x1b[32m✓\x1b[0m ${msg}`);
const info = (msg) => console.log(`  ${msg}`);
function die(msg) {
  console.error(`\x1b[31m✗ ${msg}\x1b[0m`);
  process.exit(1);
}

const OUT_DIR = path.join("src-tauri", "binaries");
// [cargo 바이너리명, 번들 내 이름]
const BINS = [
  ["kura-mcp", "kura-mcp"],
  ["kura", "kura-cli"],
];
const INPUT_ROOTS = ["kura-mcp", path.join("packages", "kura-shared")];

function capture(cmd, args) {
  const res = spawnSync(cmd, args, { encoding: "utf8" });
  if (res.error || res.status !== 0) {
    return null;
  }
  return res.stdout;
}

function sha256File(filePath) {
  const hash = createHash("sha256");
  hash.update(readFileSync(filePath));
  return hash.digest("hex");
}

function isFile(p) {
  try {
    return statSync(p).isFile();
  } catch {
    return false;
  }
}

function isDir(p) {
  try {
    return statSync(p).isDirectory();
  } catch {
    return false;
  }
}

function toPosix(p) {
  return p.split(path.sep).join("/");
}

function isWinTarget(triple) {
  return triple.includes("-windows-");
}

function targetExt(triple) {
  return isWinTarget(triple) ? ".exe" : "";
}

function formatSize(bytes) {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)}M`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)}K`;
  return `${bytes}B`;
}

const rustcVersion = capture("rustc", ["-vV"]);
if (!rustcVersion) {
  die("rustc 로 호스트 타깃을 알아내지 못했다");
}
const hostMatch = rustcVersion.match(/^host:\s*(\S+)/m);
if (!hostMatch) {
  die("rustc -vV 에 host 줄이 없다");
}
const HOST_TRIPLE = hostMatch[1];

const cliTargets = process.argv.slice(2);
const TARGETS = cliTargets.length > 0 ? cliTargets : [HOST_TRIPLE];

// 빌드에 영향을 주는 파일만 수집한다(편집기 임시 파일·target 폴더 제외).
function walkBuildInputs(dir, out) {
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    const rel = toPosix(path.relative(root, full));
    if (ent.isDirectory()) {
      if (rel === "kura-mcp/target" || rel === "packages/kura-shared/target") {
        continue;
      }
      walkBuildInputs(full, out);
    } else if (
      ent.isFile() &&
      (ent.name.endsWith(".rs") || ent.name === "Cargo.toml" || ent.name === "Cargo.lock")
    ) {
      out.push(rel);
    }
  }
}

// cargo 설정·rustup 툴체인은 리포 루트 및 하위 크레이트(깊이 2 이내)에서 읽히므로 함께 지문에 넣는다.
const CONFIG_SKIP_DIRS = new Set([".git", "node_modules", "target", "dist"]);
function walkRootConfigs(dir, depth, out) {
  if (depth > 2) return;
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    const rel = toPosix(path.relative(root, full));
    if (ent.isDirectory()) {
      if (depth === 1 && !CONFIG_SKIP_DIRS.has(ent.name)) {
        walkRootConfigs(full, depth + 1, out);
      }
    } else if (ent.isFile()) {
      if (
        (depth === 2 && rel.startsWith(".cargo/config")) ||
        ent.name.startsWith("rust-toolchain")
      ) {
        out.push(rel);
      }
    }
  }
}

function inputDigest() {
  for (const r of INPUT_ROOTS) {
    if (!isDir(r)) {
      die(`${r} 를 찾지 못했다 (리포 루트에서 도는 게 맞는지 확인)`);
    }
  }
  const files = [];
  for (const r of INPUT_ROOTS) {
    walkBuildInputs(path.join(root, r), files);
  }
  walkRootConfigs(root, 1, files);
  files.push("scripts/build-sidecars.mjs");
  if (isFile(path.join(root, "scripts", "build-sidecars.sh"))) {
    files.push("scripts/build-sidecars.sh");
  }
  files.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));

  if (!files.includes("kura-mcp/Cargo.lock")) {
    die("kura-mcp 소스를 찾지 못했다 (리포 루트에서 도는 게 맞는지 확인)");
  }

  const hash = createHash("sha256");
  hash.update(rustcVersion.replace(/\r\n/g, "\n"));
  for (const rel of files) {
    const digest = sha256File(path.join(root, ...rel.split("/")));
    hash.update(`${digest}  ${rel}\n`);
  }
  return hash.digest("hex");
}

const INPUT_DIGEST = inputDigest();

function stampPath(target) {
  return path.join(OUT_DIR, `.sidecars-${target}.sha256`);
}

function outBinaryPath(bundleName, target) {
  return path.join(OUT_DIR, `${bundleName}-${target}${targetExt(target)}`);
}

// 스탬프 형식: 첫 줄 «inputs <입력 지문>», 이어서 «<번들 이름> <산출물 sha256>».
function expectedStamp(target) {
  const lines = [`inputs ${INPUT_DIGEST}`];
  for (const [, bundleName] of BINS) {
    const out = outBinaryPath(bundleName, target);
    if (!isFile(out)) return null;
    lines.push(`${bundleName} ${sha256File(out)}`);
  }
  return lines.join("\n") + "\n";
}

function needsBuild() {
  for (const t of TARGETS) {
    const want = expectedStamp(t);
    if (!want) return true;
    const sp = stampPath(t);
    if (!isFile(sp)) return true;
    const actual = readFileSync(sp, "utf8").replace(/\r\n/g, "\n");
    if (actual !== want) return true;
  }
  return false;
}

// STRICT 모드(release.sh)에서는 자격증명이 실린 빌드 중 재컴파일을 막기 위해 최신 상태만 허용한다.
if (process.env.KURA_SIDECARS_STRICT === "1") {
  if (needsBuild()) {
    die(`사이드카가 최신이 아닌데 STRICT 모드다.
  자격증명이 실린 빌드 안에서 cargo 를 돌리지 않으려고 막아 둔 것이다.
  release.sh 가 빌드 전에 부르는 곳에서 실패했을 가능성이 크다 — 위 로그를 확인할 것.`);
  }
  ok("사이드카 최신 (STRICT: 빌드 안 함)");
  process.exit(0);
}

if (process.env.KURA_SIDECARS_FORCE === "1") {
  info("강제 빌드 (KURA_SIDECARS_FORCE=1)");
} else if (!needsBuild()) {
  ok(`사이드카 최신 (${TARGETS.join(" ")})`);
  process.exit(0);
}

// 앱 본체는 Tauri가 C 런타임을 정적으로 묶는다. 사이드카도 맞춰야 VC++ 재배포 패키지가 없는 Windows에서 뜬다.
function cargoEnv(triple) {
  if (!triple.endsWith("-windows-msvc")) return process.env;
  const key = `CARGO_TARGET_${triple.toUpperCase().replace(/-/g, "_")}_RUSTFLAGS`;
  const flags = [process.env[key], "-C target-feature=+crt-static"].filter(Boolean).join(" ");
  return { ...process.env, [key]: flags };
}

mkdirSync(OUT_DIR, { recursive: true });
const installedRaw = capture("rustup", ["target", "list", "--installed"]);
const installedTargets = installedRaw
  ? new Set(
      installedRaw
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean),
    )
  : null;

for (const t of TARGETS) {
  if (installedTargets && installedTargets.size > 0 && !installedTargets.has(t)) {
    die(`타깃 ${t} 가 설치돼 있지 않다:  rustup target add ${t}`);
  }
  info(`빌드 ${t}`);
  // 호스트 타깃에 --target 을 명시하면 의존성 트리가 중복 빌드되므로 크로스 타깃에만 지정한다.
  const cross = t !== HOST_TRIPLE;
  const relDir = cross
    ? path.join("kura-mcp", "target", t, "release")
    : path.join("kura-mcp", "target", "release");
  const ext = targetExt(t);

  // build.target 설정 등으로 다른 곳에 빌드돼도 옛 파일을 집지 않게 꺼낼 자리를 먼저 비운다.
  for (const [cargoBin] of BINS) {
    rmSync(path.join(relDir, `${cargoBin}${ext}`), { force: true });
  }

  const cargoArgs = [
    "build",
    "--release",
    "--locked",
    "--manifest-path",
    path.join("kura-mcp", "Cargo.toml"),
    "--target-dir",
    path.join("kura-mcp", "target"),
    ...(cross ? ["--target", t] : []),
    "--bin",
    "kura-mcp",
    "--bin",
    "kura",
  ];
  const built = spawnSync("cargo", cargoArgs, { stdio: "inherit", env: cargoEnv(t) });
  if (built.error || built.status !== 0) {
    die(`cargo 빌드 실패 (${t})`);
  }

  for (const [cargoBin, bundleName] of BINS) {
    const src = path.join(relDir, `${cargoBin}${ext}`);
    const out = outBinaryPath(bundleName, t);
    if (!existsSync(src) || !isFile(src)) {
      die(`cargo 가 만든 파일이 없다: ${src}`);
    }
    // 실행 중인 바이너리에 직접 덮어쓰면 프로세스가 크래시할 수 있어 기존 파일을 제거한 뒤 복사한다.
    rmSync(out, { force: true });
    copyFileSync(src, out);
    if (process.platform !== "win32") {
      chmodSync(out, 0o755);
    }
    ok(`${path.basename(out)}  ${formatSize(statSync(out).size)}`);
  }

  // 모든 산출물을 바꾼 뒤에만 스탬프를 쓴다. 중간에 실패하면 스탬프가 어긋나 다음에 다시 빌드한다.
  const stamp = stampPath(t);
  const want = expectedStamp(t);
  if (!want) {
    die(`산출물 지문을 적지 못했다 (${t})`);
  }
  const tmpStamp = `${stamp}.tmp`;
  writeFileSync(tmpStamp, want, "utf8");
  renameSync(tmpStamp, stamp);
}
