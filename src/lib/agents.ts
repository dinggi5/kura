// AI 연결 화면·환영 투어·승인 창이 같이 쓰는 에이전트 이름, 등록 상태 판정, 비밀번호 재시도 헬퍼.

import type { AgentId, AgentView } from "./agentTypes";
import type { ConnectError, ConnectStatus } from "./types";
import { isSealBlocked, isSealNeedsUnlock } from "./seal";
import { locale, t } from "./i18n";

export const AGENT_NAME: Record<AgentId, string> = {
  antigravity: "Antigravity",
  "claude-code": "Claude Code",
  codex: "Codex",
};

export const CONNECT_COMMAND: Record<AgentId, string> = {
  antigravity: "connect_antigravity",
  "claude-code": "connect_claude_code",
  codex: "connect_codex",
};

export function agentName(id: string): string {
  return (AGENT_NAME as Record<string, string>)[id] ?? id;
}

export type Registration = { on: boolean; other: boolean; keyed: boolean; tool: boolean };

/** 클라이언트별 설정 파일 감지 결과. tool 은 원클릭 등록을 대신할 길(앱·CLI)이 있는지다. */
export function registration(status: ConnectStatus | null, id: AgentId): Registration {
  if (!status) return { on: false, other: false, keyed: false, tool: false };
  if (id === "antigravity") {
    return { on: status.ag_registered, other: status.ag_registered_other, keyed: status.ag_keyed, tool: status.ag_installed };
  }
  if (id === "claude-code") {
    return { on: status.cli_registered, other: status.cli_registered_other, keyed: status.cli_keyed, tool: !!status.cli_path };
  }
  return { on: status.codex_registered, other: status.codex_registered_other, keyed: status.codex_keyed, tool: !!status.codex_path };
}

export type AgentState = "live" | "set" | "stale" | "keyless" | "off";

export function agentState(reg: Registration, view: AgentView | null): AgentState {
  if (reg.other) return "stale";
  if (!reg.on) return "off";
  if (!reg.keyed || !view?.registered) return "keyless";
  if (view.alive) return view.keyed ? "live" : "keyless";
  return "set";
}

export function stateLabel(s: AgentState): string {
  return {
    live: t("사용 중", "In use"),
    set: t("연결됨", "Connected"),
    stale: t("옛 경로", "Old path"),
    keyless: t("키 없음", "No key"),
    off: t("꺼짐", "Off"),
  }[s];
}

/** 연결 대행 명령은 `{ message }` 객체로, 나머지는 문자열로 실패한다. */
export function errText(e: unknown): string {
  if (typeof e === "object" && e !== null && typeof (e as { message?: unknown }).message === "string") {
    return (e as { message: string }).message;
  }
  return String(e);
}

export function toConnectError(e: unknown): ConnectError {
  const err = e as Partial<ConnectError> | undefined;
  return { message: errText(e), restore_command: typeof err?.restore_command === "string" ? err.restore_command : null };
}

export const cancelled = Symbol("cancelled");
export type AskPassword = (title: string) => Promise<string | null>;

/** 잠긴 봉인을 바꾸는 일은 먼저 비밀번호 없이 시도하고, `SEAL_NEEDS_UNLOCK` 이면 한 번만 물어 다시 한다. */
export async function withSealPassword<T>(
  ask: AskPassword,
  title: string,
  run: (password: string | null) => Promise<T>,
): Promise<T> {
  try {
    return await run(null);
  } catch (e) {
    if (!isSealNeedsUnlock(errText(e))) throw e;
    const password = await ask(title);
    if (!password) throw cancelled;
    try {
      return await run(password);
    } catch (again) {
      if (isSealNeedsUnlock(errText(again))) {
        throw t("비밀번호가 맞지 않습니다.", "That password didn't match.");
      }
      throw again;
    }
  }
}

/** 봉인 차단은 복구 화면으로 넘기고 사용자에게는 짧게 말한다. */
export function friendlyError(e: unknown, onBlocked: () => void): string {
  const text = errText(e);
  if (isSealBlocked(text)) {
    onBlocked();
    return t("설정 보호를 먼저 확인하십시오.", "Review settings protection first.");
  }
  return text;
}

export const shellQuote = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;

export const FALLBACK_MCP_PATH = "/Applications/Kura.app/Contents/MacOS/kura-mcp";

/** 직접 등록 명령(Antigravity 는 mcpServers 에 넣을 항목). */
export function manualEntry(id: AgentId, mcpPath: string): string {
  const q = shellQuote(mcpPath);
  if (id === "claude-code") return `claude mcp add --scope user kura -e KURA_AGENT=claude-code -- ${q}`;
  if (id === "codex") return `codex mcp add kura --env KURA_AGENT=codex -- ${q}`;
  return JSON.stringify({ kura: { command: mcpPath, args: [], env: { KURA_AGENT: "antigravity" } } }, null, 2);
}

export const day = (ts: number) => new Date(ts * 1000).toLocaleDateString(locale());
