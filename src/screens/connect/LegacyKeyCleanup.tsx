// 이전 버전(v0.9.1 이하)에서 봉인 등록부(agents.json)에 남은 레거시 키(claude-desktop · cursor) 1회 정리 경로.
// 등록된 레거시 키가 없는 신규·미등록 환경에서는 렌더링하지 않는다.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentView } from "@/lib/agentTypes";
import { agentName, cancelled, friendlyError, hasActiveMandate, withSealPassword } from "@/lib/agents";
import { secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { useSealContext } from "@/screens/wallet/useSeal";

export function LegacyKeyCleanup({
  agents,
  onChanged,
}: {
  agents: AgentView[];
  onChanged: () => void;
}) {
  const seal = useSealContext();
  const [askingId, setAskingId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);

  if (agents.length === 0) return null;

  async function revoke(id: string) {
    if (running.current) return;
    running.current = true;
    setBusyId(id);
    setError(null);
    const name = agentName(id);
    try {
      await withSealPassword(seal.ask, t(`${name} 키 회수`, `Revoke ${name}'s key`), (password) =>
        invoke("revoke_agent_key", { id, password }),
      );
      setAskingId(null);
      onChanged();
    } catch (e) {
      if (e !== cancelled) setError(friendlyError(e, seal.block));
    } finally {
      running.current = false;
      setBusyId(null);
    }
  }

  return (
    <section
      aria-label={t("이전 연결 키 정리", "Clean up legacy keys")}
      className="rounded-[var(--radius-card)] bg-surface px-5 py-4 space-y-3"
    >
      <div className="space-y-1">
        <h3 className="text-md font-semibold tracking-tight text-ink-900">
          {t("이전 연결 키 정리", "Clean up legacy keys")}
        </h3>
        <p className="text-sm leading-relaxed text-ink-500">
          {t(
            "이전 버전에서 등록한 연결 키가 봉인에 남아 있습니다. 회수하면 등록부와 키 파일에서 지워지며, 각 앱의 설정과 과거 거래 내역·영수증 검증은 그대로 유지됩니다.",
            "Connection keys registered in an earlier version remain in your seal. Revoking removes them from the registry and deletes the key files while leaving each app's own settings, past activity, and receipt verification intact.",
          )}
        </p>
      </div>

      <ul className="space-y-2.5">
        {agents.map((agent) => {
          const name = agentName(agent.id);
          const asking = askingId === agent.id;
          const busy = busyId === agent.id;
          const withMandate = hasActiveMandate(agent);

          return (
            <li key={agent.id} className="space-y-2.5">
              <div className="flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <p className="text-md font-medium text-ink-900 truncate">{name}</p>
                  {(withMandate || !agent.key_file) && (
                    <p className="text-sm text-ink-500 truncate">
                      {withMandate
                        ? t("AI 예산 적용 중", "AI budget active")
                        : t("봉인 등록만 남음", "Sealed registration only")}
                    </p>
                  )}
                </div>
                {!asking && (
                  <button
                    type="button"
                    disabled={busyId !== null}
                    onClick={() => {
                      setAskingId(agent.id);
                      setError(null);
                    }}
                    className="shrink-0 text-sm text-ink-500 hover:text-danger transition-colors disabled:opacity-45"
                  >
                    {t("키 회수", "Revoke key")}
                  </button>
                )}
              </div>

              {asking && (
                <div className="space-y-2.5">
                  <p className="text-sm leading-relaxed text-ink-700">
                    {withMandate
                      ? t(
                          `${name}의 키를 회수하시겠습니까? 봉인 등록부와 키 파일에서 지워지고, 이 AI의 예산도 함께 해지됩니다.`,
                          `Revoke ${name}'s key? It will be removed from the sealed registry and key file, and its AI budget will end.`,
                        )
                      : t(
                          `${name}의 키를 회수하시겠습니까? 봉인 등록부와 키 파일에서 지워집니다.`,
                          `Revoke ${name}'s key? It will be removed from the sealed registry and key file.`,
                        )}
                  </p>
                  <div className="grid grid-cols-2 gap-2">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        setAskingId(null);
                        setError(null);
                      }}
                      className={cn(secondaryBtn, "w-full bg-bg")}
                    >
                      {t("취소", "Cancel")}
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void revoke(agent.id)}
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
                </div>
              )}
            </li>
          );
        })}
      </ul>

      {error && (
        <p role="alert" className="text-sm text-danger break-words">
          {error}
        </p>
      )}
    </section>
  );
}
