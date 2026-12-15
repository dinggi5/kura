// 디자인 규칙 정적 검사(AST) — `scripts/check.mjs` 에서 호출한다.
// 글자 크기 3단계(text-sm·text-md·text-lg)+text-hero, 시맨틱 토큰, 목록 구분선 금지를 강제한다.

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import ts from "typescript";

function walkFiles(dir, exts, out = []) {
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) walkFiles(full, exts, out);
    else if (ent.isFile() && exts.some((e) => ent.name.endsWith(e))) out.push(full);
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
const LEGACY_TOKEN_RE = /--color-(?:ivory-\d+|accent(?:-hover)?)\b/g;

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
  { name: "구 레거시 토큰(--color-ivory-* · --color-accent*) 참조 금지", re: LEGACY_TOKEN_RE },
  {
    name: "목록 구분선(divide-y · divide-x) 금지 (여백·배경 위계 사용 필요)",
    re: /(?<![A-Za-z0-9_-])(?:[a-z0-9-\[\]]+:)*divide-[xy](?:-\d+|-\[[^\]]+\]|-reverse)?(?![A-Za-z0-9_-])/g,
  },
];

const SEMANTIC_COLORS = [
  "--color-bg", "--color-surface", "--color-surface-hover", "--color-line",
  "--color-ink-900", "--color-ink-700", "--color-ink-500", "--color-ink-300",
  "--color-ok", "--color-ok-hover", "--color-ok-tint", "--color-ok-fg",
  "--color-danger", "--color-danger-hover", "--color-danger-tint", "--color-danger-fg",
];
const TEXT_TOKENS = ["--text-sm", "--text-md", "--text-lg", "--text-hero"];

function hasExportModifier(node) {
  return Boolean(ts.canHaveModifiers(node) && ts.getModifiers(node)?.some((m) => m.kind === ts.SyntaxKind.ExportKeyword));
}

function getPropName(name) {
  return ts.isIdentifier(name) || ts.isStringLiteral(name) ? name.text : null;
}

function getStaticString(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return node.text;
  if (ts.isJsxExpression(node) && node.expression) return getStaticString(node.expression);
  return null;
}

function pushMap(map, key, val) {
  const list = map.get(key);
  if (list) list.push(val);
  else map.set(key, [val]);
}

function bindDeclNames(name, init, localDecls, exportedDecls, exp) {
  if (ts.isIdentifier(name)) {
    pushMap(localDecls, name.text, init);
    if (exp) pushMap(exportedDecls, name.text, init);
  } else if (ts.isObjectBindingPattern(name) || ts.isArrayBindingPattern(name)) {
    for (const el of name.elements) {
      if (ts.isBindingElement(el)) bindDeclNames(el.name, init, localDecls, exportedDecls, exp);
    }
  }
}

function indexFile(root, full) {
  const rel = path.relative(root, full);
  const content = readFileSync(full, "utf8");
  const kind = rel.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const sf = ts.createSourceFile(rel, content, ts.ScriptTarget.Latest, true, kind);
  const localDecls = new Map();
  const exportedDecls = new Map();
  const imports = new Map(); // localName -> { spec, imported }
  const classSeeds = [];
  const styleSeeds = [];
  const jsxColorAttrs = [];

  const visit = (node) => {
    if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
      const spec = node.moduleSpecifier.text;
      const bindings = node.importClause?.namedBindings;
      if (bindings && ts.isNamedImports(bindings)) {
        for (const el of bindings.elements) {
          imports.set(el.name.text, { spec, imported: (el.propertyName ?? el.name).text });
        }
      }
    } else if (ts.isVariableStatement(node)) {
      const exp = hasExportModifier(node);
      for (const decl of node.declarationList.declarations) {
        if (decl.initializer) bindDeclNames(decl.name, decl.initializer, localDecls, exportedDecls, exp);
      }
    } else if (ts.isVariableDeclaration(node) && node.initializer) {
      if (!ts.isVariableStatement(node.parent?.parent)) {
        bindDeclNames(node.name, node.initializer, localDecls, exportedDecls, false);
      }
    } else if (ts.isFunctionDeclaration(node) && node.name && node.body) {
      pushMap(localDecls, node.name.text, node.body);
      if (hasExportModifier(node)) pushMap(exportedDecls, node.name.text, node.body);
    } else if (ts.isJsxAttribute(node)) {
      const attr = node.name.getText(sf);
      if (attr === "className" && node.initializer) classSeeds.push(node.initializer);
      else if (attr === "style" && node.initializer) styleSeeds.push(node.initializer);
      else if (COLOR_PROP_RE.test(attr) && node.initializer) jsxColorAttrs.push({ attr, node });
    } else if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === "cn") {
      for (const a of node.arguments) classSeeds.push(a);
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return { full, rel, sf, localDecls, exportedDecls, imports, classSeeds, styleSeeds, jsxColorAttrs };
}

