// 홈 명령 바의 결정론적 파서 — 입력 문자열과 현재 목록만으로 실행할 명령 하나를 정한다.
// 외부 상태·번역·Tauri 에 의존하지 않으며, 실행과 문구는 화면이 맡는다.

export type CommandName = "run" | "send" | "topup" | "balance" | "pause" | "lock";
export type SendToken = "USDC" | "ETH";

export type InvalidReason =
  | "unknown_command"
  | "unexpected_args"
  | "bad_amount"
  | "bad_address"
  | "unknown_contact"
  | "ambiguous_contact";

/** 실행 경계. 화면은 이 유니온만 실행하므로 새 입력 방식도 여기로만 들어온다. */
export type ResolvedCommand =
  | { kind: "empty" }
  | { kind: "run_rule"; ruleId: string }
  /** 규칙이 없는 서비스. 가격 상한을 정해야 하므로 바로 결제하지 않고 규칙 시트를 연다. */
  | { kind: "run_service"; serviceId: string }
  | { kind: "send"; token: SendToken; to: string; amount: string }
  | { kind: "topup" }
  | { kind: "balance" }
  | { kind: "pause"; paused: boolean }
  | { kind: "lock"; locked: boolean }
  | { kind: "needs_target" }
  | { kind: "ambiguous" }
  | { kind: "no_match" }
  | { kind: "invalid"; reason: InvalidReason };

export interface CommandContext {
  chainId: number;
  paused: boolean;
  locked: boolean;
  rules: readonly CommandRule[];
  services: readonly CommandService[];
  contacts: readonly { address: string; name: string }[];
}

export interface CommandRule {
  id: string;
  name: string;
  chain_id: number;
  target: { kind: "service"; service_id: string } | { kind: "url"; url: string };
}

export interface CommandService {
  id: string;
  name: string;
  chain_id: number;
  origin: string;
  method: string;
}

export type Suggestion =
  | { kind: "command"; key: string; name: CommandName; complete: string }
  | {
      kind: "target";
      key: string;
      label: string;
      command: Extract<ResolvedCommand, { kind: "run_rule" | "run_service" }>;
    };

export const COMMAND_NAMES: readonly CommandName[] = ["run", "send", "topup", "balance", "pause", "lock"];
const TAKES_ARGS: ReadonlySet<CommandName> = new Set(["run", "send"]);
const ALIASES: ReadonlyMap<string, CommandName> = new Map([
  ["실행", "run"],
  ["보내기", "send"],
  ["충전", "topup"],
  ["잔액", "balance"],
  ["일시정지", "pause"],
  ["잠금", "lock"],
]);
const MAX_SUGGESTIONS = 6;
/** 이 점수 아래(글자 순서만 맞는 경우)는 후보로만 보이고 Enter 로 바로 실행하지 않는다. */
const AUTO_SCORE = 60;

const tidy = (s: string) => s.normalize("NFC").trim().replace(/\s+/g, " ");
const fold = (s: string) => s.normalize("NFKC").toLowerCase().replace(/[\s\-_./:]+/g, "");
const foldName = (s: string) => tidy(s).normalize("NFKC").toLowerCase();

/** 0 은 불일치. 완전 일치 100 · 앞부분 80 · 단어 앞 70 · 포함 60 · 순서 일치 30. */
export function fuzzyScore(query: string, text: string): number {
  const q = fold(query);
  const s = fold(text);
  if (!q || !s) return 0;
  if (q === s) return 100;
  if (s.startsWith(q)) return 80;
  if (text.split(/[\s\-_./:]+/).some((w) => fold(w).startsWith(q))) return 70;
  if (s.includes(q)) return 60;
  if (q.length < 2) return 0;
  let i = 0;
  for (const ch of s) if (ch === q[i]) i += 1;
  return i === q.length ? 30 : 0;
}

/** 워커가 실행할 수 있는 메서드인지(비어 있으면 GET 으로 본다). */
export function runnableMethod(method: string): boolean {
  return ["", "GET", "POST"].includes(method.trim().toUpperCase());
}

type Target = { suggestion: Extract<Suggestion, { kind: "target" }>; score: number };

