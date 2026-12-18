// AI 예산 고치기·끝내기 — 계정 0 키로 서명하므로 지갑 비밀번호가 든다.
// 편집 중에 폴링으로 판·키·체인이 바뀌면 검토한 값과 달라지므로 입력을 새 값으로 되돌린다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { cn } from "@/lib/cn";
import type { AgentId, AgentView, MandateView } from "@/lib/agentTypes";
import { friendlyError } from "@/lib/agents";
import { useChain } from "@/lib/chain";
import { parseBaseUnits } from "@/lib/format";
import { t } from "@/lib/i18n";
import { inputBase } from "@/components/ui";
import { WalletPasswordAction } from "@/components/WalletPasswordAction";
import { UnitInput } from "@/screens/settings/SettingsPrimitives";
import { useSealContext } from "@/screens/wallet/useSeal";

const MAX_SELLERS = 16;
const MAX_DAYS = 3650;

type Fields = { budget: string; daily: string; sellers: string; days: string };

function fieldsOf(m: MandateView | null): Fields {
  const live = m && !(m.expires_at > 0 && m.expires_at * 1000 <= Date.now());
  return {
    budget: m?.budget ?? "",
    daily: m && m.daily !== "0" ? m.daily : "",
    sellers: m?.sellers.join("\n") ?? "",
    days: !live ? "30" : m.expires_at === 0 ? "0" : String(Math.max(1, Math.ceil((m.expires_at * 1000 - Date.now()) / 86_400_000))),
  };
}

function check(f: Fields): string | null {
  const budget = parseBaseUnits(f.budget, 6);
  if (budget == null || budget <= 0n) return t("예산은 0보다 큰 USDC 금액이어야 해요.", "Budget must be a USDC amount above 0.");
  if (f.daily.trim() && parseBaseUnits(f.daily, 6) == null) return t("하루 한도를 확인하세요.", "Check the daily cap.");
  if (splitSellers(f.sellers).length > MAX_SELLERS) return t(`판매자는 ${MAX_SELLERS}곳까지예요.`, `Up to ${MAX_SELLERS} sellers.`);
  if (!/^\d+$/.test(f.days.trim()) || Number(f.days) > MAX_DAYS) {
    return t(`기간은 0에서 ${MAX_DAYS} 사이 정수(일)예요.`, `Days must be a whole number from 0 to ${MAX_DAYS}.`);
  }
  return null;
}

const splitSellers = (s: string) => s.split(/[\s,]+/).map((x) => x.trim()).filter(Boolean);

export function MandateForm({
  id,
  view,
  ending,
  onCancel,
  onDone,
}: {
  id: AgentId;
  view: AgentView;
  ending: boolean;
  onCancel: () => void;
  onDone: () => void;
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
    try {
      if (ending) {
        await invoke("end_mandate", { agent: id, password });
      } else {
        if (invalid) throw invalid;
        const live = !!m && m.expires_at > 0 && m.expires_at * 1000 > Date.now();
        await invoke("set_mandate", {
          agent: id,
          password,
          budget: f.budget.trim(),
          daily: f.daily.trim() || "0",
          sellers: splitSellers(f.sellers),
          expiresDays: Number(f.days.trim()),
          preserveExpiresAt: live && !daysEdited,
        });
      }
    } catch (e) {
      throw friendlyError(e, seal.block);
    }
    onDone();
  }

  return (
    <div className="space-y-4">
      {reset > 0 && (
        <p className="text-sm text-ink-500">{t("그 사이 AI 예산이 바뀌어 새 값으로 다시 채웠어요.", "The AI budget changed meanwhile, so the form was refilled.")}</p>
      )}
      {ending ? (
        <p className="text-sm leading-relaxed text-ink-700">
          {t("끝내면 이 AI는 지갑 한도만 받아요. 끝낸 기록도 서명해 남겨요.", "Ending it leaves this AI with just the wallet limits. The end is signed and kept too.")}
        </p>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-3">
            <UnitInput label={t("총예산", "Total budget")} unit="USDC" value={f.budget} onChange={set("budget")} />
            <UnitInput label={t("하루 한도 · 비우면 없음", "Per day · blank = none")} unit="USDC" value={f.daily} onChange={set("daily")} />
          </div>
          <label className="block">
            <span className="text-sm text-ink-500">
              {t(`허용 판매자 · 줄마다 주소나 origin · ${MAX_SELLERS}곳까지 · 비우면 제한 없음`,
                `Allowed sellers · an address or origin per line · up to ${MAX_SELLERS} · blank = any`)}
            </span>
            <textarea
              value={f.sellers}
              onChange={(e) => set("sellers")(e.target.value)}
              rows={3}
              spellCheck={false}
              placeholder="https://api.example.com"
              className={cn(inputBase, "mt-1.5 h-auto py-2.5 font-mono text-sm resize-none")}
            />
          </label>
          <UnitInput
            label={t("기간 · 0이면 끝 없음", "Period · 0 = no end")}
            unit={t("일", "days")}
            value={f.days}
            intOnly
            onChange={(v) => {
              set("days")(v);
              setDaysEdited(true);
            }}
          />
          {invalid && <p className="text-sm text-danger">{invalid}</p>}
        </>
      )}
      <WalletPasswordAction
        key={reset}
        label={ending ? t("서명하고 끝내기", "Sign and end") : t("서명하고 저장", "Sign and save")}
        run={sign}
      />
      <button type="button" onClick={onCancel} className="w-full text-sm text-ink-500 hover:text-ink-900 transition-colors">
        {t("취소", "Cancel")}
      </button>
    </div>
  );
}
