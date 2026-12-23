// 직접 등록 — 키를 먼저 만들어 둔 뒤 명령(Antigravity · Cursor 는 설정 항목)을 보여 준다.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Copy, Loader2 } from "lucide-react";
import type { AgentId } from "@/lib/agentTypes";
import { agentName, cancelled, friendlyError, manualEntry, withSealPassword } from "@/lib/agents";
import { useCopy } from "@/lib/useCopy";
import { t } from "@/lib/i18n";
import { useSealContext } from "@/screens/wallet/useSeal";
import { CodeBox } from "./ConnectPrimitives";

function manualHint(id: AgentId): string {
  if (id === "antigravity") {
    return t(
      "~/.gemini/config/mcp_config.json 의 mcpServers 안에 이 항목을 넣으십시오.",
      "Add this entry under mcpServers in ~/.gemini/config/mcp_config.json.",
    );
  }
  if (id === "cursor") {
    return t(
      "~/.cursor/mcp.json 의 mcpServers 안에 이 항목을 넣으십시오.",
      "Add this entry under mcpServers in ~/.cursor/mcp.json.",
    );
  }
  return t(
    "터미널에 붙여 넣으면 이 AI의 키로 등록됩니다.",
    "Paste this into Terminal to register with this AI's key.",
  );
}

export function ManualRegister({
  id,
  mcpPath,
  onPrepared,
}: {
  id: AgentId;
  mcpPath: string;
  onPrepared?: () => void;
}) {
  const seal = useSealContext();
  const [shown, setShown] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);
  const [copied, copy] = useCopy();
  const entry = manualEntry(id, mcpPath);
  const isJson = id === "antigravity" || id === "cursor";
  const name = agentName(id);

  async function prepare() {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await withSealPassword(seal.ask, t(`${name} 키 만들기`, `Create a key for ${name}`), (password) =>
        invoke<string>("prepare_agent_key", { id, password }),
      );
      setShown(true);
      onPrepared?.();
    } catch (e) {
      if (e !== cancelled) setError(friendlyError(e, seal.block));
    } finally {
      running.current = false;
      setBusy(false);
    }
  }

  if (!shown) {
    return (
      <div className="space-y-2">
        <button
          type="button"
          onClick={() => void prepare()}
          disabled={busy}
          className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ink-900 transition-colors disabled:opacity-40"
        >
          {busy && <Loader2 size={12} className="animate-spin" />}
          {t("직접 등록하기", "Register it yourself")}
        </button>
        {error && <p role="alert" className="text-sm text-danger break-words">{error}</p>}
      </div>
    );
  }

  return (
    <div className="space-y-2.5">
      <p className="text-sm leading-relaxed text-ink-500">{manualHint(id)}</p>
      <CodeBox text={entry} />
      <button
        type="button"
        onClick={() => copy(entry)}
        className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ok transition-colors"
      >
        {copied ? <Check size={12} /> : <Copy size={12} />}
        {isJson ? t("항목 복사", "Copy entry") : t("명령 복사", "Copy command")}
      </button>
    </div>
  );
}
