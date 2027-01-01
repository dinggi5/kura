// 거래 내역 보기·기간 필터(`src/screens/history/historyFilter.ts`) 단위 테스트.
// 실행: node --test scripts/test-history-filter.mjs

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";

// 달력 경계가 실행 환경 시간대에 흔들리지 않게 고정한다.
process.env.TZ = "Asia/Seoul";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const toUrl = (js) => `data:text/javascript;base64,${Buffer.from(js).toString("base64")}`;
// 번역 모듈은 창 환경에 의존하므로 한국어 문구만 돌려주는 대역을 쓴다.
const loaded = new Map([
  [path.join(root, "src/lib/i18n.ts"), toUrl(`export const t = (ko) => ko; export const locale = () => "ko-KR";`)],
]);

/** TS 모듈과 그 내부 import 를 차례로 트랜스파일해 data URL 로 잇는다. */
function moduleUrl(file) {
  const cached = loaded.get(file);
  if (cached) return cached;
  const js = ts.transpileModule(readFileSync(file, "utf8"), {
    compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const url = toUrl(
    js.replace(/(from\s+)"([^"]+)"/g, (_, from, spec) => {
      // data URL 안에서는 패키지 이름을 찾지 못하므로 실제 경로로 바꾼다.
      if (!spec.startsWith("@/") && !spec.startsWith(".")) return `${from}"${import.meta.resolve(spec)}"`;
      const base = spec.startsWith("@/") ? path.join(root, "src", spec.slice(2)) : path.resolve(path.dirname(file), spec);
      return `${from}"${moduleUrl(`${base}.ts`)}"`;
    }),
  );
  loaded.set(file, url);
  return url;
}

const f = await import(moduleUrl(path.join(root, "src/screens/history/historyFilter.ts")));

const sec = (...args) => Math.floor(new Date(...args).getTime() / 1000);
const NOW = new Date(2026, 11, 15, 12, 0, 0);
const DAY = 86_400;
const ago = (days) => Math.floor(NOW.getTime() / 1000) - days * DAY;
const SHOP = "https://shop.example.com";
const OLD = "https://old.example.com";
const ADDR = "0x1111111111111111111111111111111111111111";
const ADDR2 = "0x2222222222222222222222222222222222222222";
const VAULT_ACTIONS = [
  "vault_create", "vault_deposit", "vault_pull", "vault_policy", "vault_pause", "vault_unpause", "vault_withdraw",
];
const row = (id, ts, extra = {}) => ({
  id, ts, token: "USDC", to: ADDR, amount: "1", status: "sent", detail: "", ...extra,
});
const ids = (rows) => rows.map((e) => e.id);

const ENTRIES = [
  row("old-vault", ago(200), { vault_action: "vault_create" }),
  row("old-shop", ago(120), { origin: OLD, status: "settled", amount: "7", project: "지난 일" }),
  row("mid-shop", ago(60), { origin: SHOP, to: ADDR2, status: "settled", amount: "2.5", project: "조사" }),
  row("vault-in", ago(10), { vault_action: "vault_deposit", amount: "100" }),
  row("recv", ago(5), { status: "received", amount: "50" }),
  row("blocked", ago(4), { origin: SHOP, status: "blocked", amount: "9" }),
  row("new-shop", ago(3), { origin: SHOP, status: "settled", amount: "0.000001", project: "조사" }),
];
const viewOf = (period, entries = ENTRIES) => f.buildHistoryView(entries, f.periodStart(period, NOW));

test("금고·일반 분류: 모든 금고 작업은 금고로, 입금을 포함한 나머지는 일반으로 나뉜다", () => {
  const entries = [
    ...VAULT_ACTIONS.map((a, i) => row(a, 100 + i, { vault_action: a })),
    row("vault-failed", 50, { vault_action: "vault_pull", status: "failed" }),
    row("vault-later", 40, { vault_action: "vault_something_new" }),
    row("received", 30, { status: "received" }),
    row("empty-action", 20, { vault_action: "" }),
    row("plain", 10),
  ];
  const view = viewOf("all", entries);
  assert.deepEqual(new Set(ids(view.vault)), new Set([...VAULT_ACTIONS, "vault-failed", "vault-later"]));
  assert.deepEqual(ids(view.general), ["received", "empty-action", "plain"]);
  assert.equal(view.vault.length + view.general.length, view.all.length);
});

test("30일: 정확히 30×86400초 전을 포함하고 1초 더 오래되면 뺀다", () => {
  const start = f.periodStart("30d", NOW);
  assert.equal(start, ago(30));
  const view = viewOf("30d", [row("edge", start), row("out", start - 1), row("now", ago(0))]);
  assert.deepEqual(ids(view.all), ["now", "edge"]);
});

test("3개월: 달력 기준 같은 시각이며 없는 날짜는 말일로 맞춘다", () => {
  const start = (...args) => f.periodStart("3m", new Date(...args));
  assert.equal(start(2026, 11, 15, 12, 34, 56), sec(2026, 8, 15, 12, 34, 56));
  assert.equal(start(2027, 4, 31, 9, 0, 0), sec(2027, 1, 28, 9, 0, 0));
  assert.equal(start(2028, 4, 31, 9, 0, 0), sec(2028, 1, 29, 9, 0, 0));
  assert.equal(start(2028, 4, 29, 9, 0, 0), sec(2028, 1, 29, 9, 0, 0));
  assert.equal(start(2027, 0, 31, 0, 0, 0), sec(2026, 9, 31, 0, 0, 0));
  assert.equal(start(2027, 1, 28, 23, 59, 59), sec(2026, 10, 28, 23, 59, 59));
  const edge = f.periodStart("3m", NOW);
  assert.deepEqual(ids(viewOf("3m", [row("edge", edge), row("out", edge - 1)]).all), ["edge"]);
  assert.equal(f.periodStart("all", NOW), null);
});

