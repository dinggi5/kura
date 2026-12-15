// 송금 완료 및 결과 불명 화면(SendCard에서 단계별로 렌더링한다).

import { openUrl } from "@tauri-apps/plugin-opener";
import { motion } from "framer-motion";
import { AlertTriangle, Check, ExternalLink } from "lucide-react";
import { cn } from "@/lib/cn";
import { fmtAmount } from "@/lib/format";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";

type ResultProps = {
  amount: string;
  token: "USDC" | "ETH";
  txHash: string;
  explorerName: string;
  explorerTx: string;
  onSent: () => void;
};

export function SendDoneView({ amount, token, txHash, explorerName, explorerTx, onSent }: ResultProps) {
  return (
    <div className="mt-6 flex flex-col items-center py-4">
      <motion.div
        initial={{ scale: 0.4, opacity: 0, rotate: -12 }}
        animate={{ scale: 1, opacity: 1, rotate: 0 }}
        transition={{ type: "spring", stiffness: 380, damping: 16 }}
        className="w-14 h-14 rounded-full flex items-center justify-center bg-[var(--color-accent)] text-white"
      >
        <Check size={26} strokeWidth={3} />
      </motion.div>
      <p className="mt-4 text-[15px] tracking-tight">{t("전송 완료", "Sent")}</p>
      <p className="mt-1 flex items-baseline gap-1 text-[13px] text-[var(--color-ink-500)] num">
        {fmtAmount(amount, 6)} {token}
      </p>

      <button
        type="button"
        onClick={() => openUrl(explorerTx + txHash).catch(() => {})}
        className={cn(secondaryBtn, "mt-5 w-full")}
      >
        <ExternalLink size={13} />
        {t(`${explorerName}에서 보기`, `View on ${explorerName}`)}
      </button>
      <button type="button" onClick={onSent} className={cn(primaryBtn, "mt-2")}>
        {t("확인", "Done")}
      </button>
    </div>
  );
}

export function SendUnknownView({ amount, token, txHash, explorerName, explorerTx, onSent }: ResultProps) {
  return (
    <div className="mt-6 flex flex-col items-center py-4">
      <AlertTriangle size={30} strokeWidth={1.75} className="text-amber-600 dark:text-amber-500" />
      <p className="mt-4 text-[15px] tracking-tight">
        {t("보냈는지 아직 몰라요", "Not sure it went out yet")}
      </p>
      <p className="mt-1 text-[13px] text-[var(--color-ink-500)] num">
        {fmtAmount(amount, 6)} {token}
      </p>
      <p className="mt-4 text-center text-[12px] leading-relaxed text-[var(--color-ink-500)]">
        {t(
          "나갔을 수 있어요. 다시 보내기 전에 내역이나 익스플로러에서 먼저 확인하세요.",
          "It may have gone through. Check History or the explorer before sending again.",
        )}
      </p>
      <p className="mt-2 font-mono text-[11px] text-[var(--color-ink-300)] break-all text-center">
        {txHash}
      </p>

      <button
        type="button"
        onClick={() => openUrl(explorerTx + txHash).catch(() => {})}
        className={cn(secondaryBtn, "mt-5 w-full")}
      >
        <ExternalLink size={13} />
        {t(`${explorerName}에서 보기`, `View on ${explorerName}`)}
      </button>
      <button type="button" onClick={onSent} className={cn(primaryBtn, "mt-2")}>
        {t("확인", "Done")}
      </button>
    </div>
  );
}
