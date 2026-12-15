// 결제 승인 팝업 (AI 에이전트 → 사람 승인) — 모든 하위 화면 위에 오버레이로 뜬다.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import {
  AlertTriangle,
  ArrowUpRight,
  Bot,
  FileSignature,
  Fingerprint,
  Globe,
  Loader2,
  Lock,
  ShieldAlert,
  ShieldCheck,
  Wallet,
} from "lucide-react";
import { cn } from "@/lib/cn";
import { isLegacyArcChain, useChain } from "@/lib/chain";
import { accountName, fmtAmount, fmtCountdown, fmtExact, secsLeft, shortenAddress } from "@/lib/format";
import type { Account, AgentTrust, Balances, PaymentRequest } from "@/lib/types";
import { modalCard, modalOverlay, primaryBtn, secondaryBtn, PwInput } from "@/components/ui";
import { t } from "@/lib/i18n";

// 십진 문자열을 토큰 decimals 기준 BigInt base unit 으로 변환(부동소수 정밀도 손실 방지).
function toBaseUnits(decimal: string, decimals: number): bigint | null {
  const s = decimal.trim();
  if (!/^\d+(\.\d+)?$/.test(s)) return null;
  const [whole, frac = ""] = s.split(".");
  const fracPadded = (frac + "0".repeat(decimals)).slice(0, decimals);
  try {
    return BigInt(whole + fracPadded);
  } catch {
    return null;
  }
}

