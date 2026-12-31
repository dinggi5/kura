// AI 사용액 장부 복구 — 시계가 이르면 기록 날짜를 오늘로 당기고, 손상이면 옆에 보관한 뒤 새로 시작한다.
// 결말을 모르는 예약은 사람이 내역을 확인한 뒤 AI 예산에서 뺀다.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentId, SpendHealth } from "@/lib/agentTypes";
import { cancelled, friendlyError, withSealPassword } from "@/lib/agents";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { byOs } from "@/lib/platform";
import { useSealContext } from "@/screens/wallet/useSeal";

const pill = cn(
  "h-8 px-3.5 inline-flex items-center gap-1.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
  "bg-bg text-ink-700 hover:bg-surface-hover transition-colors duration-[var(--duration-base)] disabled:opacity-45",
);

/** 비밀번호가 필요하면 묻고 한 번만 실행한다. */
function useSealedAction<T = unknown>(
  title: string,
  run: (password: string | null) => Promise<T>,
  onDone: (result: T) => void,
) {
  const seal = useSealContext();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);
  async function go() {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      const result = await withSealPassword(seal.ask, title, run);
      onDone(result);
    } catch (e) {
      if (e !== cancelled) setError(friendlyError(e, seal.block));
    } finally {
      running.current = false;
      setBusy(false);
    }
  }
  return { busy, error, go };
}

export function LedgerRepair({
  health, onChanged, onNotice,
}: {
  health: Exclude<SpendHealth, "ok">;
  onChanged: () => void;
  onNotice?: (message: string) => void;
}) {
  const clock = health === "clock";
  const keychain = health === "keychain";
  const [rechecking, setRechecking] = useState(false);
  const action = useSealedAction<string | null>(
    t("AI 사용액 장부 새로 시작", "Start the AI ledger over"),
    (password) => invoke<string | null>("repair_agent_spend", { password }),
    (notice) => {
      if (notice) onNotice?.(notice);
      onChanged();
    },
  );
  async function recheckKeychain() {
    if (rechecking) return;
    setRechecking(true);
    try {
      await invoke("agent_spend_health", { force: true });
    } catch {
      // 다음 폴링과 refreshAll에서 상태를 다시 반영한다.
    } finally {
      setRechecking(false);
      onChanged();
    }
  }
  return (
    <section role="alert" className="space-y-3 px-5 py-4 rounded-[var(--radius-card)] bg-surface">
      <p className="text-sm leading-relaxed text-danger">
        {clock
          ? t("기기 시계가 AI 사용액 장부의 마지막 기록보다 일러서 등록된 AI의 결제를 막고 있습니다.",
            "The device clock is earlier than the AI spending ledger's last entry, so registered AIs can't pay.")
          : keychain
          ? t(`${byOs("키체인", "Windows 자격 증명 관리자")}에서 AI 사용액 장부 기준점을 확인하지 못해 등록된 AI의 결제를 막고 있습니다.`,
            `Couldn't verify the AI spending ledger checkpoint in ${byOs("Keychain", "Windows Credential Manager")}, so registered AIs can't pay.`)
          : t("AI 사용액 장부를 읽지 못해 등록된 AI의 결제를 막고 있습니다.",
            "Couldn't read the AI spending ledger, so registered AIs can't pay.")}
      </p>
      <p className="text-sm leading-relaxed text-ink-500">
        {clock
          ? t("시계를 맞추면 저절로 풀립니다. 지금 시계가 맞다면 기록 날짜를 오늘로 당기십시오. 금액은 그대로 남습니다.",
            "Fixing the clock clears this. If the clock is right now, move the entries to today. The amounts stay.")
          : keychain
          ? t(`${byOs("키체인 잠금을 풀거나 접근을 허용한 뒤 잠시 후", "Windows에서 로그아웃했다가 로그인한 뒤")} 다시 확인하십시오. 장부 파일은 그대로 유지됩니다.`,
            `${byOs("Unlock Keychain or allow access, then check again shortly.", "Sign out of Windows and back in, then check again.")} Your ledger file stays intact.`)
          : t("새로 시작하면 지금 파일은 옆에 보관하고 거래 내역의 AI 예산 기록으로 사용액을 다시 셉니다. 내역에서 확인하지 못한 항목만 0부터 세며, 열린 프로젝트 예산과 자율 결제도 닫힙니다.",
            "Starting over keeps the current file aside and recounts AI budgets from your activity. Only items missing from activity start at 0, and open project budgets and autopay close too.")}
      </p>
      {keychain ? (
        <button type="button" disabled={rechecking} onClick={() => void recheckKeychain()} className={pill}>
          {rechecking && <Loader2 size={12} className="animate-spin" />}
          {t("다시 확인", "Check again")}
        </button>
      ) : (
        <button type="button" disabled={action.busy} onClick={() => void action.go()} className={pill}>
          {action.busy && <Loader2 size={12} className="animate-spin" />}
          {clock ? t("오늘로 당기기", "Move to today") : t("새로 시작", "Start over")}
        </button>
      )}
      {action.error && <p className="text-sm text-danger break-words">{action.error}</p>}
    </section>
  );
}

export function UnresolvedNote({ id, amount, onChanged }: { id: AgentId; amount: string; onChanged: () => void }) {
  const action = useSealedAction(
    t("확인하지 못한 결제 빼기", "Remove unconfirmed payments"),
    (password) => invoke("release_unresolved", { agent: id, expected: amount, password }),
    onChanged,
  );
  return (
    <div className="space-y-2">
      <p className="text-sm leading-relaxed text-ink-500">
        {t(`나갔는지 확인하지 못한 결제 ${fmtExact(amount)} USDC가 예산에 잡혀 있습니다. 내역에서 나가지 않은 걸 확인했다면 예산에서 뺄 수 있습니다. 빼면 자율 결제도 잠깁니다.`,
          `${fmtExact(amount)} USDC of payments that couldn't be confirmed still counts against the budget. If the history shows they didn't go out, you can remove them. Autopay locks when you do.`)}
      </p>
      <button type="button" disabled={action.busy} onClick={() => void action.go()} className={pill}>
        {action.busy && <Loader2 size={12} className="animate-spin" />}
        {t("예산에서 빼기", "Remove from budget")}
      </button>
      {action.error && <p role="alert" className="text-sm text-danger break-words">{action.error}</p>}
    </div>
  );
}
