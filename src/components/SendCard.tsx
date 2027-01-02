// 보내기 카드 — 입력 → 비번 승인 → 전송 → 결과.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion, useIsPresent } from "framer-motion";
import { ArrowLeft, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { useSimilarAddress } from "@/lib/useSimilarAddress";
import { isSealBlocked } from "@/lib/seal";
import { SendForm } from "./send/SendForm";
import { SendConfirm } from "./send/SendConfirm";
import { BUILTIN_ASSETS, tokenRemoved, type SendAsset } from "@/lib/sendAsset";
import type { Settings, SpendView, TokenBalance } from "@/lib/types";
import { cardBase, enter, CloseButton } from "@/components/ui";
import { SendDoneView, SendUnknownView } from "@/components/send/SendResultViews";
import { holdLangReload, t } from "@/lib/i18n";

type SendStep = "form" | "confirm" | "sending" | "done" | "unknown";

/** 송금 오류 페이로드(unknownHash 가 있으면 체인에 제출되었을 수 있음). */
type SendFail = { msg: string; unknownHash: string | null };

function asSendFail(e: unknown): SendFail {
  if (e && typeof e === "object" && "msg" in e) {
    const f = e as Partial<SendFail>;
    return { msg: String(f.msg), unknownHash: typeof f.unknownHash === "string" ? f.unknownHash : null };
  }
  return { msg: String(e), unknownHash: null };
}

export function SendCard({
  usdcBalance,
  ethBalance,
  tokens,
  settings,
  spend,
  account, address, locked, onSealBlocked,
  onBusy,
  onClose,
  onSent,
  prefill,
}: {
  usdcBalance: string | undefined;
  ethBalance: string | undefined;
  tokens: TokenBalance[] | undefined;
  settings: Settings | null;
  spend: SpendView | null;
  account: number;
  address: string;
  locked: boolean;
  onSealBlocked: () => void;
  onBusy: (busy: boolean) => void;
  onClose: () => void;
  onSent: () => void;
  /** 명령 바에서 채워 온 값. 검증·확인·비밀번호 단계는 그대로 거친다. */
  prefill?: { token: "USDC" | "ETH"; to: string; amount: string } | null;
}) {
  const chain = useChain();
  // 카드가 열린 시점의 체인·계정을 고정해 다른 창 전환 시 엉뚱한 체인으로 송금되는 것을 방지한다.
  const seen = useRef({ chainId: chain.id, account, address, chain });
  const present = useIsPresent();
  const changed = chain.id !== seen.current.chainId || account !== seen.current.account || address !== seen.current.address;
  const busyRef = useRef(false);
  const [step, setStep] = useState<SendStep>("form");
  // 확인·전송·결과 단계에서는 다른 창의 언어 변경으로 창이 리로드되지 않게 보류한다.
  useEffect(() => (step === "form" ? undefined : holdLangReload()), [step]);
  // 불명 결과도 사용자가 닫을 때까지 유지해 해시와 중복 송금 방지 안내가 사라지지 않게 한다.
  const busy = step === "sending" || step === "done" || step === "unknown";
  useEffect(() => {
    onBusy(busy);
  }, [busy, onBusy]);
  useEffect(() => () => onBusy(false), [onBusy]);
  useEffect(() => {
    if (busy) return;
    if (changed || locked) onClose();
  }, [changed, locked, busy, onClose]);
  const [asset, setAsset] = useState<SendAsset>(BUILTIN_ASSETS[prefill?.token ?? "USDC"]);
  const token = asset.symbol;
  const removed = tokenRemoved(asset, tokens);
  const [to, setTo] = useState(prefill?.to ?? "");
  const [amount, setAmount] = useState(prefill?.amount ?? "");
  const [error, setError] = useState<string | null>(null);
  const [txHash, setTxHash] = useState<string | null>(null);
  const [confirmSeq, setConfirmSeq] = useState(0);
  const similar = useSimilarAddress(to, chain.id, account, JSON.stringify([asset.address ?? token, address]));
  const intent = { token, tokenAddress: asset.address, to: to.trim(), amount: amount.trim(), chainId: chain.id, account };
  useEffect(() => {
    if (similar.error && isSealBlocked(similar.error)) onSealBlocked();
  }, [similar.error, onSealBlocked]);

  // 확인하는 동안 홈에서 지운 토큰은 승인받지 않고 선택 단계로 돌려보낸다.
  useEffect(() => {
    if (step === "confirm" && removed) {
      setStep("form");
      setError(null);
      similar.setAddrConfirmed(false);
    }
  }, [step, removed, similar]);

  async function send(password: string, reviewId: string, maxFeeWei: string) {
    if (!present || busyRef.current || locked || changed || removed || step !== "confirm" ||
      !reviewId || !maxFeeWei || !similar.similarCheck?.review_id ||
      (similar.needsAddrConfirm && !similar.addrConfirmed)) return;
    busyRef.current = true;
    onBusy(true);
    setStep("sending");
    setError(null);
    try {
      const { token, tokenAddress, ...target } = intent;
      const args = { ...target, password, maxFeeWei, reviewId, addressConfirmed: similar.addrConfirmed };
      const hash = tokenAddress !== null
        ? await invoke<string>("send_erc20", { ...args, tokenAddress })
        : await invoke<string>(token === "USDC" ? "send_usdc" : "send_eth", args);
      setTxHash(hash);
      setStep("done");
    } catch (e) {
      const f = asSendFail(e);
      if (f.unknownHash) {
        setTxHash(f.unknownHash);
        setStep("unknown");
        return;
      }
      busyRef.current = false;
      similar.setAddrConfirmed(false);
      if (isSealBlocked(f.msg)) {
        onSealBlocked();
        setStep("form");
        onClose();
        return;
      }
      if (f.msg.includes("REVIEW_CHANGED") || f.msg.includes("FEE_EXCEEDED") || f.msg.includes("ADDRESS_CONFIRMATION_REQUIRED")) {
        similar.refresh();
        setError(t("송금 정보나 수수료가 바뀌었습니다. 새 미리보기를 확인하십시오.",
          "Transfer details or fees changed. Review the new preview."));
      } else if (f.msg.includes("SIMULATION_BLOCKED")) {
        setError(t("최종 거래 검사를 통과하지 못했습니다. 새 미리보기를 확인하십시오.",
          "The final transaction check failed. Review the new preview."));
      } else setError(f.msg);
      // 확인 화면을 다시 열 때 이전 비밀번호와 미리보기를 재사용하지 않는다.
      setConfirmSeq((n) => n + 1);
      setStep("confirm");
    }
  }

  if (!busy && (!present || locked || changed)) return null;

  return (
    <motion.section {...enter} className={cn(cardBase, "relative px-7 py-7 win:px-9 win:py-9")}>
      {!busy && <CloseButton onClose={onClose} />}

      <div className="flex items-center gap-2">
        {step === "confirm" && (
          <button
            type="button"
            onClick={() => {
              setStep("form");
              setError(null);
              similar.setAddrConfirmed(false);
            }}
            className="text-ink-500 hover:text-ink-900 transition-colors"
            aria-label={t("뒤로", "Back")}
          >
            <ArrowLeft size={16} />
          </button>
        )}
        <p className="text-sm font-medium text-ink-500">
          {step === "form" && t(`${token} 보내기`, `Send ${token}`)}
          {step === "confirm" && t("비밀번호로 승인", "Approve with password")}
          {step === "sending" && t("보내는 중", "Sending")}
          {step === "done" && t("보냄", "Sent")}
          {step === "unknown" && t("확인 필요", "Unconfirmed")}
        </p>
      </div>

      {step === "form" && (
        <SendForm {...{ usdcBalance, ethBalance, tokens, settings, spend, asset, setAsset, to, setTo, amount, setAmount, similar }}
          prefilled={Boolean(prefill)} onNext={() => setStep("confirm")} />
      )}

      {step === "confirm" && (
        <SendConfirm key={JSON.stringify([intent, address, confirmSeq])}
          {...{ intent, similar, error, onSealBlocked }} onSend={send} />
      )}

      {step === "sending" && (
        <div className="mt-8 flex flex-col items-center py-8">
          <Loader2 size={28} className="animate-spin text-ok" />
          <p className="mt-4 text-md text-ink-500">
            {t("서명하고 전송하는 중…", "Signing and sending…")}
          </p>
        </div>
      )}

      {step === "done" && txHash && (
        <SendDoneView
          amount={amount}
          token={token}
          txHash={txHash}
          explorerName={seen.current.chain.explorerName}
          explorerTx={seen.current.chain.explorerTx}
          onSent={onSent}
        />
      )}

      {step === "unknown" && txHash && (
        <SendUnknownView
          amount={amount}
          token={token}
          txHash={txHash}
          explorerName={seen.current.chain.explorerName}
          explorerTx={seen.current.chain.explorerTx}
          onSent={onSent}
        />
      )}
    </motion.section>
  );
}
