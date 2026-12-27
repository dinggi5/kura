// AI 연결 화면·환영 투어·승인 창이 같이 쓰는 에이전트 이름, 등록 상태 판정, 비밀번호 재시도 헬퍼.

import {
  CUSTOM_AGENT_PREFIX,
  LEGACY_AGENT_IDS,
  OFFICIAL_AGENT_IDS,
  PRIMARY_AGENT_IDS,
  type AgentId,
  type AgentView,
  type LegacyAgentId,
  type OfficialAgentId,
  type PrimaryAgentId,
} from "./agentTypes";
import type { ConnectError, ConnectStatus } from "./types";
import { isSealBlocked, isSealNeedsUnlock } from "./seal";
import { locale, t } from "./i18n";

export const AGENT_NAME: Record<OfficialAgentId, string> = {
  antigravity: "Antigravity",
  "claude-code": "Claude Code",
  codex: "Codex",
  "claude-desktop": t("Claude 데스크톱", "Claude Desktop"),
  cursor: "Cursor",
};

export const CONNECT_COMMAND: Record<OfficialAgentId, string> = {
  antigravity: "connect_antigravity",
  "claude-code": "connect_claude_code",
  codex: "connect_codex",
  "claude-desktop": "connect_claude_desktop",
  cursor: "connect_cursor",
};

export function isPrimaryAgent(id: string): id is PrimaryAgentId {
  return (PRIMARY_AGENT_IDS as readonly string[]).includes(id);
}

export function isLegacyAgent(id: string): id is LegacyAgentId {
  return (LEGACY_AGENT_IDS as readonly string[]).includes(id);
}

/** 현재 시각 기준 유효한(stale 아님 · 미만료) AI 예산 위임장이 있는지 판정한다. */
export function hasActiveMandate(view: AgentView | null | undefined): boolean {
  const m = view?.mandate;
  return Boolean(m && !m.stale && (m.expires_at === 0 || m.expires_at * 1000 > Date.now()));
}

export function isOfficialAgent(id: string): id is OfficialAgentId {
  return (OFFICIAL_AGENT_IDS as readonly string[]).includes(id);
}

const CUSTOM_SLUG_RE = /^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$/;

/** `custom-<slug>`의 slug 검증(1~32자 ASCII 소문자·숫자·내부 단일 `-`). */
export function customSlugOk(slug: string): boolean {
  return CUSTOM_SLUG_RE.test(slug) && !slug.includes("--");
}

export function isCustomAgent(id: string): boolean {
  return id.startsWith(CUSTOM_AGENT_PREFIX) && customSlugOk(id.slice(CUSTOM_AGENT_PREFIX.length));
}

export function agentName(id: string): string {
  return isOfficialAgent(id) && Object.prototype.hasOwnProperty.call(AGENT_NAME, id)
    ? AGENT_NAME[id]
    : id;
}

export type Registration = {
  on: boolean;
  other: boolean;
  keyed: boolean;
  tool: boolean;
  disabled?: boolean;
};

/** 클라이언트별 설정 파일 감지 결과. tool 은 원클릭 등록을 대신할 길(앱·CLI)이 있는지다. */
export function registration(status: ConnectStatus | null, id: AgentId): Registration {
  if (!status || !isOfficialAgent(id)) {
    return { on: false, other: false, keyed: false, tool: false };
  }
  if (id === "antigravity") {
    return { on: status.ag_registered, other: status.ag_registered_other, keyed: status.ag_keyed, tool: status.ag_installed };
  }
  if (id === "claude-code") {
    return { on: status.cli_registered, other: status.cli_registered_other, keyed: status.cli_keyed, tool: !!status.cli_path };
  }
  if (id === "codex") {
    return { on: status.codex_registered, other: status.codex_registered_other, keyed: status.codex_keyed, tool: !!status.codex_path };
  }
  if (id === "claude-desktop") {
    return {
      on: status.desktop_ext_installed && !status.desktop_ext_disabled,
      other: false,
      keyed: status.desktop_ext_keyed,
      tool: status.desktop_installed,
      disabled: status.desktop_ext_installed && status.desktop_ext_disabled,
    };
  }
  return {
    on: status.cursor_registered,
    other: status.cursor_registered_other,
    keyed: status.cursor_registered_keyed,
    tool: status.cursor_installed,
  };
}

export type AgentState = "live" | "set" | "stale" | "keyless" | "off";

export function agentState(reg: Registration, view: AgentView | null, id?: AgentId): AgentState {
  if (id && !isOfficialAgent(id)) {
    if (!view?.registered) return "off";
    if (!view.key_file) return "keyless";
    if (view.alive) return view.keyed ? "live" : "keyless";
    return "set";
  }
  if (reg.other) return "stale";
  if (!reg.on) return "off";
  if (!reg.keyed || !view?.registered || !view.key_file) return "keyless";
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

/** 직접 등록 명령(Antigravity · Cursor · 사용자 지정은 mcpServers 에 넣을 항목). */
export function manualEntry(id: AgentId, mcpPath: string): string {
  const q = shellQuote(mcpPath);
  if (id === "claude-code") return `claude mcp add --scope user kura -e KURA_AGENT=claude-code -- ${q}`;
  if (id === "codex") return `codex mcp add kura --env KURA_AGENT=codex -- ${q}`;
  return JSON.stringify({ kura: { command: mcpPath, args: [], env: { KURA_AGENT: id } } }, null, 2);
}

export const day = (ts: number) => new Date(ts * 1000).toLocaleDateString(locale());
