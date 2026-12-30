// 스위스 그리드 거래 내역 목록 — 시각·상대·금액·상태 전 열 좌측 축 정렬, 균등 거터, tabular-nums, 행 클릭 인라인 상세 펼침.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { ArrowDownLeft, ArrowUpRight, Check, Copy, ExternalLink, Link2 } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { agentName } from "@/lib/agents";
import { cn } from "@/lib/cn";
import { explorerAddrUrl, useChain } from "@/lib/chain";
import {
  fmtHistoryWhen,
  historyAmountText,
  historyCounterparty,
  historyCounterpartyAddress,
  historyEntryStatusInfo,
  historySettledTx,
  historyTxHash,
  isConfirmedIncomingEntry,
  isIncomingHistoryEntry,
  isVaultAdminAction,
} from "@/lib/historyFormat";
import { historyEntryKey } from "@/lib/historyGroups";
import { locale, t } from "@/lib/i18n";
import type { HistoryEntry } from "@/lib/types";
import { useCopy } from "@/lib/useCopy";
import { useWidth } from "@/lib/win";
import { Addr, FactRow, Tag } from "@/components/win";

function receiptSha256(entry: HistoryEntry): string | null {
  if (!entry.receipt?.message) return null;
  try {
    const sha = (JSON.parse(entry.receipt.message) as { sha256?: unknown }).sha256;
    return typeof sha === "string" && /^[0-9a-f]{64}$/.test(sha) ? sha : null;
  } catch {
    return null;
  }
}

