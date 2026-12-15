// 디자인 규칙 정적 검사(AST) — `scripts/check.mjs` 에서 호출한다.
// 글자 크기 3단계(text-sm·text-md·text-lg)+text-hero, 시맨틱 토큰, 목록 구분선 금지를 강제한다.

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import ts from "typescript";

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

/** 중괄호 깊이로 CSS 블록(@theme, @media dark 등)을 정확히 추출한다. */
function extractCssBlocks(css, headerRe) {
  let out = "";
  let m;
  headerRe.lastIndex = 0;
  while ((m = headerRe.exec(css)) !== null) {
    let depth = 1;
    let pos = m.index + m[0].length;
    while (pos < css.length && depth > 0) {
      if (css[pos] === "{") depth += 1;
      else if (css[pos] === "}") depth -= 1;
      pos += 1;
    }
    out += css.slice(m.index, pos) + "\n";
  }
  return out;
}

function hasCssDecl(block, token) {
  return new RegExp(`(?:^|[{;\\s])${token}\\s*:`).test(block);
}

const COLOR_PROP_RE = /^(?:[a-zA-Z]*[Cc]olor|color|background|fill|stroke)$/;
const COLOR_LITERAL_RE = /^\s*(?:#[0-9a-fA-F]{3,8}|(?:rgba?|hsla?|oklch)\()/i;

const PALETTE_NAMES =
  "slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|white|black";
const COLOR_PREFIXES =
  "bg|text|border(?:-[trblxyse])?|ring|divide|outline|fill|stroke|from|via|to|accent|caret|decoration|placeholder";

const CLASS_RULES = [
  {
    name: "임의 글자 크기 금지 (text-sm · text-md · text-lg · text-hero 만 허용)",
    re: /(?<![A-Za-z0-9_-])(?:[a-z0-9-\[\]]+:)*text-\[\s*(?:length:|(?:\d|\.)|(?:clamp|calc|min|max)\()[^\]\s]*\]/gi,
  },
  {
    name: "허용 외 글자 크기 금지 (text-sm · text-md · text-lg · text-hero 만 허용)",
    re: /(?<![A-Za-z0-9_-])(?:[a-z0-9-\[\]]+:)*text-(?:xs|base|[2-9]?xl)(?![A-Za-z0-9_-])/g,
  },
  {
    name: "Tailwind 기본 팔레트 색상 직접 사용 금지 (시맨틱 토큰 사용 필요)",
    re: new RegExp(
      `(?<![A-Za-z0-9_-])(?:[a-z0-9-\\[\\]]+:)*(?:${COLOR_PREFIXES})-(?:${PALETTE_NAMES})(?:-\\d{2,3})?(?:/\\d{1,3})?(?![A-Za-z0-9_-])`,
      "g",
    ),
  },
  {
    name: "임의 색상(hex·rgb·hsl·oklch) 직접 사용 금지",
    re: new RegExp(
      `(?<![A-Za-z0-9_-])(?:[a-z0-9-\\[\\]]+:)*(?:${COLOR_PREFIXES})-\\[\\s*(?:#|rgba?\\(|hsla?\\(|oklch\\()[^\\]\\s]*\\]`,
      "gi",
    ),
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

const SEMANTIC_COLORS = [
  "--color-bg",
  "--color-surface",
  "--color-surface-hover",
  "--color-line",
  "--color-ink-900",
  "--color-ink-700",
  "--color-ink-500",
  "--color-ink-300",
  "--color-ok",
  "--color-ok-hover",
  "--color-ok-tint",
  "--color-ok-fg",
  "--color-danger",
  "--color-danger-hover",
  "--color-danger-tint",
  "--color-danger-fg",
];

const TEXT_TOKENS = ["--text-sm", "--text-md", "--text-lg", "--text-hero"];

function collectIdentifiers(node, identSet, propSet) {
  if (ts.isIdentifier(node)) {
    identSet.add(node.text);
  } else if (ts.isPropertyAccessExpression(node)) {
    propSet.add(node.name.text);
    collectIdentifiers(node.expression, identSet, propSet);
    return;
  }
  ts.forEachChild(node, (child) => collectIdentifiers(child, identSet, propSet));
}

function getStaticString(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return node.text;
  if (ts.isJsxExpression(node) && node.expression) return getStaticString(node.expression);
  return null;
}

function getPropName(name) {
  if (ts.isIdentifier(name) || ts.isStringLiteral(name)) return name.text;
  return null;
}

export function checkDesign(root) {
  const errors = [];

  const appCssPath = path.join(root, "src", "App.css");
  const appCss = readFileSync(appCssPath, "utf8").replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, " "));
  const themeBlock = extractCssBlocks(appCss, /@theme\s*\{/g);
  const darkBlock = extractCssBlocks(appCss, /@media\s*\(\s*prefers-color-scheme\s*:\s*dark\s*\)\s*\{/g);

  for (const tok of [...SEMANTIC_COLORS, ...TEXT_TOKENS]) {
    if (!hasCssDecl(themeBlock, tok)) {
      errors.push(`src/App.css: @theme 필수 디자인 토큰 누락 (${tok})`);
    }
  }
  for (const tok of SEMANTIC_COLORS) {
    if (!hasCssDecl(darkBlock, tok)) {
      errors.push(`src/App.css: 다크 모드 토큰 동기화 누락 (${tok})`);
    }
  }
  if (/--color-(?:ivory-\d+|accent(?:-hover)?)\b/.test(appCss)) {
    errors.push("src/App.css: 구 레거시 토큰(--color-ivory-* / --color-accent*)이 남아 있습니다");
  }
  for (const cssFull of walkFiles(path.join(root, "src"), [".css"])) {
    if (cssFull === appCssPath) continue;
    const rel = path.relative(root, cssFull);
    const cssText = readFileSync(cssFull, "utf8").replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, " "));
    if (/#[0-9a-fA-F]{3,8}\b/.test(cssText)) {
      errors.push(`${rel}: App.css 외 CSS 파일에서 hex 색상 직접 사용 금지`);
    }
    if (/\bfont-size\s*:\s*\d/.test(cssText)) {
      errors.push(`${rel}: App.css 외 CSS 파일에서 임의 font-size 직접 지정 금지`);
    }
  }

  const srcFiles = walkFiles(path.join(root, "src"), [".ts", ".tsx"]);
  const parsed = srcFiles.map((full) => {
    const rel = path.relative(root, full);
    const content = readFileSync(full, "utf8");
    const kind = rel.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
    return { rel, sf: ts.createSourceFile(rel, content, ts.ScriptTarget.Latest, true, kind) };
  });

  // 1패스: className 속성 및 cn() 호출에서 참조하는 식별자·프로퍼티명을 수집해 간접 클래스 상수까지 추적한다.
  const classIdents = new Set();
  const classProps = new Set();
  for (const { sf } of parsed) {
    const visitRefs = (node) => {
      if (ts.isJsxAttribute(node) && node.name.getText(sf) === "className" && node.initializer) {
        collectIdentifiers(node.initializer, classIdents, classProps);
      } else if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === "cn") {
        for (const a of node.arguments) collectIdentifiers(a, classIdents, classProps);
      }
      ts.forEachChild(node, visitRefs);
    };
    visitRefs(sf);
  }
  // `import { connectEm as em }` 형태를 따라 원래 export 이름도 포함시킨다.
  for (const { sf } of parsed) {
    const visitImports = (node) => {
      if (ts.isImportSpecifier(node) && node.propertyName && classIdents.has(node.name.text)) {
        classIdents.add(node.propertyName.text);
      }
      ts.forEachChild(node, visitImports);
    };
    visitImports(sf);
  }

  // 2패스: AST 기반 클래스 문자열·인라인 스타일·JSX 색상 속성 검사(주석·일반 문장·타입 선언 오탐 차단).
  for (const { rel, sf } of parsed) {
    const lineOf = (pos) => sf.getLineAndCharacterOfPosition(pos).line + 1;
    const checkedNodes = new WeakSet();
    const checkClassNode = (node) => {
      if (checkedNodes.has(node)) return;
      checkedNodes.add(node);
      if (
        ts.isStringLiteral(node) ||
        ts.isNoSubstitutionTemplateLiteral(node) ||
        ts.isTemplateHead(node) ||
        ts.isTemplateMiddle(node) ||
        ts.isTemplateTail(node)
      ) {
        const text = node.text;
        const line = lineOf(node.getStart(sf));
        for (const rule of CLASS_RULES) {
          rule.re.lastIndex = 0;
          let m;
          while ((m = rule.re.exec(text)) !== null) {
            errors.push(`${rel}:${line}: ${rule.name} → \`${m[0]}\``);
          }
        }
        return;
      }
      ts.forEachChild(node, checkClassNode);
    };

    const visit = (node) => {
      if (ts.isJsxAttribute(node)) {
        const attrName = node.name.getText(sf);
        if (attrName === "className" && node.initializer) {
          checkClassNode(node.initializer);
          return;
        }
        if (COLOR_PROP_RE.test(attrName) && node.initializer) {
          const val = getStaticString(node.initializer);
          if (val !== null && COLOR_LITERAL_RE.test(val)) {
            errors.push(`${rel}:${lineOf(node.getStart(sf))}: JSX 속성 색상 리터럴 직접 사용 금지 → \`${attrName}="${val}"\``);
          }
        }
      } else if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === "cn") {
        for (const a of node.arguments) checkClassNode(a);
        return;
      } else if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.initializer) {
        if (classIdents.has(node.name.text)) checkClassNode(node.initializer);
      } else if (ts.isPropertyAssignment(node)) {
        const propName = getPropName(node.name);
        if (propName === "fontSize") {
          errors.push(`${rel}:${lineOf(node.getStart(sf))}: 인라인 fontSize 스타일 금지`);
        } else if (propName && COLOR_PROP_RE.test(propName)) {
          const val = getStaticString(node.initializer);
          if (val !== null && COLOR_LITERAL_RE.test(val)) {
            errors.push(`${rel}:${lineOf(node.getStart(sf))}: 스타일 내 색상 리터럴 직접 사용 금지 → \`${propName}: "${val}"\``);
          }
        }
        if (propName && classProps.has(propName)) checkClassNode(node.initializer);
      } else if (ts.isShorthandPropertyAssignment(node) && node.name.text === "fontSize") {
        errors.push(`${rel}:${lineOf(node.getStart(sf))}: 인라인 fontSize 스타일 금지`);
      }
      ts.forEachChild(node, visit);
    };
    visit(sf);
  }

  if (errors.length > 0) {
    console.error(errors.join("\n"));
    process.exit(1);
  }
}
