#!/usr/bin/env node
// 저장소 전체 검사 — `npm run check` (`--lint` / `--test` 모드 지원)
// 핵심 문서 → 디자인 규칙(AST) → 프런트 빌드 → kura-shared·kura-mcp(clippy/test) → 사이드카·mcpb → src-tauri(clippy/test)

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { checkDesign } from "./check-design.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
process.chdir(root);

const args = new Set(process.argv.slice(2));
const lintOnly = args.has("--lint");
const testOnly = args.has("--test");
if (lintOnly && testOnly) {
  console.error("--lint 와 --test 는 함께 쓸 수 없습니다.");
  process.exit(1);
}

const step = (msg) => console.log(`\n\x1b[1m▸ ${msg}\x1b[0m`);

function run(cmd, cmdArgs, opts = {}) {
  const res = spawnSync(cmd, cmdArgs, { stdio: "inherit", ...opts });
  if (res.error) {
    console.error(`실행 실패 (${cmd}): ${res.error.message}`);
    process.exit(1);
  }
  if (res.status !== 0) {
    process.exit(res.status ?? 1);
  }
}

function runNpm(npmArgs) {
  const execPath = process.env.npm_execpath;
  if (execPath && /\.(?:[cm]?js)$/i.test(execPath) && isFile(execPath)) {
    run(process.execPath, [execPath, ...npmArgs]);
    return;
  }
  if (process.platform === "win32") {
    run("cmd.exe", ["/d", "/s", "/c", "npm", ...npmArgs]);
    return;
  }
  run("npm", npmArgs);
}

function isFile(p) {
  try {
    return statSync(p).isFile();
  } catch {
    return false;
  }
}

/** GitHub 스타일 헤딩 앵커 슬러그 생성(중복 시 -1, -2 접미). */
function collectAnchors(filePath) {
  const lines = readFileSync(filePath, "utf8").split(/\r?\n/);
  const counts = new Map();
  const anchors = new Set();
  let inFence = false;

  for (const line of lines) {
    if (/^\s*```/.test(line)) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;
    const m = line.match(/^#{1,6}\s+(.+?)\s*#*$/);
    if (!m) continue;
    // 인라인 마크다운 기호/HTML 태그 제거 후 GitHub slug 규칙 적용
    const plain = m[1]
      .replace(/<[^>]+>/g, "")
      .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
      .replace(/[`*_~]/g, "")
      .trim()
      .toLowerCase();
    // GitHub(github-slugger) 규칙: 허용 외 문자 제거 후 공백을 각자 '-'로 치환(연속 공백은 '--' 유지)
    const base = plain
      .replace(/[^\p{L}\p{N} -]/gu, "")
      .replace(/ /g, "-");
    if (!base) continue;
    const n = counts.get(base) ?? 0;
    counts.set(base, n + 1);
    anchors.add(n === 0 ? base : `${base}-${n}`);
  }
  return anchors;
}

