// AI 예산 수정·종료 — 총액 · 하루 한도 · 허용 판매자 · 기간을 한 흐름으로 받고, 계정 0 키로 서명하므로 지갑 비밀번호가 든다.
// 편집 중에 폴링으로 판·키·체인이 바뀌면 검토한 값과 달라지므로 입력을 새 값으로 되돌린다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { cn } from "@/lib/cn";
import type { AgentId, AgentView, MandateView } from "@/lib/agentTypes";
import { friendlyError } from "@/lib/agents";
import { splitSellerLines } from "@/lib/catalog";
import { useChain } from "@/lib/chain";
import { hasWildcardSeller } from "@/lib/domain";
import { parseBaseUnits } from "@/lib/format";
import { t } from "@/lib/i18n";
import { WORKER_AGENT, workerApi } from "@/lib/worker";
import { inputBase } from "@/components/ui";
import { WalletPasswordAction } from "@/components/WalletPasswordAction";
import { useSealContext } from "@/screens/wallet/useSeal";
import { CatalogChips } from "./CatalogChips";

const MAX_SELLERS = 16;
const MAX_DAYS = 3650;

type Fields = { budget: string; daily: string; autoPerTx: string; sellers: string; days: string };

function fieldsOf(m: MandateView | null): Fields {
  const live = m && !(m.expires_at > 0 && m.expires_at * 1000 <= Date.now());
  return {
    budget: m?.budget ?? "",
    daily: m && m.daily !== "0" ? m.daily : "",
    autoPerTx: m && m.auto_per_tx !== "0" ? m.auto_per_tx : "",
    sellers: m?.sellers.join("\n") ?? "",
    days: !live ? "30" : m.expires_at === 0 ? "0" : String(Math.max(1, Math.ceil((m.expires_at * 1000 - Date.now()) / 86_400_000))),
  };
}

function check(f: Fields): string | null {
  const budget = parseBaseUnits(f.budget, 6);
  if (budget == null || budget <= 0n) return t("예산은 0보다 큰 USDC 금액이어야 합니다.", "Budget must be a USDC amount above 0.");
  const daily = f.daily.trim() ? parseBaseUnits(f.daily, 6) : 0n;
  if (daily == null) return t("하루 한도를 확인해 주십시오.", "Check the daily limit.");
  if (f.autoPerTx.trim()) {
    const autoPerTx = parseBaseUnits(f.autoPerTx, 6);
    if (autoPerTx == null) return t("자율 건당 한도를 확인해 주십시오.", "Check the autopay per-payment limit.");
    if (autoPerTx > budget) return t("자율 건당 한도는 예산 총액보다 클 수 없습니다.", "Autopay per-payment limit cannot exceed the total budget.");
    if (daily > 0n && autoPerTx > daily) return t("자율 건당 한도는 하루 한도보다 클 수 없습니다.", "Autopay per-payment limit cannot exceed the daily limit.");
  }
  const sellers = splitSellerLines(f.sellers);
  if (sellers.length > MAX_SELLERS) return t(`판매자는 ${MAX_SELLERS}곳까지입니다.`, `Up to ${MAX_SELLERS} sellers.`);
  if (hasWildcardSeller(sellers)) return t("허용 판매자에 와일드카드(*)는 사용할 수 없습니다.", "Wildcards (*) are not allowed in sellers.");
  if (!/^\d+$/.test(f.days.trim()) || Number(f.days) > MAX_DAYS) {
    return t(`기간은 0에서 ${MAX_DAYS} 사이 정수(일)로 입력하십시오. 0 = 끝 없음.`, `Enter days as a whole number from 0 to ${MAX_DAYS} (0 = no end).`);
  }
  return null;
}