test("기준 시각 인자를 바꾸지 않는다", () => {
  const now = new Date(2027, 4, 31, 9);
  const before = now.getTime();
  f.periodStart("3m", now);
  assert.equal(now.getTime(), before);
});

test("보기와 기간은 교집합으로 적용되고 최신순이다", () => {
  const pick = (scope, period) => ids(f.rowsInScope(viewOf(period), scope));
  assert.deepEqual(pick("all", "all"), ids(ENTRIES).reverse());
  assert.deepEqual(pick("vault", "all"), ["vault-in", "old-vault"]);
  assert.deepEqual(pick("vault", "30d"), ["vault-in"]);
  assert.deepEqual(pick("general", "30d"), ["new-shop", "blocked", "recv"]);
  assert.deepEqual(pick("general", "3m"), ["new-shop", "blocked", "recv", "mid-shop"]);
  assert.deepEqual(pick("project:조사", "30d"), ["new-shop"]);
  assert.deepEqual(pick("project:조사", "3m"), ["new-shop", "mid-shop"]);
  assert.deepEqual(pick("nojob", "30d"), ["blocked", "recv", "vault-in"]);
  assert.deepEqual(pick(`seller:${SHOP}`, "30d"), ["new-shop", "blocked"]);
  assert.deepEqual(pick("project:없음", "all"), []);
});

test("건수·합계는 같은 기간의 행과 맞고 금고 이동은 지출로 세지 않는다", () => {
  const all = viewOf("all");
  assert.equal(all.paidAllUsdc, 9_500_001n);
  const recent = viewOf("30d");
  assert.equal(recent.paidAllUsdc, 1n);
  for (const period of ["all", "30d", "3m"]) {
    const view = viewOf(period);
    const projectRows = view.projects.reduce((n, g) => n + g.rows.length, 0);
    const projectPaid = view.projects.reduce((n, g) => n + g.paidUsdc, 0n);
    assert.equal(projectRows + view.noProject.length, view.all.length);
    assert.equal(projectPaid + view.paidNoProjectUsdc, view.paidAllUsdc);
  }
  const shop = recent.sellers.find((s) => s.key === SHOP);
  assert.equal(shop.count, 1);
  assert.equal(shop.paidUsdc, 1n);
  assert.deepEqual(new Set(shop.payTos), new Set([ADDR, ADDR2]));
});

test("기간 때문에 빈 프로젝트·판매자는 목록에 0건으로 남고 보기도 유지된다", () => {
  const view = viewOf("30d");
  const project = view.projects.find((g) => g.project === "지난 일");
  assert.deepEqual([project.rows.length, project.paidUsdc], [0, 0n]);
  const seller = view.sellers.find((s) => s.key === OLD);
  assert.deepEqual([seller.count, seller.paidUsdc, seller.entries.length], [0, 0n, 0]);
  assert.equal(f.isScopeLost(view, "project:지난 일", null), false);
  assert.equal(f.isScopeLost(view, `seller:${OLD}`, null), false);
  const oldOnly = viewOf("30d", [row("old", ago(90), { vault_action: "vault_pull" })]);
  assert.equal(oldOnly.hasEntries, true);
  for (const scope of ["all", "vault", "general"]) {
    assert.deepEqual(f.rowsInScope(oldOnly, scope), []);
    assert.equal(f.isScopeLost(oldOnly, scope, null), false);
  }
});

test("불러온 기록에서 사라진 보기만 잃은 것으로 본다", () => {
  const view = viewOf("all");
  assert.equal(f.isScopeLost(view, "project:없음", null), true);
  assert.equal(f.isScopeLost(view, "project:새 일", "새 일"), false);
  assert.equal(f.isScopeLost(view, "seller:https://gone.example.com", null), true);
  assert.equal(f.isScopeLost(view, "nojob", null), false);
  const plain = viewOf("all", [row("a", 1)]);
  assert.equal(f.isScopeLost(plain, "nojob", null), true);
  assert.equal(f.isScopeLost(plain, "nojob", "새 일"), false);
  assert.equal(f.isScopeLost(plain, "vault", null), false);
  const empty = viewOf("all", []);
  assert.equal(empty.hasEntries, false);
  assert.equal(f.isScopeLost(empty, "vault", null), true);
  assert.equal(f.isScopeLost(empty, "general", null), true);
  assert.equal(f.isScopeLost(empty, "all", null), false);
});

test("내보내기는 전체 기간의 전체·프로젝트 보기에서만 연다", () => {
  assert.equal(f.canExportScope("all", "all"), true);
  assert.equal(f.canExportScope("project:조사", "all"), true);
  for (const scope of ["vault", "general", "nojob", `seller:${SHOP}`]) {
    assert.equal(f.canExportScope(scope, "all"), false);
  }
  assert.equal(f.canExportScope("all", "30d"), false);
  assert.equal(f.canExportScope("project:조사", "3m"), false);
});

test("불러온 기록이 기간 시작보다 앞서야 기간을 모두 덮은 것으로 본다", () => {
  const covers = (period, ...days) =>
    viewOf(period, days.map((d, i) => row(`r${i}`, ago(d)))).coversPeriod;
  assert.equal(covers("30d", 1, 31), true);
  assert.equal(covers("30d", 1, 30), false);
  assert.equal(covers("30d", 1, 2), false);
  assert.equal(covers("all", 1, 400), false);
  assert.equal(covers("30d"), false);
});
