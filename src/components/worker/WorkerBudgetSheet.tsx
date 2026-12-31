// 워커 예산 시트 — AI 연결 화면의 예산 폼을 그대로 쓰고, 현황과 종료만 워커에 맞게 잇는다.

import { useState } from "react";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { WORKER_AGENT, type WorkerStatusView } from "@/lib/worker";
import { secondaryBtn } from "@/components/ui";
import { MandateForm } from "@/screens/connect/MandateForm";
import { WorkerSheetFrame } from "./WorkerSheetFrame";

export function WorkerBudgetSheet({ status, onClose, onChanged }: {
  status: WorkerStatusView;
  onClose: () => void;
  onChanged: () => void;
}) {
  const m = status.mandate;
  const [ending, setEnding] = useState(false);
  const [busy, setBusy] = useState(false);
  const usage = status.mandate_usage;
  return (
    <WorkerSheetFrame title={ending ? t("워커 예산 종료", "End worker budget") : t("워커 예산", "Worker budget")} busy={busy} onClose={onClose}>
      <div className="mb-5 space-y-1 text-md leading-relaxed text-ink-700 num">
        {status.mandate_error ? (
          <p role="alert" className="text-danger break-words">{status.mandate_error}</p>
        ) : m ? (
          <p>
            {t(`${fmtExact(usage?.used)} / ${fmtExact(m.budget)} USDC 사용`, `${fmtExact(usage?.used)} / ${fmtExact(m.budget)} USDC used`)}
          </p>
        ) : (
          <p>{t("예산이 없으면 지갑의 자율 결제 한도만 따릅니다.", "Without a budget, only the wallet's autopay limits apply.")}</p>
        )}
      </div>
      <MandateForm
        key={ending ? "end" : "edit"}
        id={WORKER_AGENT}
        view={{
          id: WORKER_AGENT,
          registered: status.key_registered,
          address: status.key_address,
          key_file: status.key_file,
          alive: status.alive,
          keyed: status.keyed,
          mandate: m,
          mandate_error: status.mandate_error,
        }}
        ending={ending}
        onCancel={() => { if (!busy) (ending ? setEnding(false) : onClose()); }}
        onBusyChange={setBusy}
        onDone={() => { onChanged(); onClose(); }}
      />
      {m && !ending && !busy && (
        <button type="button" onClick={() => setEnding(true)} className={`${secondaryBtn} mt-4 w-full text-danger`}>
          {t("예산 종료", "End budget")}
        </button>
      )}
    </WorkerSheetFrame>
  );
}