export function PaymentApprovalModal({
  request,
  locked,
  balances,
  accounts,
  onResolved,
}: {
  request: PaymentRequest;
  locked: boolean;
  balances: Balances | null;
  accounts: Account[];
  onResolved: () => void;
}) {
  const chain = useChain();
  const fromAccount = request.from
    ? accounts.find((a) => a.address.toLowerCase() === request.from!.toLowerCase()) ?? null
    : null;
  const multiAccount = accounts.length > 1;
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [remaining, setRemaining] = useState(() => secsLeft(request.created));
  const [trusted, setTrusted] = useState<boolean | null>(null);

  const isX402 = request.kind === "x402";
  const kindOk = !request.kind || request.kind === "transfer" || request.kind === "x402";
  const reqChainId = request.chain_id && request.chain_id !== 0 ? request.chain_id : null;
  const chainMismatch = reqChainId !== null && reqChainId !== chain.id;
  const legacyArcReq = isLegacyArcChain(reqChainId ?? undefined);
  const tokenOk =
    kindOk && (isX402 ? request.token === "USDC" : request.token === "USDC" || request.token === "ETH");

  useEffect(() => {
    const h = setInterval(() => setRemaining(secsLeft(request.created)), 1000);
    return () => clearInterval(h);
  }, [request.created]);

  useEffect(() => {
    if (chainMismatch) {
      setTrusted(null);
      return;
    }
    let alive = true;
    invoke<boolean>("is_trusted_addr", { to: request.to })
      .then((v) => {
        if (alive) setTrusted(v);
      })
      .catch(() => {
        if (alive) setTrusted(null);
      });
    return () => {
      alive = false;
    };
  }, [request.to, chain.id, chainMismatch]);

  const [repeatSecs, setRepeatSecs] = useState<number | null>(null);
  useEffect(() => {
    if (chainMismatch) {
      setRepeatSecs(null);
      return;
    }
    let alive = true;
    invoke<number | null>("recent_same_payment_secs", {
      token: request.token,
      to: request.to,
      amount: request.amount,
    })
      .then((v) => {
        if (alive) setRepeatSecs(v);
      })
      .catch(() => {
        if (alive) setRepeatSecs(null);
      });
    return () => {
      alive = false;
    };
  }, [request.token, request.to, request.amount, chain.id, chainMismatch]);

  // 사전 잔액 UX 가드(보안 경계는 백엔드 한도·잠금 및 온체인 revert).
  const haveStr = request.token === "ETH" ? balances?.eth : balances?.usdc;
  const decimals = request.token === "ETH" ? 18 : 6;
  const needUnits = toBaseUnits(request.amount, decimals);
  const haveUnits = haveStr != null ? toBaseUnits(haveStr, decimals) : null;
  const insufficient =
    kindOk && !chainMismatch && needUnits != null && haveUnits != null && needUnits > haveUnits;
  const canApprove = Boolean(pw) && !busy && tokenOk && !chainMismatch && !locked && !insufficient;

  async function approve() {
    setBusy(true);
    setError(null);
    try {
      await invoke("approve_payment", { id: request.id, password: pw });
      setPw("");
      onResolved();
    } catch (e) {
      setError(String(e));
      setPw("");
      setBusy(false);
    }
  }

  async function reject() {
    setBusy(true);
    try {
      await invoke("reject_payment", {
        id: request.id,
        reason: t("사용자가 거부함", "Rejected by the user"),
      });
    } catch {
      /* 무시 */
    }
    onResolved();
  }

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      className={modalOverlay}
    >
      <motion.section
        initial={{ scale: 0.9, opacity: 0, y: 12 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.95, opacity: 0 }}
        transition={{ type: "spring", stiffness: 340, damping: 24 }}
        className={cn(modalCard, "px-8 py-7")}
      >
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[11px] tracking-[0.04em] text-[var(--color-accent)]">
            <Bot size={13} />
            {isX402
              ? t("AI x402 결제 요청", "AI x402 payment request")
              : t("AI 결제 요청", "AI payment request")}
          </span>
          <span className="num text-[11px] text-[var(--color-ink-300)]">{fmtCountdown(remaining)}</span>
        </div>

        <div
          className={cn(
            "mt-2 inline-flex items-center gap-1 text-[11px]",
            chainMismatch
              ? "text-red-600 dark:text-red-500"
              : chain.testnet
                ? "text-[var(--color-ink-300)]"
                : "text-amber-600 dark:text-amber-500",
          )}
        >
          <Globe size={11} />
          {chainMismatch
            ? legacyArcReq
              ? t(`Arc (지원 종료 · 체인 ${reqChainId})`, `Arc (unsupported · chain ${reqChainId})`)
              : t(`다른 네트워크 (체인 ${reqChainId})`, `Other network (chain ${reqChainId})`)
            : (
              <>
                {chain.name}
                {!chain.testnet && t(" · 실제 자금", " · real funds")}
              </>
            )}
        </div>
        {request.from && (multiAccount || !fromAccount) && (
          <p className="mt-1 flex items-center gap-1 text-[11px] text-[var(--color-ink-300)]">
            <Wallet size={11} />
            {fromAccount
              ? t(`${accountName(fromAccount)}에서 나가요`, `From ${accountName(fromAccount)}`)
              : t(`알 수 없는 계정 ${shortenAddress(request.from)}`, `Unknown account ${shortenAddress(request.from)}`)}
          </p>
        )}

        {request.memo ? (
          <p className="mt-4 text-[13px] leading-relaxed text-[var(--color-ink-700)] dark:text-[#B5AFA2]">
            {request.memo}
          </p>
        ) : (
          <p className="mt-4 text-[13px] text-[var(--color-ink-300)]">
            {t("결제 사유가 제공되지 않았어요.", "No reason was given for this payment.")}
          </p>
        )}

        {isX402 && request.resource && (
          <p className="mt-2 flex items-center gap-1.5 text-[11px] font-mono text-[var(--color-ink-500)] break-all">
            <Globe size={12} className="shrink-0" />
            {request.resource}
          </p>
        )}

        <div className="mt-4 flex flex-col items-center py-2">
          <div className="flex items-baseline gap-1.5">
            <span className={`balance leading-none num ${fmtExact(request.amount).length > 10 ? "text-[24px] break-all" : "text-[40px]"}`}>{fmtExact(request.amount)}</span>
            <span className="text-[14px] text-[var(--color-ink-500)]">{request.token}</span>
          </div>
          <p className="mt-2.5 flex items-center gap-1.5 text-[12px] font-mono text-[var(--color-ink-500)]">
            <ArrowUpRight size={12} />
            {shortenAddress(request.to)}
          </p>
          {trusted === true && (
            <p className="mt-1.5 flex items-center gap-1.5 text-[11px] text-[var(--color-ink-300)]">
              <ShieldCheck size={11} />
              {t("이전에 승인한 주소", "You've approved this address before")}
            </p>
          )}
          {trusted === false && (
            <p className="mt-1.5 flex items-center gap-1.5 text-[11px] text-amber-600 dark:text-amber-500">
              <AlertTriangle size={11} />
              {t("처음 보는 주소예요", "You haven't sent here before")}
            </p>
          )}
          {repeatSecs != null && (
            <p className="mt-1.5 flex items-center gap-1.5 text-[11px] text-amber-600 dark:text-amber-500">
              <AlertTriangle size={11} />
              {t(
                `${Math.max(1, Math.round(repeatSecs / 60))}분 전에도 같은 곳에 같은 금액 결제가 있었어요`,
                `A payment of the same amount to this address was made ${Math.max(1, Math.round(repeatSecs / 60))} min ago`,
              )}
            </p>
          )}
          {request.agent && <AgentTrustLines agent={request.agent} />}
          {isX402 && (
            <p className="mt-1.5 flex items-center gap-1.5 text-[11px] text-[var(--color-ink-300)]">
              <FileSignature size={11} />
              {t(
                "오프체인 서명 · 가스 없음 (정산은 페이실리테이터)",
                "Off-chain signature · no gas (the facilitator settles it)",
              )}
            </p>
          )}
        </div>

        {locked && (
          <p className="mt-1 flex items-center gap-1.5 text-[11px] text-red-600 dark:text-red-500">
            <ShieldAlert size={12} />
            {t(
              "긴급 잠금 중 — 승인해도 차단돼요. 먼저 잠금을 해제하세요.",
              "Emergency lock is on — approving won't send. Turn the lock off first.",
            )}
          </p>
        )}
        {chainMismatch && (
          <p className="mt-1 text-[11px] leading-snug text-red-500">
            {legacyArcReq
              ? t(
                  "지원이 종료된 Arc 네트워크 요청이에요. AI 앱(MCP)을 다시 시작하고, 설정에서 Base 네트워크를 골라 저장하세요.",
                  "This request targets Arc, which is no longer supported. Restart your AI app (MCP) and save a Base network in Settings.",
                )
              : t(
                  `현재 네트워크(${chain.name})와 다른 체인(${reqChainId})의 요청이에요. 거부한 뒤 다시 시도하세요.`,
                  `This request is for another chain (${reqChainId}), not ${chain.name}. Reject it and try again.`,
                )}
          </p>
        )}
        {!kindOk && (
          <p className="mt-1 text-[11px] text-red-500">
            {t(`지원하지 않는 결제 방식: ${request.kind}`, `Unsupported payment kind: ${request.kind}`)}
          </p>
        )}
        {kindOk && !tokenOk && (
          <p className="mt-1 text-[11px] text-red-500">
            {t(`알 수 없는 토큰: ${request.token}`, `Unknown token: ${request.token}`)}
          </p>
        )}
        {insufficient && (
          <p className="mt-1 flex items-center gap-1.5 text-[11px] text-red-600 dark:text-red-500">
            <AlertTriangle size={12} className="shrink-0" />
            {t(
              `${request.token} 잔액이 부족해요 · 보유 ${fmtAmount(haveStr ?? "0", 6)} / 필요 ${fmtAmount(request.amount, 6)}`,
              `Not enough ${request.token} · you have ${fmtAmount(haveStr ?? "0", 6)}, this needs ${fmtAmount(request.amount, 6)}`,
            )}
            {isX402 && t(" (정산 시 실패)", " (settlement would fail)")}
          </p>
        )}

        <div className="mt-5">
          <PwInput
            value={pw}
            onChange={setPw}
            placeholder={
              isX402
                ? t("비밀번호로 서명 승인", "Password to approve the signature")
                : t("비밀번호로 승인", "Password to approve")
            }
            autoFocus
            onEnter={() => canApprove && approve()}
          />
        </div>

        {error && <p className="mt-3 text-[12px] text-red-500 font-mono break-all">{error}</p>}

        <div className="mt-5 grid grid-cols-[1fr_1.8fr] gap-2">
          <button type="button" onClick={reject} disabled={busy} className={cn(secondaryBtn, "w-full")}>
            {t("거부", "Reject")}
          </button>
          <button
            type="button"
            onClick={approve}
            disabled={!canApprove}
            className={primaryBtn}
          >
            {busy ? (
              <Loader2 size={15} className="animate-spin" />
            ) : isX402 ? (
              <FileSignature size={15} />
            ) : (
              <Lock size={15} />
            )}
            {isX402 ? t("승인하고 서명", "Approve and sign") : t("승인하고 보내기", "Approve and send")}
          </button>
        </div>
      </motion.section>
    </motion.div>
  );
}