function checkDocs() {
  step("핵심 문서 검사: 상대 링크 · 앵커 · 마크다운 굵게(**)");
  const docFiles = ["README.md", "README.en.md", "CONTRIBUTING.md", "SECURITY.md"];
  const anchorCache = new Map();
  const getAnchors = (fp) => {
    if (!anchorCache.has(fp)) anchorCache.set(fp, collectAnchors(fp));
    return anchorCache.get(fp);
  };
  const errors = [];

  for (const rel of docFiles) {
    const full = path.join(root, rel);
    if (!isFile(full)) continue;
    const dir = path.dirname(full);
    const lines = readFileSync(full, "utf8").split(/\r?\n/);
    let inFence = false;

    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (/^\s*```/.test(line)) {
        inFence = !inFence;
        continue;
      }
      if (inFence) continue;

      const stripped = line.replace(/`[^`]*`/g, "");

      // CommonMark 깨질 수 있는 닫는 ** 패턴(열고 닫는 쌍 기준으로 검사해 `주의:**백업**` 오탐 방지)
      if (/\*\*[^*\n]+[)\]}>”’"':;.!?]\*\*[0-9A-Za-z가-힣]/.test(stripped)) {
        errors.push(`${rel}:${i + 1}: CommonMark 깨질 수 있는 ** 구문 — <strong> 태그 또는 띄어쓰기 사용 필요`);
      }

      // 상대 파일 링크(선택 제목 포함) 및 마크다운 앵커(#...) 존재 확인
      const linkRe = /(?:\]\(([^)\s]+)(?:\s+(?:"[^"]*"|'[^']*'))?\)|(?:src|href)="([^"]+)")/g;
      let m;
      while ((m = linkRe.exec(stripped)) !== null) {
        const rawTarget = m[1] || m[2];
        if (!rawTarget || /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(rawTarget)) {
          continue;
        }
        const [beforeHash, rawHash] = rawTarget.split("#");
        const targetPath = beforeHash.split("?")[0];
        const resolved = targetPath ? path.resolve(dir, targetPath) : full;
        if (!existsSync(resolved)) {
          errors.push(`${rel}:${i + 1}: 존재하지 않는 상대 링크 (${rawTarget})`);
          continue;
        }
        if (rawHash && resolved.endsWith(".md") && isFile(resolved)) {
          let decoded = rawHash;
          try {
            decoded = decodeURIComponent(rawHash);
          } catch {
            // 잘못된 퍼센트 인코딩은 원문 그대로 비교
          }
          const anchors = getAnchors(resolved);
          if (!anchors.has(decoded.toLowerCase())) {
            errors.push(`${rel}:${i + 1}: 존재하지 않는 문서 앵커 (${rawTarget})`);
          }
        }
      }
    }
  }

  if (errors.length > 0) {
    console.error(errors.join("\n"));
    process.exit(1);
  }
}

const sharedDir = path.join(root, "packages", "kura-shared");
const mcpDir = path.join(root, "kura-mcp");
const tauriDir = path.join(root, "src-tauri");

if (!testOnly) {
  checkDocs();

  step("디자인 규칙 검사: 글자 크기 3단계+hero · 시맨틱 토큰 · 목록 구분선 금지");
  checkDesign(root);

  step("프런트엔드 타입 검사 및 빌드 (tsc · vite build)");
  runNpm(["run", "build"]);

  step("kura-shared: clippy (--locked)");
  run("cargo", ["clippy", "--locked", "--all-targets", "--quiet", "--", "-D", "warnings"], { cwd: sharedDir });

  step("kura-mcp: clippy (--locked)");
  run("cargo", ["clippy", "--locked", "--all-targets", "--quiet", "--", "-D", "warnings"], { cwd: mcpDir });
}

if (!lintOnly) {
  step("무서버 결제 검증기 단위 테스트 (docs/verify)");
  run("node", ["--test", "docs/verify/test/verify.test.mjs"]);

  step("온체인 금고 코어 단위 테스트 (vaultCore)");
  run("node", ["--test", "scripts/test-vault-core.mjs"]);

  step("홈 명령 바 파서·워커 규칙 초안 단위 테스트 (commandBar)");
  run("node", ["--test", "scripts/test-command-bar.mjs"]);

  step("거래 내역 보기·기간 필터 단위 테스트 (historyFilter)");
  run("node", ["--test", "scripts/test-history-filter.mjs"]);

  step("릴리스 파이프라인 단위 테스트 (latest.json · minisign · Windows 산출물)");
  run("node", ["--test", "scripts/test-release-pipeline.mjs"]);

  step("kura-shared: test (--locked)");
  run("cargo", ["test", "--locked", "--quiet"], { cwd: sharedDir });

  step("kura-mcp: test (--locked)");
  run("cargo", ["test", "--locked", "--quiet"], { cwd: mcpDir });
}

// build-sidecars.mjs(크로스 플랫폼) · build-mcpb.sh(macOS 전용)가 신선도 검사를 수행하므로 최신이면 재컴파일을 생략한다.
step("사이드카 및 .mcpb 확장 검증");
run(process.execPath, [path.join(root, "scripts", "build-sidecars.mjs")]);
if (process.platform === "darwin") {
  run("bash", [path.join(root, "scripts", "build-mcpb.sh")]);
}

if (!testOnly) {
  step("src-tauri: clippy (--locked)");
  run("cargo", ["clippy", "--locked", "--all-targets", "--quiet", "--", "-D", "warnings"], { cwd: tauriDir });
}

if (!lintOnly) {
  step("src-tauri: test (--locked)");
  run("cargo", ["test", "--locked", "--quiet"], { cwd: tauriDir });
}

console.log("\n\x1b[32m✓ 전부 통과\x1b[0m");
