// 에이전트 키 회수 — 되돌리기 어려운 일이라 맨 아래에 두고 한 번 더 묻는다.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentId } from "@/lib/agentTypes";
import { AGENT_NAME, cancelled, friendlyError, withSealPassword } from "@/lib/agents";
import { secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { useSealContext } from "@/screens/wallet/useSeal";

export function RevokeKey({ id, onChanged }: { id: AgentId; onChanged: () => void }) {
  const seal = useSealContext();
  const [ask, setAsk] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);
  const name = AGENT_NAME[id];

  async function revoke() {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await withSealPassword(seal.ask, t(`${name} 키 회수`, `Revoke ${name}'s key`), (password) =>
        invoke("revoke_agent_key", { id, password }),
      );
      setAsk(false);
      onChanged();
    } catch (e) {
      if (e !== cancelled) setError(friendlyError(e, seal.block));
    } finally {
      running.current = false;
      setBusy(false);
    }
  }

  return (
    <section className="space-y-3">
      {ask ? (
        <>
          <p className="text-sm leading-relaxed text-ink-700">
            {t(`${name}의 키를 지우시겠습니까? 다음 요청부터 키 없는 연결이 되고, AI 예산도 더는 쓰지 않습니다.`,
              `Delete ${name}'s key? From the next request it's a keyless connection, and its AI budget no longer applies.`)}
          </p>
          <div className="grid grid-cols-2 gap-2">
            <button type="button" disabled={busy} onClick={() => setAsk(false)} className={cn(secondaryBtn, "w-full")}>
              {t("취소", "Cancel")}
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void revoke()}
              className={cn(
                "h-10 inline-flex items-center justify-center gap-2 rounded-[var(--radius-control)]",
                "text-md font-medium tracking-tight bg-danger text-danger-fg",
                "transition-colors duration-[var(--duration-base)] hover:not-disabled:bg-danger-hover disabled:opacity-45",
              )}
            >
              {busy && <Loader2 size={14} className="animate-spin" />}
              {t("키 회수", "Revoke key")}
            </button>
          </div>
        </>
      ) : (
        <button
          type="button"
          onClick={() => setAsk(true)}
          className="text-sm text-ink-500 hover:text-danger transition-colors"
        >
          {t("키 회수", "Revoke key")}
        </button>
      )}
      {error && <p role="alert" className="text-sm text-danger break-words">{error}</p>}
    </section>
  );
}