function rankTargets(query: string, ctx: CommandContext): Target[] {
  const rules = ctx.rules.filter((r) => r.chain_id === ctx.chainId);
  const services = ctx.services.filter((s) => s.chain_id === ctx.chainId);
  const covered = new Set(rules.map((r) => (r.target.kind === "service" ? r.target.service_id : "")));
  const scoreOf = (fields: string[]) =>
    query ? Math.max(...fields.map((f) => fuzzyScore(query, f))) : AUTO_SCORE;

  const out: Target[] = [];
  for (const r of rules) {
    const target = r.target;
    const service = target.kind === "service" ? services.find((s) => s.id === target.service_id) : undefined;
    // 규칙 자신의 이름이 서비스 이름보다 먼저 맞도록 서비스 쪽 점수를 한 단 낮춘다.
    const own = scoreOf([r.name, r.id]);
    const via = service ? scoreOf([service.name, service.id]) - 5 : 0;
    out.push({
      suggestion: { kind: "target", key: `rule:${r.id}`, label: r.name, command: { kind: "run_rule", ruleId: r.id } },
      score: Math.max(own, via),
    });
  }
  for (const s of services) {
    if (covered.has(s.id) || !runnableMethod(s.method)) continue;
    out.push({
      suggestion: { kind: "target", key: `service:${s.id}`, label: s.name, command: { kind: "run_service", serviceId: s.id } },
      score: scoreOf([s.name, s.id, s.origin.replace(/^https?:\/\//, "")]),
    });
  }
  // Array.prototype.sort 는 안정 정렬이라 동점은 목록 순서를 지킨다.
  return out.filter((x) => x.score > 0).sort((a, b) => b.score - a.score);
}

function resolveTarget(query: string, ctx: CommandContext): ResolvedCommand {
  const ranked = rankTargets(query, ctx);
  const [first, second] = ranked;
  if (!first) return { kind: "no_match" };
  if (first.score < AUTO_SCORE || (second && second.score === first.score)) return { kind: "ambiguous" };
  return first.suggestion.command;
}

type Slash = { word: string; name: CommandName | null; args: string; spaced: boolean };

function readSlash(input: string): Slash | null {
  const m = /^\/(\S*)(\s*)([\s\S]*)$/.exec(input.normalize("NFC").trimStart());
  if (!m) return null;
  const word = m[1].toLowerCase();
  const name = COMMAND_NAMES.find((n) => n === word) ?? ALIASES.get(word) ?? null;
  return { word, name, args: tidy(m[3]), spaced: m[2].length > 0 };
}

const AMOUNT_RE = /^(\d{1,12}(?:\.\d{1,18})?)(usdc|eth)?$/i;
const TOKEN_RE = /^(usdc|eth)$/i;

type SendResult = Extract<ResolvedCommand, { kind: "send" | "invalid" }>;
const invalid = (reason: InvalidReason): SendResult => ({ kind: "invalid", reason });

/** 이름을 뺀 나머지는 금액·토큰·주소가 각각 최대 한 번만 나와야 한다. */
function readSendParts(parts: string[], contact: string): SendResult {
  let token: SendToken | null = null;
  let amount = "";
  let to = contact;
  for (const part of parts) {
    const asAmount = AMOUNT_RE.exec(part);
    const unit = asAmount?.[2] ?? (TOKEN_RE.test(part) ? part : null);
    if (asAmount) {
      if (amount) return invalid("bad_amount");
      amount = asAmount[1];
    } else if (/^0x/i.test(part)) {
      if (contact) return invalid("unexpected_args");
      if (to || !/^0x[0-9a-f]{40}$/i.test(part) || /^0x0{40}$/i.test(part)) return invalid("bad_address");
      to = part;
    } else if (/^[\d.,+-]+$/.test(part) || /^[+-]?(?:\d[\d.,]*|\.\d+)(?:e[+-]?\d+)?[a-z]*$/i.test(part)) {
      return invalid("bad_amount");
    } else if (!unit) {
      return invalid(to ? "unexpected_args" : "unknown_contact");
    }
    if (unit) {
      if (token) return invalid("bad_amount");
      token = unit.toUpperCase() as SendToken;
    }
  }
  token ??= "USDC";
  if (amount) {
    const frac = amount.split(".")[1]?.replace(/0+$/, "") ?? "";
    if (!/[1-9]/.test(amount) || frac.length > (token === "USDC" ? 6 : 18)) return invalid("bad_amount");
  }
  return { kind: "send", token, to, amount };
}

/**
 * 주소록 이름은 완전히 같을 때만 주소로 바꾼다. 이름에 숫자나 토큰 단어가 들어갈 수 있으므로
 * («Kim 2», «ETH 금고») 가능한 해석을 모두 따져 하나로 정해지지 않으면 고르지 않는다.
 */
function resolveSend(args: string, ctx: CommandContext): ResolvedCommand {
  const parts = args ? args.split(" ") : [];
  const plain = readSendParts(parts, "");
  const named: SendResult[] = [];
  for (let from = 0; from < parts.length; from++) {
    for (let end = from + 1; end <= parts.length; end++) {
      const wanted = foldName(parts.slice(from, end).join(" "));
      const rest = [...parts.slice(0, from), ...parts.slice(end)];
      for (const c of ctx.contacts) if (foldName(c.name) === wanted) named.push(readSendParts(rest, c.address));
    }
  }
  const valid = [plain, ...named].filter((r) => r.kind === "send");
  if (valid.length > 1) return invalid("ambiguous_contact");
  return valid[0] ?? named[0] ?? plain;
}

/** 입력 한 줄을 명령 하나로 정한다. 같은 입력과 문맥이면 늘 같은 결과다. */
export function resolveCommand(input: string, ctx: CommandContext): ResolvedCommand {
  const text = tidy(input);
  if (!text) return { kind: "empty" };
  const slash = readSlash(input);
  if (!slash) return resolveTarget(text, ctx);
  const { name, args } = slash;
  if (!name) return { kind: "invalid", reason: "unknown_command" };
  if (name === "run") return args ? resolveTarget(args, ctx) : { kind: "needs_target" };
  if (name === "send") return resolveSend(args, ctx);
  if (args) return { kind: "invalid", reason: "unexpected_args" };
  switch (name) {
    case "topup":
      return { kind: "topup" };
    case "balance":
      return { kind: "balance" };
    case "pause":
      return { kind: "pause", paused: !ctx.paused };
    case "lock":
      return { kind: "lock", locked: !ctx.locked };
  }
}

/** 자동완성 후보. 명령 후보는 입력을 채우기만 하고, 대상 후보만 바로 실행할 수 있다. */
export function suggestCommands(input: string, ctx: CommandContext): Suggestion[] {
  const text = tidy(input);
  const slash = readSlash(input);
  const commands = (filter: (n: CommandName) => boolean): Suggestion[] =>
    COMMAND_NAMES.filter(filter).map((name) => ({
      kind: "command", key: `command:${name}`, name, complete: `/${name}${TAKES_ARGS.has(name) ? " " : ""}`,
    }));
  const targets = (query: string): Suggestion[] =>
    rankTargets(query, ctx).slice(0, MAX_SUGGESTIONS).map((x) => x.suggestion);

  if (!text) return commands(() => true);
  if (!slash) return targets(text);
  if (slash.name === "run" && (slash.spaced || slash.args)) return targets(slash.args);
  if (slash.spaced) return [];
  const aliased = new Set([...ALIASES].filter(([a]) => a.startsWith(slash.word)).map(([, n]) => n));
  return commands((n) => n.startsWith(slash.word) || aliased.has(n));
}

/**
 * Enter 로 실행할 기본 후보 위치. 해석 결과와 같은 대상일 때만 강조해,
 * 화면에 강조된 항목과 실제 실행 대상이 어긋나지 않게 한다.
 */
export function defaultSuggestion(resolved: ResolvedCommand, list: readonly Suggestion[]): number {
  if (resolved.kind === "invalid" && resolved.reason === "unknown_command") return list.length > 0 ? 0 : -1;
  return list.findIndex(
    (s) =>
      s.kind === "target" &&
      ((s.command.kind === "run_rule" && resolved.kind === "run_rule" && s.command.ruleId === resolved.ruleId) ||
        (s.command.kind === "run_service" && resolved.kind === "run_service" &&
          s.command.serviceId === resolved.serviceId)),
  );
}
