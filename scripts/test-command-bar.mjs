// 홈 명령 바 파서(`src/lib/commandBar.ts`)와 워커 규칙 초안(`src/lib/workerRuleDraft.ts`) 단위 테스트.
// 실행: node --test scripts/test-command-bar.mjs

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

async function load(rel) {
  const js = ts.transpileModule(readFileSync(path.join(root, rel), "utf8"), {
    compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  return import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);
}

const bar = await load("src/lib/commandBar.ts");
const draft = await load("src/lib/workerRuleDraft.ts");

const MOM = "0x1111111111111111111111111111111111111111";
const BOB = "0x2222222222222222222222222222222222222222";
const service = (id, name, extra = {}) => ({
  id, name, chain_id: 8453, origin: `https://${id}.example.com`, method: "GET", ...extra,
});
const rule = (id, name, service_id, extra = {}) => ({
  id, name, chain_id: 8453, target: { kind: "service", service_id }, ...extra,
});
const ctx = (extra = {}) => ({
  chainId: 8453,
  paused: false,
  locked: false,
  rules: [rule("morning-news", "아침 뉴스", "exa-search")],
  services: [
    service("exa-search", "Exa Search", { method: "POST" }),
    service("exa-contents", "Exa Contents", { method: "POST" }),
    service("weather", "날씨 API"),
    service("sepolia-demo", "Sepolia Demo", { chain_id: 84532 }),
    service("deleter", "Deleter", { method: "DELETE" }),
  ],
  contacts: [{ address: MOM, name: "엄마" }, { address: BOB, name: "Bob Lee" }],
  ...extra,
});
const resolve = (input, extra) => bar.resolveCommand(input, ctx(extra));

test("인자 없는 명령: 현재 상태의 반대쪽으로 정하고 별칭·대소문자를 받는다", () => {
  assert.deepEqual(resolve("  "), { kind: "empty" });
  assert.deepEqual(resolve("/balance"), { kind: "balance" });
  assert.deepEqual(resolve(" /BALANCE "), { kind: "balance" });
  assert.deepEqual(resolve("/잔액"), { kind: "balance" });
  assert.deepEqual(resolve("/topup"), { kind: "topup" });
  assert.deepEqual(resolve("/pause"), { kind: "pause", paused: true });
  assert.deepEqual(resolve("/pause", { paused: true }), { kind: "pause", paused: false });
  assert.deepEqual(resolve("/lock"), { kind: "lock", locked: true });
  assert.deepEqual(resolve("/잠금".normalize("NFD"), { locked: true }), { kind: "lock", locked: false });
});

test("모르는 명령과 남는 인자는 실행하지 않는다", () => {
  assert.deepEqual(resolve("/loc"), { kind: "invalid", reason: "unknown_command" });
  assert.deepEqual(resolve("/constructor"), { kind: "invalid", reason: "unknown_command" });
  assert.deepEqual(resolve("/lock now"), { kind: "invalid", reason: "unexpected_args" });
  assert.deepEqual(resolve("/topup 5"), { kind: "invalid", reason: "unexpected_args" });
});

test("/send: 순서와 무관하게 금액·토큰·주소를 읽는다", () => {
  const usdc = { kind: "send", token: "USDC", to: MOM, amount: "1.5" };
  assert.deepEqual(resolve("/send"), { kind: "send", token: "USDC", to: "", amount: "" });
  assert.deepEqual(resolve(`/send 1.5 ${MOM}`), usdc);
  assert.deepEqual(resolve(`/send ${MOM} 1.5 usdc`), usdc);
  assert.deepEqual(resolve(`/보내기 1.5USDC ${MOM}`), usdc);
  assert.deepEqual(resolve("/send 0.001 eth"), { kind: "send", token: "ETH", to: "", amount: "0.001" });
});

test("/send: 주소록 이름은 완전히 같고 하나뿐일 때만 주소로 바꾼다", () => {
  assert.equal(resolve("/send 5 엄마").to, MOM);
  assert.equal(resolve("/send bob  lee 5").to, BOB);
  assert.deepEqual(resolve("/send 5 bob"), { kind: "invalid", reason: "unknown_contact" });
  const twins = { contacts: [{ address: MOM, name: "Kim" }, { address: BOB, name: "kim" }] };
  assert.deepEqual(resolve("/send 5 kim", twins), { kind: "invalid", reason: "ambiguous_contact" });
  const near = { contacts: [{ address: MOM, name: "Kim" }, { address: BOB, name: "Kim 2" }] };
  assert.deepEqual(resolve("/send Kim 2", near), { kind: "invalid", reason: "ambiguous_contact" });
  assert.deepEqual(resolve("/send 5 Kim 2", near), { kind: "send", token: "USDC", to: BOB, amount: "5" });
  assert.deepEqual(resolve("/send 5 Kim", near), { kind: "send", token: "USDC", to: MOM, amount: "5" });
  const vaults = { contacts: [{ address: MOM, name: "금고" }, { address: BOB, name: "ETH 금고" }] };
  assert.deepEqual(resolve("/send 5 ETH 금고", vaults), { kind: "invalid", reason: "ambiguous_contact" });
  assert.deepEqual(resolve("/send 0 엄마"), { kind: "invalid", reason: "bad_amount" });
  assert.deepEqual(resolve(`/send 5 ${MOM} 엄마`), { kind: "invalid", reason: "unexpected_args" });
});

test("/send: 애매하거나 틀린 금액·주소를 추측하지 않는다", () => {
  for (const amount of ["0", "0.0", "-1", "1,000", "1.", ".5", "1e3", "5usdt", "0.0000001", "1 2", "1usdc eth"]) {
    assert.deepEqual(resolve(`/send ${amount} ${MOM}`), { kind: "invalid", reason: "bad_amount" }, amount);
  }
  assert.deepEqual(resolve("/send 1e3"), { kind: "invalid", reason: "bad_amount" });
  assert.deepEqual(resolve("/send 5usdt"), { kind: "invalid", reason: "bad_amount" });
  for (const to of ["0x123", `0x${"0".repeat(40)}`, `${MOM} ${BOB}`, `${MOM}ff`]) {
    assert.deepEqual(resolve(`/send 1 ${to}`), { kind: "invalid", reason: "bad_address" }, to);
  }
});

test("대상 찾기: 규칙이 있는 서비스는 규칙으로, 없으면 서비스로 정한다", () => {
  assert.deepEqual(resolve("아침 뉴스"), { kind: "run_rule", ruleId: "morning-news" });
  assert.deepEqual(resolve("/run 아침"), { kind: "run_rule", ruleId: "morning-news" });
  assert.deepEqual(resolve("exa search"), { kind: "run_rule", ruleId: "morning-news" });
  assert.deepEqual(resolve("/run contents"), { kind: "run_service", serviceId: "exa-contents" });
  assert.deepEqual(resolve("날씨"), { kind: "run_service", serviceId: "weather" });
  assert.deepEqual(resolve("/run"), { kind: "needs_target" });
});

test("대상 찾기: 동점과 느슨한 일치는 고르게 하고, 실행할 수 없는 항목은 뺀다", () => {
  const twoRules = { rules: [rule("a", "뉴스 요약", "exa-search"), rule("b", "뉴스 알림", "weather")] };
  assert.deepEqual(resolve("뉴스", twoRules), { kind: "ambiguous" });
  assert.deepEqual(resolve("wthr"), { kind: "ambiguous" });
  assert.deepEqual(resolve("sepolia"), { kind: "no_match" });
  assert.deepEqual(resolve("deleter"), { kind: "no_match" });
  const otherChain = { rules: [rule("a", "뉴스", "exa-search", { chain_id: 84532 })] };
  assert.deepEqual(resolve("뉴스", otherChain), { kind: "no_match" });
});

test("자동완성: 강조된 후보는 해석 결과와 같은 대상이다", () => {
  const pick = (input, extra) => {
    const c = ctx(extra);
    const list = bar.suggestCommands(input, c);
    const resolved = bar.resolveCommand(input, c);
    return { list, resolved, at: bar.defaultSuggestion(resolved, list) };
  };
  assert.equal(pick("").list.length, 6);
  assert.equal(pick("").at, -1);
  assert.deepEqual(pick("/ru").list.map((s) => s.complete), ["/run "]);
  assert.equal(pick("/ru").at, 0);
  assert.deepEqual(pick("/잠").list.map((s) => s.complete), ["/lock"]);
  assert.equal(pick("/run ").list.length, 3);
  assert.equal(pick("/run ").at, -1);
  assert.equal(pick("/send 5").list.length, 0);
  for (const input of ["아침", "exa contents", "/run 날씨"]) {
    const { list, resolved, at } = pick(input);
    assert.deepEqual(list[at].command, resolved, input);
  }
  assert.equal(pick("wthr").at, -1);
});

const exa = { id: "exa-search", name: "Exa Search", method: "POST", approx_usdc: "0.007", sample_body: '{"query":"x"}' };

test("규칙 초안: 서비스 값으로 채우고 저장 입력으로 바꾼다", () => {
  const d = draft.newDraft(exa, true);
  assert.deepEqual(draft.draftErrors(d), []);
  assert.deepEqual(draft.draftToInput(d, 8453), {
    name: "Exa Search", enabled: true, chain_id: 8453, trigger: { kind: "manual" },
    target: { kind: "service", service_id: "exa-search", method: "POST", body: { query: "x" } },
    max_price_usdc: "0.007", notify: "on_change",
  });
  assert.deepEqual(draft.draftToInput({ ...d, enabled: false }, 8453).enabled, true);
  assert.deepEqual(draft.draftToInput({ ...d, manual: false, enabled: false }, 8453).enabled, false);
  const other = { id: "w", name: "Weather", method: "", approx_usdc: "", sample_body: null };
  assert.equal(draft.applyService(d, other, exa).name, "Weather");
  assert.equal(draft.applyService({ ...d, name: "내 규칙" }, other, exa).name, "내 규칙");
  assert.equal(draft.applyService(d, other, exa).maxPrice, "");
});

test("규칙 초안: 저장된 규칙을 왕복해도 값이 바뀌지 않는다", () => {
  const saved = {
    id: "r1", name: "주소 규칙", enabled: false, chain_id: 84532, trigger: { kind: "interval", every_secs: 21_600 },
    target: { kind: "url", url: "https://a.example.com/x", method: "POST", body: { a: 1 } },
    max_price_usdc: "0.5", notify: "error_only", memo: "메모", created_at: 1, updated_at: 2,
  };
  const { created_at, updated_at, ...input } = saved;
  assert.deepEqual(draft.draftToInput(draft.draftFromRule(saved, undefined), 8453, saved), input);
});

test("규칙 초안: 백엔드와 같은 경계를 검증한다", () => {
  const errors = (patch) => draft.draftErrors({ ...draft.newDraft(exa, false), ...patch });
  assert.deepEqual(errors({}), []);
  for (const m of ["11", "43201", "1.5", "", "-5"]) assert.deepEqual(errors({ minutes: m }), ["minutes"], m);
  for (const m of ["12", "43200"]) assert.deepEqual(errors({ minutes: m }), [], m);
  for (const p of ["0", "", "00.1", ".5", "0.0000001", "1000000", "1e2"]) {
    assert.deepEqual(errors({ maxPrice: p }), ["maxPrice"], p);
  }
  for (const b of ["[1]", "3", "{", JSON.stringify({ a: "가".repeat(6000) })]) assert.deepEqual(errors({ body: b }), ["body"]);
  assert.deepEqual(errors({ serviceId: "", name: " " }), ["service", "name"]);
  assert.equal(draft.draftToInput({ ...draft.newDraft(exa, false), maxPrice: "0" }, 8453), null);
});
