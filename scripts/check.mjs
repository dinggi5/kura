#!/usr/bin/env node
// 저장소 전체 검사 — `npm run check` (`--lint` / `--test` 모드 지원)
// 핵심 문서 → 디자인 규칙 → 프런트 빌드 → kura-shared·kura-mcp(clippy/test) → 사이드카·mcpb → src-tauri(clippy/test)

import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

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

function isFile(p) {
  try {
    return statSync(p).isFile();
  } catch {
    return false;
  }
}

function walkFiles(dir, exts, out = []) {
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) {
      walkFiles(full, exts, out);
    } else if (ent.isFile() && exts.some((e) => ent.name.endsWith(e))) {
      out.push(full);
    }
  }
  return out;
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

/** 줄 번호를 보존하며 블록·한 줄 주석만 제거한다(URL의 `://` 는 보존). */
function stripCommentsPreserveLines(src) {
  const noBlock = src.replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, " "));
  return noBlock
    .split(/\r?\n/)
    .map((line) => line.replace(/(^|[\s;({\[,])\/\/.*$/, "$1"))
    .join("\n");
}

function checkDesign() {
  step("디자인 규칙 검사: 글자 크기 3단계+hero · 시맨틱 토큰 · 목록 구분선 금지");
  const errors = [];

  const appCssPath = path.join(root, "src", "App.css");
  const appCss = stripCommentsPreserveLines(readFileSync(appCssPath, "utf8"));
  const requiredTokens = [
    "--color-bg",
    "--color-surface",
    "--color-line",
    "--color-ok",
    "--color-ok-hover",
    "--color-ok-tint",
    "--color-ok-fg",
    "--color-danger",
    "--text-sm",
    "--text-md",
    "--text-lg",
    "--text-hero",
  ];
  for (const tok of requiredTokens) {
    if (!appCss.includes(`${tok}:`)) {
      errors.push(`src/App.css: 필수 디자인 토큰 누락 (${tok})`);
    }
  }
  if (/--color-(?:ivory-\d+|accent(?:-hover)?)\b/.test(appCss)) {
    errors.push("src/App.css: 구 레거시 토큰(--color-ivory-* / --color-accent*)이 남아 있습니다");
  }
  // @media (prefers-color-scheme: dark) 블록만 중괄호 깊이로 정확히 추출해 동기화를 검증한다.
  let darkBlock = "";
  const darkHeader = /@media\s*\(\s*prefers-color-scheme\s*:\s*dark\s*\)\s*\{/g;
  let dm;
  while ((dm = darkHeader.exec(appCss)) !== null) {
    let depth = 1;
    let pos = dm.index + dm[0].length;
    while (pos < appCss.length && depth > 0) {
      if (appCss[pos] === "{") depth += 1;
      else if (appCss[pos] === "}") depth -= 1;
      pos += 1;
    }
    darkBlock += appCss.slice(dm.index, pos) + "\n";
  }
  for (const tok of [
    "--color-bg",
    "--color-surface",
    "--color-line",
    "--color-ok",
    "--color-ok-hover",
    "--color-ok-tint",
    "--color-ok-fg",
    "--color-danger",
  ]) {
    if (!darkBlock.includes(`${tok}:`)) {
      errors.push(`src/App.css: 다크 모드 토큰 동기화 누락 (${tok})`);
    }
  }
  for (const cssFull of walkFiles(path.join(root, "src"), [".css"])) {
    if (cssFull === appCssPath) continue;
    const rel = path.relative(root, cssFull);
    const cssText = stripCommentsPreserveLines(readFileSync(cssFull, "utf8"));
    if (/#[0-9a-fA-F]{3,8}\b/.test(cssText)) {
      errors.push(`${rel}: App.css 외 CSS 파일에서 hex 색상 직접 사용 금지`);
    }
    if (/\bfont-size\s*:\s*\d/.test(cssText)) {
      errors.push(`${rel}: App.css 외 CSS 파일에서 임의 font-size 직접 지정 금지`);
    }
  }

  const paletteNames =
    "slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|white|black";
  const colorPrefixes =
    "bg|text|border|ring|divide|outline|fill|stroke|from|via|to|accent|caret|decoration|placeholder";

  const rules = [
    {
      name: "임의 글자 크기 금지 (text-sm · text-md · text-lg · text-hero 만 허용)",
      re: /(?<![A-Za-z0-9_-])(?:[a-z0-9-\[\]]+:)*text-\[\s*(?:\d|\.)[^\]\s]*\]/g,
    },
    {
      name: "허용 외 글자 크기 금지 (text-sm · text-md · text-lg · text-hero 만 허용)",
      re: /(?<![A-Za-z0-9_-])(?:[a-z0-9-\[\]]+:)*text-(?:xs|base|[2-9]?xl)(?![A-Za-z0-9_-])/g,
    },
    {
      name: "인라인 fontSize 스타일 금지",
      re: /\bfontSize\s*:/g,
    },
    {
      name: "Tailwind 기본 팔레트 색상 직접 사용 금지 (시맨틱 토큰 사용 필요)",
      re: new RegExp(
        `(?<![A-Za-z0-9_-])(?:[a-z0-9-\\[\\]]+:)*(?:${colorPrefixes})-(?:${paletteNames})(?:-\\d{2,3})?(?:/\\d{1,3})?(?![A-Za-z0-9_-])`,
        "g",
      ),
    },
    {
      name: "임의 색상(hex·rgb·hsl·oklch) 직접 사용 금지",
      re: /(?<![A-Za-z0-9_-])(?:[a-z0-9-\[\]]+:)*(?:bg|text|border|ring|divide|outline|fill|stroke)-\[\s*(?:#|rgba?\(|hsla?\(|oklch\()[^\]\s]*\]/gi,
    },
    {
      name: "스타일·속성 내 색상 리터럴 직접 사용 금지",
      re: /\b(?:color|background|backgroundColor|fgColor|bgColor|fill|stroke)\s*[:=]\s*["']\s*(?:#[0-9a-fA-F]{3,8}|(?:rgba?|hsla?|oklch)\([^"']*\)?)["']/gi,
    },
    {
      name: "구 레거시 토큰(--color-ivory-* · --color-accent*) 참조 금지",
      re: /--color-(?:ivory-\d+|accent(?:-hover)?)\b/g,
    },
    {
      name: "목록 구분선(divide-y · divide-x) 금지 (여백·배경 위계 사용 필요)",
      re: /(?<![A-Za-z0-9_-])(?:[a-z0-9-\[\]]+:)*divide-[xy](?:-\d+|-\[[^\]]+\]|-reverse)?(?![A-Za-z0-9_-])/g,
    },
  ];

  const srcFiles = walkFiles(path.join(root, "src"), [".ts", ".tsx"]);
  for (const full of srcFiles) {
    const rel = path.relative(root, full);
    const lines = stripCommentsPreserveLines(readFileSync(full, "utf8")).split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      for (const rule of rules) {
        rule.re.lastIndex = 0;
        let m;
        while ((m = rule.re.exec(line)) !== null) {
          errors.push(`${rel}:${i + 1}: ${rule.name} → \`${m[0]}\``);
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
  checkDesign();

  step("프런트엔드 타입 검사 및 빌드 (tsc · vite build)");
  run("npm", ["run", "build"]);

  step("kura-shared: clippy (--locked)");
  run("cargo", ["clippy", "--locked", "--all-targets", "--quiet", "--", "-D", "warnings"], { cwd: sharedDir });

  step("kura-mcp: clippy (--locked)");
  run("cargo", ["clippy", "--locked", "--all-targets", "--quiet", "--", "-D", "warnings"], { cwd: mcpDir });
}

if (!lintOnly) {
  step("kura-shared: test (--locked)");
  run("cargo", ["test", "--locked", "--quiet"], { cwd: sharedDir });

  step("kura-mcp: test (--locked)");
  run("cargo", ["test", "--locked", "--quiet"], { cwd: mcpDir });
}

// build-sidecars.sh · build-mcpb.sh 가 신선도 검사를 수행하므로 최신이면 재컴파일을 생략한다.
step("사이드카 및 .mcpb 확장 검증");
run("bash", [path.join(root, "scripts", "build-sidecars.sh")]);
run("bash", [path.join(root, "scripts", "build-mcpb.sh")]);

if (!testOnly) {
  step("src-tauri: clippy (--locked)");
  run("cargo", ["clippy", "--locked", "--all-targets", "--quiet", "--", "-D", "warnings"], { cwd: tauriDir });
}

if (!lintOnly) {
  step("src-tauri: test (--locked)");
  run("cargo", ["test", "--locked", "--quiet"], { cwd: tauriDir });
}

console.log("\n\x1b[32m✓ 전부 통과\x1b[0m");
