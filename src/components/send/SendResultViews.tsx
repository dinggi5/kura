// 송금 완료 및 결과 불명 화면(SendCard에서 단계별로 렌더링한다).

import { openUrl } from "@tauri-apps/plugin-opener";
import { motion } from "framer-motion";
import { AlertTriangle, Check, ExternalLink } from "lucide-react";
import { cn } from "@/lib/cn";
import { fmtExact } from "@/lib/format";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";

type ResultProps = {
  amount: string;
  token: string;
  txHash: string;
  explorerName: string;
  explorerTx: string;
  onSent: () => void;
};

export function SendDoneView({ amount, token, txHash, explorerName, explorerTx, onSent }: ResultProps) {
  return (
    <div className="mt-6 flex flex-col items-center py-4">
      <motion.div
        initial={{ scale: 0.7, opacity: 0 }}
        animate={{ scale: 1, opacity: 1 }}
        transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
        className="w-14 h-14 rounded-full flex items-center justify-center bg-ok text-ok-fg"
      >
        <Check size={26} strokeWidth={2.75} />
      </motion.div>
      <p className="mt-4 text-lg font-semibold tracking-tight text-ink-900">{t("전송 완료", "Sent")}</p>
      <p className="mt-1 flex items-baseline gap-1 text-md text-ink-500 num">
        {fmtExact(amount)} {token}
      </p>

      <button
        type="button"
        onClick={() => openUrl(explorerTx + txHash).catch(() => {})}
        className={cn(secondaryBtn, "mt-5 w-full bg-bg border border-line hover:not-disabled:bg-surface-hover")}
      >
        <ExternalLink size={14} />
        {t(`${explorerName}에서 보기`, `View on ${explorerName}`)}
      </button>
      <button type="button" onClick={onSent} className={cn(primaryBtn, "mt-2.5")}>
        {t("확인", "Done")}
      </button>
    </div>
  );
}

export function SendUnknownView({ amount, token, txHash, explorerName, explorerTx, onSent }: ResultProps) {
  return (
    <div className="mt-6 flex flex-col items-center py-4">
      <AlertTriangle size={30} strokeWidth={1.75} className="text-danger" />
      <p className="mt-4 text-lg font-semibold tracking-tight text-ink-900">
        {t("보냈는지 아직 모릅니다", "Not sure it went out yet")}
      </p>
      <p className="mt-1 text-md text-ink-500 num">
        {fmtExact(amount)} {token}
      </p>
      <p className="mt-4 text-center text-sm leading-relaxed text-ink-500">
        {t(
          "나갔을 수 있습니다. 다시 보내기 전에 내역이나 익스플로러에서 먼저 확인하십시오.",
          "It may have gone through. Check History or the explorer before sending again.",
        )}
      </p>
      {txHash && (
        <p dir="ltr" className="mt-2 font-mono text-sm text-ink-500 break-all text-center select-text">{txHash}</p>
      )}

      {txHash && (
        <button
          type="button"
          onClick={() => openUrl(explorerTx + txHash).catch(() => {})}
          className={cn(secondaryBtn, "mt-5 w-full bg-bg border border-line hover:not-disabled:bg-surface-hover")}
        >
          <ExternalLink size={14} />
          {t(`${explorerName}에서 보기`, `View on ${explorerName}`)}
        </button>
      )}
      <button type="button" onClick={onSent} className={cn(primaryBtn, txHash ? "mt-2.5" : "mt-5")}>
        {t("확인", "Done")}
      </button>
    </div>
  );
}