export function MandateForm({
  id,
  view,
  ending,
  onCancel,
  onDone,
  onBusyChange,
}: {
  id: AgentId;
  view: AgentView;
  ending: boolean;
  onCancel: () => void;
  onDone: () => void;
  /** 서명 중에는 폼을 담은 시트가 닫히지 않게 한다. */
  onBusyChange?: (busy: boolean) => void;
}) {
  const seal = useSealContext();
  const chain = useChain();
  const m = view.mandate;
  const [f, setF] = useState<Fields>(() => fieldsOf(m));
  const [daysEdited, setDaysEdited] = useState(false);
  const [reset, setReset] = useState(0);
  const sig = JSON.stringify([chain.id, view.address, m]);
  const reviewed = useRef(sig);
  useEffect(() => {
    if (reviewed.current === sig) return;
    reviewed.current = sig;
    setF(fieldsOf(m));
    setDaysEdited(false);
    setReset((n) => n + 1);
  }, [sig, m]);

  const invalid = ending ? null : check(f);
  const set = (k: keyof Fields) => (v: string) => setF((x) => ({ ...x, [k]: v }));

  async function sign(password: string) {
    onBusyChange?.(true);
    try {
      if (ending) {
        if (id === WORKER_AGENT) await workerApi.endMandate(password);
        else await invoke("end_mandate", { agent: id, password });
      } else {
        if (invalid) throw invalid;
        const live = !!m && !m.stale && m.expires_at > 0 && m.expires_at * 1000 > Date.now();
        const input = {
          password,
          budget: f.budget.trim(),
          daily: f.daily.trim() || "0",
          sellers: splitSellerLines(f.sellers),
          expiresDays: Number(f.days.trim()),
          preserveExpiresAt: live && !daysEdited,
          autoPerTx: f.autoPerTx.trim() || "0",
        };
        if (id === WORKER_AGENT) await workerApi.setMandate(input);
        else await invoke("set_mandate", { agent: id, ...input });
      }
    } catch (e) {
      throw friendlyError(e, seal.block);
    } finally {
      onBusyChange?.(false);
    }
    onDone();
  }

  return (
    <div className="max-w-[480px] space-y-4">
      {reset > 0 && (
        <p className="text-sm text-ink-500">
          {t("그 사이 AI 예산이 바뀌어 새 값으로 다시 채웠습니다.", "The AI budget changed meanwhile, so the form was refilled.")}
        </p>
      )}
      {ending ? (
        <p className="text-md leading-relaxed text-ink-700">
          {t(
            "AI 예산을 종료하면 이 AI는 AI 예산 없이 지갑 한도만 받습니다. 종료 기록도 서명해 남깁니다.",
            "Ending it leaves this AI with only the wallet limits. The end is signed and kept too.",
          )}
        </p>
      ) : (
        <>
          <Field label={t("예산 (USDC)", "Budget (USDC)")}>
            <input value={f.budget} onChange={(e) => set("budget")(e.target.value)} inputMode="decimal" placeholder="1.00" className={cn(inputBase, "text-md num")} />
          </Field>
          <Field label={t("하루 한도 (USDC, 비우면 없음)", "Daily limit (USDC, blank = none)")}>
            <input value={f.daily} onChange={(e) => set("daily")(e.target.value)} inputMode="decimal" placeholder="0.20" className={cn(inputBase, "text-md num")} />
          </Field>
          <Field label={t("자율 결제 건당 한도 (USDC, 비우면 자율 결제 안 함)", "Autopay per-payment limit (USDC, blank = off)")}>
            <input value={f.autoPerTx} onChange={(e) => set("autoPerTx")(e.target.value)} inputMode="decimal" placeholder="0.10" className={cn(inputBase, "text-md num")} />
          </Field>
          <Field
            label={t(
              `허용 판매자 (받는 주소나 origin, 줄마다 하나 · ${MAX_SELLERS}곳까지 · 비우면 아무 판매자)`,
              `Allowed sellers (pay-to address or origin, one per line · up to ${MAX_SELLERS} · blank = any)`,
            )}
          >
            <textarea
              value={f.sellers}
              onChange={(e) => set("sellers")(e.target.value)}
              rows={3}
              spellCheck={false}
              placeholder="https://api.example.com"
              className={cn(inputBase, "h-auto py-2.5 font-mono text-sm resize-none")}
            />
          </Field>
          <CatalogChips value={f.sellers} maxSellers={MAX_SELLERS} onChange={set("sellers")} />
          <Field label={t("기간 (일, 0 = 끝 없음)", "Period (days, 0 = no end)")}>
            <input
              value={f.days}
              onChange={(e) => {
                set("days")(e.target.value);
                setDaysEdited(true);
              }}
              inputMode="numeric"
              className={cn(inputBase, "text-md num")}
            />
          </Field>
          {invalid && <p className="text-sm text-danger">{invalid}</p>}
        </>
      )}
      <WalletPasswordAction
        key={reset}
        label={ending ? t("종료 서명", "Sign the end") : t("AI 예산 서명", "Sign AI budget")}
        run={sign}
      />
      <button type="button" onClick={onCancel} className="w-full text-sm text-ink-500 hover:text-ink-900 transition-colors">
        {t("취소", "Cancel")}
      </button>
    </div>
  );
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="block">
      <span className="block mb-1.5 text-sm text-ink-500">{label}</span>
      {children}
    </label>
  );
}