/** ERC-8004 등록은 무허가이므로 "검증됨"을 표기하지 않고 불일치만 경고로 강조한다. */
function comparison(agent: AgentTrust): { warn: boolean; text: string } {
  const w = agent.wallet_check;
  const d = agent.domain_check;

  if (w === "differs" && d === "differs")
    return {
      warn: true,
      text: t(
        "받는 주소·기재 도메인이 모두 온체인 기록과 달라요",
        "Both the address and the listed domain differ from the record",
      ),
    };
  if (w === "differs")
    return {
      warn: true,
      text: t(
        "받는 주소가 온체인 등록 지갑과 달라요",
        "The address differs from the registered wallet",
      ),
    };
  if (d === "differs")
    return {
      warn: true,
      text: t(
        `기재 도메인이 실제 요청 주소(${agent.resource_domain})와 달라요`,
        `The listed domain differs from the address actually being paid (${agent.resource_domain})`,
      ),
    };

  if (w === "match" && d === "match")
    return { warn: false, text: t("주소·도메인 일치", "address and domain match") };
  if (w === "match") return { warn: false, text: t("주소 일치", "address matches") };
  if (w === "unset" && d === "match")
    return {
      warn: false,
      text: t("도메인 일치 · 등록 지갑 없음", "domain matches · no wallet on record"),
    };
  if (w === "unset") return { warn: false, text: t("등록 지갑 없음", "no wallet on record") };
  if (d === "match") return { warn: false, text: t("도메인 일치", "domain matches") };
  return { warn: false, text: t("대조할 값 없음", "nothing to compare") };
}