function fmtFullTime(ts: number): string {
  return new Date(ts * 1000).toLocaleString(locale(), {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

/** 행 아래로 펼쳐지는 인라인 상세(트랜잭션 해시 · 상대 · 프로젝트 · AI · 영수증 · 검증 링크). */
function HistoryDetailPanel({ entry }: { entry: HistoryEntry }) {
  const chain = useChain();
  const tx = historyTxHash(entry);
  const verifyTx = historySettledTx(entry);
  const sha = receiptSha256(entry);
  const [copiedSha, copySha] = useCopy();
  const [copiedLink, copyLink] = useCopy();
  const [verifyErr, setVerifyErr] = useState<string | null>(null);
  const showReason = (entry.status === "blocked" || entry.status === "failed") && Boolean(entry.detail);
  const showVerify = Boolean(verifyTx && (entry.agent || entry.project || sha || entry.mandate));

  const counterpartyAddr = historyCounterpartyAddress(entry);

  async function fetchVerifyLink(): Promise<string | null> {
    if (!verifyTx) return null;
    setVerifyErr(null);
    try {
      return await invoke<string>("get_verify_link", { tx: verifyTx, entryId: entry.id ?? null });
    } catch (e) {
      setVerifyErr(String(e));
      return null;
    }
  }

  return (
    <div className="px-3 pb-3 pt-1" aria-label={t("거래 상세", "Transaction details")}>
      {showReason && (
        <p className="mb-2.5 rounded-[10px] bg-danger-tint px-3.5 py-2.5 text-sm leading-relaxed text-danger break-words">
          {entry.detail}
        </p>
      )}
      <dl className="rounded-[12px] bg-surface px-4 py-2.5 grid grid-cols-1 min-[580px]:grid-cols-2 gap-x-6">
        <FactRow name={t("시각", "Time")}>
          <span className="num text-sm text-ink-900">{fmtFullTime(entry.ts)}</span>
        </FactRow>

        <FactRow name={isIncomingHistoryEntry(entry) ? t("보낸 주소", "From") : t("받는 주소", "Recipient")}>
          {counterpartyAddr ? (
            <Addr value={counterpartyAddr} explorer={explorerAddrUrl(chain, counterpartyAddr)} />
          ) : (
            <span className="text-sm text-ink-500">{t("컨트랙트 내부 전송", "Contract internal transfer")}</span>
          )}
        </FactRow>

        {entry.origin && (
          <FactRow name={t("판매자 도메인", "Seller origin")}>
            <span className="font-mono text-sm text-ink-700 break-all select-text">{entry.origin}</span>
          </FactRow>
        )}

        {tx && (
          <FactRow name={t("트랜잭션 해시", "Transaction hash")}>
            <Addr value={tx} explorer={chain.explorerTx + tx} />
          </FactRow>
        )}

        {entry.project && (
          <FactRow name={t("프로젝트", "Project")}>
            <span className="text-sm text-ink-900 break-words">{entry.project}</span>
          </FactRow>
        )}

        {entry.agent && (
          <FactRow name={t("AI 에이전트", "AI agent")}>
            <span className="text-sm text-ink-900">{agentName(entry.agent)}</span>
          </FactRow>
        )}

        {entry.status === "settled" && (
          <FactRow name={t("온체인 확인", "On-chain check")}>
            <span className="text-sm text-ink-700">
              {entry.checked
                ? t("체인에서 정산 확인됨", "Confirmed on-chain")
                : t("판매자 보고됨 · 체인 확인 대기", "Reported by seller · awaiting chain check")}
            </span>
          </FactRow>
        )}

        {sha && (
          <FactRow name={t("조달 영수증 (SHA-256)", "Receipt (SHA-256)")}>
            <button
              type="button"
              onClick={() => copySha(sha)}
              className="inline-flex items-center gap-1.5 font-mono text-sm text-ink-700 hover:text-ok transition-colors"
            >
              <span>{sha.slice(0, 16)}…</span>
              {copiedSha ? <Check size={12} className="text-ok" /> : <Copy size={12} />}
            </button>
          </FactRow>
        )}

        {showVerify && (
          <FactRow name={t("무서버 검증 링크", "Verification link")}>
            <div className="flex flex-wrap items-center gap-3 text-sm">
              <button
                type="button"
                onClick={() => void fetchVerifyLink().then((u) => { if (u) copyLink(u); })}
                className="inline-flex items-center gap-1 text-ink-700 hover:text-ok transition-colors"
              >
                {copiedLink ? <Check size={12} className="text-ok" /> : <Link2 size={12} />}
                {copiedLink ? t("복사됨", "Copied") : t("링크 복사", "Copy link")}
              </button>
              <button
                type="button"
                onClick={() => void fetchVerifyLink().then((u) => { if (u) openUrl(u).catch(() => {}); })}
                className="inline-flex items-center gap-1 text-ink-700 hover:text-ok transition-colors"
              >
                {t("열기", "Open")}
                <ExternalLink size={12} />
              </button>
            </div>
            {verifyErr && <p className="mt-1 text-sm text-danger break-words">{verifyErr}</p>}
          </FactRow>
        )}
      </dl>
    </div>
  );
}

/**
 * 스위스 그리드 거래 내역 목록(큰 창 거래 내역 · AI 상세 최근 결제 공용).
 * 4열(시각 · 상대 · 금액 · 상태)을 모두 좌측 수직 축에 맞춰 정렬한다.
 */
export function HistoryList({
  entries,
  hideCounterparty,
}: {
  entries: HistoryEntry[];
  /** AI 최근 결제처럼 좁은 영역에서도 유연하게 4열/2행 전환한다. */
  hideCounterparty?: boolean;
}) {
  const [listRef, listW] = useWidth<HTMLDivElement>();
  const wide = listW >= 560;
  const reducedMotion = useReducedMotion();
  const { nameOf } = useAddressBook();
  const [openKey, setOpenKey] = useState<string | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const el = e.target as HTMLElement | null;
      if (el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT")) return;
      if (document.querySelector('[role="dialog"],[role="alertdialog"],[aria-modal="true"]')) return;
      setOpenKey(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const gridCols = hideCounterparty
    ? "grid-cols-[minmax(8.5rem,10rem)_minmax(8rem,1fr)_minmax(7.5rem,1fr)]"
    : "grid-cols-[minmax(8.25rem,9.5rem)_minmax(0,1.4fr)_minmax(7.25rem,9.25rem)_minmax(7rem,9.5rem)]";

  return (
    <div ref={listRef} className="min-w-0">
      {wide && (
        <div
          aria-hidden
          className={cn("grid gap-x-5 -mx-3 px-3 pb-2.5 text-sm text-ink-500 text-left", gridCols)}
        >
          <span>{t("시각", "When")}</span>
          {!hideCounterparty && <span>{t("상대", "Counterparty")}</span>}
          <span>{t("금액", "Amount")}</span>
          <span>{t("상태", "Status")}</span>
        </div>
      )}

      <ul className="flex flex-col gap-0.5 -mx-3">
        {entries.map((entry, idx) => {
          const key = historyEntryKey(entry, idx);
          const expanded = openKey === key;
          const info = historyEntryStatusInfo(entry);
          const received = isIncomingHistoryEntry(entry);
          const plusSign = isConfirmedIncomingEntry(entry);
          const adminVault = isVaultAdminAction(entry);
          const counterpartyAddr = historyCounterpartyAddress(entry);
          const { label: counterparty, mono: isMonoAddr } = historyCounterparty(entry, nameOf);

          return (
            <li key={key}>
              <button
                type="button"
                onClick={() => setOpenKey(expanded ? null : key)}
                aria-expanded={expanded}
                className={cn(
                  "w-full text-left rounded-[10px] px-3 py-3 transition-colors duration-[var(--duration-fast)]",
                  expanded ? "bg-surface" : "hover:bg-surface",
                )}
              >
                {wide ? (
                  <div className={cn("grid gap-x-5 items-baseline text-left", gridCols)}>
                    <span className="num text-sm text-ink-500 whitespace-nowrap">
                      {fmtHistoryWhen(entry.ts)}
                    </span>
                    {!hideCounterparty && (
                      <span className="min-w-0 flex items-center gap-1.5">
                        <span className="shrink-0 text-ink-300" aria-hidden>
                          {received ? <ArrowDownLeft size={13} /> : <ArrowUpRight size={13} />}
                        </span>
                        <span
                          className={cn(
                            "truncate text-md text-ink-900",
                            isMonoAddr && "font-mono text-sm text-ink-700",
                          )}
                          title={entry.origin || counterpartyAddr || undefined}
                        >
                          {counterparty}
                        </span>
                      </span>
                    )}
                    <span
                      className={cn(
                        "num text-md font-medium truncate",
                        info.struck
                          ? "line-through text-ink-300"
                          : info.tone === "bad"
                            ? "text-danger"
                            : "text-ink-900",
                      )}
                    >
                      {adminVault ? (
                        <span className="text-sm font-normal text-ink-500">—</span>
                      ) : (
                        <>
                          {plusSign ? "+" : ""}
                          {historyAmountText(entry)}{" "}
                          <span className="text-sm font-normal text-ink-500">{entry.token}</span>
                        </>
                      )}
                    </span>
                    <span className="min-w-0 truncate">
                      <Tag tone={info.tone}>{info.label}</Tag>
                    </span>
                  </div>
                ) : (
                  <div className="space-y-1">
                    <div className="flex items-baseline justify-between gap-3">
                      <span
                        className={cn(
                          "min-w-0 truncate text-md font-medium text-ink-900",
                          isMonoAddr && "font-mono text-sm text-ink-700",
                        )}
                      >
                        {counterparty}
                      </span>
                      <span
                        className={cn(
                          "num shrink-0 text-md font-medium",
                          info.struck
                            ? "line-through text-ink-300"
                            : info.tone === "bad"
                              ? "text-danger"
                              : "text-ink-900",
                        )}
                      >
                        {adminVault ? (
                          <span className="text-sm font-normal text-ink-500">—</span>
                        ) : (
                          <>
                            {plusSign ? "+" : ""}
                            {historyAmountText(entry)}{" "}
                            <span className="text-sm font-normal text-ink-500">{entry.token}</span>
                          </>
                        )}
                      </span>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                      <span className="num text-sm text-ink-500">{fmtHistoryWhen(entry.ts)}</span>
                      <Tag tone={info.tone}>{info.label}</Tag>
                    </div>
                  </div>
                )}
              </button>

              <AnimatePresence initial={false}>
                {expanded && (
                  <motion.div
                    key="detail"
                    initial={reducedMotion ? false : { height: 0, opacity: 0 }}
                    animate={{ height: "auto", opacity: 1 }}
                    exit={reducedMotion ? { opacity: 0 } : { height: 0, opacity: 0 }}
                    transition={reducedMotion ? { duration: 0 } : { duration: 0.16, ease: [0.4, 0, 0.2, 1] }}
                    className="overflow-hidden"
                  >
                    <HistoryDetailPanel entry={entry} />
                  </motion.div>
                )}
              </AnimatePresence>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