function resolveImportFile(root, fromFull, spec, byFull) {
  let base;
  if (spec.startsWith("@/")) base = path.join(root, "src", spec.slice(2));
  else if (spec.startsWith(".")) base = path.resolve(path.dirname(fromFull), spec);
  else return null;
  for (const cand of [base, `${base}.ts`, `${base}.tsx`, path.join(base, "index.ts"), path.join(base, "index.tsx")]) {
    const f = byFull.get(cand);
    if (f) return f;
  }
  return null;
}

function checkCss(root, errors) {
  const appCssPath = path.join(root, "src", "App.css");
  const appCss = readFileSync(appCssPath, "utf8").replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, " "));
  const themeBlock = extractCssBlocks(appCss, /@theme\s*\{/g);
  const darkBlock = extractCssBlocks(appCss, /@media\s*\(\s*prefers-color-scheme\s*:\s*dark\s*\)\s*\{/g);

  for (const tok of [...SEMANTIC_COLORS, ...TEXT_TOKENS]) {
    if (!hasCssDecl(themeBlock, tok)) errors.push(`src/App.css: @theme 필수 디자인 토큰 누락 (${tok})`);
  }
  for (const tok of SEMANTIC_COLORS) {
    if (!hasCssDecl(darkBlock, tok)) errors.push(`src/App.css: 다크 모드 토큰 동기화 누락 (${tok})`);
  }
  if (/--color-(?:ivory-\d+|accent(?:-hover)?)\b/.test(appCss)) {
    errors.push("src/App.css: 구 레거시 토큰(--color-ivory-* / --color-accent*)이 남아 있습니다");
  }
  for (const cssFull of walkFiles(path.join(root, "src"), [".css"])) {
    if (cssFull === appCssPath) continue;
    const rel = path.relative(root, cssFull);
    const cssText = readFileSync(cssFull, "utf8").replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, " "));
    if (/#[0-9a-fA-F]{3,8}\b/.test(cssText)) errors.push(`${rel}: App.css 외 CSS 파일에서 hex 색상 직접 사용 금지`);
    if (/\bfont-size\s*:\s*\d/.test(cssText)) errors.push(`${rel}: App.css 외 CSS 파일에서 임의 font-size 직접 지정 금지`);
  }
}