/** ERC-8004 대조 표시. 사칭·시빌 위험 때문에 자기신고 이름과 피드백 건수는 노출하지 않는다. */
function AgentTrustLines({ agent }: { agent: AgentTrust }) {
  const gray = "mt-1.5 flex items-center gap-1.5 text-[11px] text-[var(--color-ink-300)]";
  const amber = "mt-1.5 flex items-center gap-1.5 text-[11px] text-amber-600 dark:text-amber-500";

  if (!agent.registered) {
    return (
      <p className={amber}>
        <AlertTriangle size={11} className="shrink-0" />
        {t(
          `온체인에 없는 에이전트 번호예요 · #${agent.agent_id}`,
          `No agent #${agent.agent_id} exists on-chain`,
        )}
      </p>
    );
  }

  const cmp = comparison(agent);
  // 실제 URL 대조가 일어난 경우에만 기재 도메인을 표시한다(직접 송금 시 임의 도메인 사칭 방지).
  const domainCompared = agent.domain_check === "match" || agent.domain_check === "differs";
  return (
    <>
      <p className={cn(gray, "max-w-full break-all text-center")}>
        <Fingerprint size={11} className="shrink-0" />
        <span>
          {t("온체인 기재", "On-chain record")} · #{agent.agent_id}
          {domainCompared && agent.uri_domain && ` · ${agent.uri_domain}`}
          {!cmp.warn && ` · ${cmp.text}`}
        </span>
      </p>
      {cmp.warn && (
        <p className={amber}>
          <AlertTriangle size={11} className="shrink-0" />
          {cmp.text}
        </p>
      )}
    </>
  );
}