export function checkDesign(root) {
  const errors = [];
  checkCss(root, errors);

  const files = walkFiles(path.join(root, "src"), [".ts", ".tsx"]).map((f) => indexFile(root, f));
  const byFull = new Map(files.map((f) => [f.full, f]));
  const lineOf = (f, node) => f.sf.getLineAndCharacterOfPosition(node.getStart(f.sf)).line + 1;

  const enqueueRefs = (file, node, queue, visited) => {
    const pushRef = (targetFile, targetNode) => {
      if (!visited.has(targetNode)) {
        visited.add(targetNode);
        queue.push({ file: targetFile, node: targetNode });
      }
    };
    const walkRefs = (n) => {
      if (ts.isIdentifier(n)) {
        // 프로퍼티 접근의 오른쪽 이름이나 객체 키 이름은 변수 참조가 아니므로 제외한다.
        const p = n.parent;
        const isPropKey =
          (ts.isPropertyAccessExpression(p) && p.name === n) ||
          (ts.isPropertyAssignment(p) && p.name === n);
        if (!isPropKey) {
          const locals = file.localDecls.get(n.text);
          if (locals) {
            for (const d of locals) pushRef(file, d);
          } else {
            const imp = file.imports.get(n.text);
            if (imp) {
              const target = resolveImportFile(root, file.full, imp.spec, byFull);
              const exps = target?.exportedDecls.get(imp.imported);
              if (exps) for (const d of exps) pushRef(target, d);
            }
          }
        }
      }
      ts.forEachChild(n, walkRefs);
    };
    walkRefs(node);
  };

  // 1) className / cn() 출발 재귀 추적 (순환 참조 차단)
  const classQueue = [];
  const classVisited = new WeakSet();
  const checkedClassStrs = new WeakSet();
  for (const file of files) {
    for (const seed of file.classSeeds) {
      if (!classVisited.has(seed)) {
        classVisited.add(seed);
        classQueue.push({ file, node: seed });
      }
    }
    for (const { attr, node } of file.jsxColorAttrs) {
      const val = getStaticString(node.initializer);
      if (val !== null && COLOR_LITERAL_RE.test(val)) {
        errors.push(`${file.rel}:${lineOf(file, node)}: JSX 속성 색상 리터럴 직접 사용 금지 → \`${attr}="${val}"\``);
      }
    }
  }
  while (classQueue.length > 0) {
    const { file, node } = classQueue.shift();
    enqueueRefs(file, node, classQueue, classVisited);
    const scanStrs = (n) => {
      if (
        ts.isStringLiteral(n) ||
        ts.isNoSubstitutionTemplateLiteral(n) ||
        ts.isTemplateHead(n) ||
        ts.isTemplateMiddle(n) ||
        ts.isTemplateTail(n)
      ) {
        if (checkedClassStrs.has(n)) return;
        checkedClassStrs.add(n);
        const line = lineOf(file, n);
        for (const rule of CLASS_RULES) {
          rule.re.lastIndex = 0;
          let m;
          while ((m = rule.re.exec(n.text)) !== null) {
            errors.push(`${file.rel}:${line}: ${rule.name} → \`${m[0]}\``);
          }
        }
        return;
      }
      ts.forEachChild(n, scanStrs);
    };
    scanStrs(node);
  }

  // 2) JSX style 속성 출발 재귀 추적(일반 데이터 객체 오탐 차단 + 레거시 CSS 변수 검사)
  const styleQueue = [];
  const styleVisited = new WeakSet();
  const checkedStyleProps = new WeakSet();
  for (const file of files) {
    for (const seed of file.styleSeeds) {
      if (!styleVisited.has(seed)) {
        styleVisited.add(seed);
        styleQueue.push({ file, node: seed });
      }
    }
  }
  while (styleQueue.length > 0) {
    const { file, node } = styleQueue.shift();
    enqueueRefs(file, node, styleQueue, styleVisited);
    const scanStyle = (n) => {
      if (ts.isPropertyAssignment(n) && !checkedStyleProps.has(n)) {
        checkedStyleProps.add(n);
        const propName = getPropName(n.name);
        if (propName === "fontSize") {
          errors.push(`${file.rel}:${lineOf(file, n)}: 인라인 fontSize 스타일 금지`);
        } else {
          const val = getStaticString(n.initializer);
          if (val !== null) {
            if (propName && COLOR_PROP_RE.test(propName) && COLOR_LITERAL_RE.test(val)) {
              errors.push(`${file.rel}:${lineOf(file, n)}: 스타일 내 색상 리터럴 직접 사용 금지 → \`${propName}: "${val}"\``);
            }
            LEGACY_TOKEN_RE.lastIndex = 0;
            let m;
            while ((m = LEGACY_TOKEN_RE.exec(val)) !== null) {
              errors.push(`${file.rel}:${lineOf(file, n)}: 스타일 내 구 레거시 토큰 참조 금지 → \`${m[0]}\``);
            }
          }
        }
      } else if (ts.isShorthandPropertyAssignment(n) && n.name.text === "fontSize" && !checkedStyleProps.has(n)) {
        checkedStyleProps.add(n);
        errors.push(`${file.rel}:${lineOf(file, n)}: 인라인 fontSize 스타일 금지`);
      }
      ts.forEachChild(n, scanStyle);
    };
    scanStyle(node);
  }

  if (errors.length > 0) {
    console.error(errors.join("\n"));
    process.exit(1);
  }
}
