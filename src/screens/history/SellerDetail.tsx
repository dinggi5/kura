// 로컬 거래 내역 기반 거래 판매자 상세 화면 — 누적 건수·금액·허용 상태 요약 및 해당 판매자 결제 내역.

import { openUrl } from "@tauri-apps/plugin-opener";
import { AlertTriangle, ExternalLink } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import { explorerAddrUrl, useChain } from "@/lib/chain";
import { shortenAddress } from "@/lib/format";
import { fmtHistoryWhen, historyStatusInfo, historyTxHash } from "@/lib/historyFormat";
import { t } from "@/lib/i18n";
import { fmtSellerPaid, type SellerSummary } from "@/lib/services";
import { Addr, Eyebrow, PageTitle, Tag } from "@/components/win";
import { HistoryAmount, TokenContract } from "@/components/HistoryAmount";
import { EntryMeta } from "@/screens/history/HistoryExtras";
import { NoMatch } from "@/screens/history/HistoryRecords";

export function SellerDetail({
  seller,
  allowedPayTos,
  periodOn,
  partial,
  onMore,
}: {
  seller: SellerSummary;
  allowedPayTos: string[];
  /** 기간 조건이 걸려 건수·금액이 누적값이 아닌지 여부. */
  periodOn: boolean;
  partial?: number;
  onMore?: () => void;
}) {
  const chain = useChain();
  const { nameOf } = useAddressBook();
  const named = !seller.host && seller.payTos[0] ? nameOf(seller.payTos[0]) : null;
  const title = seller.host || named || shortenAddress(seller.key);
  const allowed = allowedPayTos.length > 0;

  return (
    <div>
      <Eyebrow className="mb-1">
        {seller.origin ? t("거래한 x402 판매자", "Past x402 seller") : t("거래한 상대", "Past recipient")}
      </Eyebrow>
      <PageTitle title={title} sub={seller.origin || undefined} />

      {/* 스위스 3열 요약 지표 */}
      <div className="mt-6 grid grid-cols-1 min-[560px]:grid-cols-3 gap-5">
        <div className="min-w-0">
          <div className="text-sm text-ink-500">{periodOn ? t("기간 내 결제", "Payments in period") : t("누적 결제", "Payments")}</div>
          <div className="mt-1.5 num text-lg font-semibold text-ink-900">
            {t(`${seller.count}건`, `${seller.count}`)}
          </div>
        </div>
        <div className="min-w-0">
          <div className="text-sm text-ink-500">{periodOn ? t("기간 내 정산 금액", "Settled in period") : t("누적 정산 금액", "Total settled")}</div>
          <div className="mt-1.5 num text-lg font-semibold text-ink-900 truncate">
            {fmtSellerPaid(seller)}
          </div>
        </div>
        <div className="min-w-0">
          <div className="text-sm text-ink-500">{t("자율 결제 허용", "Autopay status")}</div>
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            {allowed ? (
              <Tag tone="ok">{t("허용됨", "Allowed")}</Tag>
            ) : (
              <Tag tone="idle">{t("승인 필요", "Requires approval")}</Tag>
            )}
            {seller.payTos.length > 1 && (
              <Tag tone="bad">
                <AlertTriangle size={11} />
                {t("여러 수취 주소", "Multiple addresses")}
              </Tag>
            )}
          </div>
        </div>
      </div>

      {/* 수취 주소 목록 */}
      {seller.payTos.length > 0 && (
        <div className="mt-5 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-ink-500">
          <span>{t("받는 주소", "Pays to")}</span>
          {seller.payTos.map((addr) => (
            <Addr key={addr} value={addr} explorer={explorerAddrUrl(chain, addr)} className="text-ink-700" />
          ))}
        </div>
      )}

      {/* 해당 판매자 결제 내역 — 전 열 좌측 축 정렬 + tabular-nums */}
      <Eyebrow className="mt-8 mb-3">{t("결제 내역", "Payment history")}</Eyebrow>
      {seller.entries.length === 0 ? (
        <NoMatch />
      ) : (
        <>
          <div className="grid grid-cols-[minmax(8.5rem,auto)_minmax(0,1fr)_auto] gap-x-4 px-3 pb-2 text-sm text-ink-500">
            <span>{t("시각", "When")}</span>
            <span>{t("금액", "Amount")}</span>
            <span>{t("상태", "Status")}</span>
          </div>
          <ul className="flex flex-col gap-1 -mx-3">
            {seller.entries.map((entry, idx) => {
              const st = historyStatusInfo(entry.status);
              const tx = historyTxHash(entry);
              return (
                <li
                  key={entry.id ?? `${entry.ts}-${idx}`}
                  className="rounded-[10px] px-3 py-3 hover:bg-surface transition-colors duration-[var(--duration-fast)]"
                >
                  <div className="grid grid-cols-[minmax(8.5rem,auto)_minmax(0,1fr)_auto] gap-x-4 items-baseline">
                    <span className="num text-sm text-ink-500 whitespace-nowrap">{fmtHistoryWhen(entry.ts)}</span>
                    <span className="min-w-0">
                      <HistoryAmount
                        entry={entry}
                        className={st.struck ? "line-through text-ink-300" : "text-ink-900"}
                      />
                      <TokenContract entry={entry} />
                    </span>
                    <span className="shrink-0">
                      {tx ? (
                        <button
                          type="button"
                          onClick={() => openUrl(chain.explorerTx + tx).catch(() => {})}
                          className={cn(
                            "inline-flex items-center gap-1 text-sm hover:text-ok transition-colors",
                            st.tone === "bad" ? "text-danger" : st.tone === "ok" ? "text-ink-700" : "text-ink-500",
                          )}
                        >
                          {st.label}
                          <ExternalLink size={11} />
                        </button>
                      ) : (
                        <span
                          className={cn(
                            "text-sm",
                            st.tone === "bad" ? "text-danger" : st.tone === "ok" ? "text-ink-700" : "text-ink-500",
                          )}
                        >
                          {st.label}
                        </span>
                      )}
                    </span>
                  </div>
                  <EntryMeta entry={entry} />
                </li>
              );
            })}
          </ul>
        </>
      )}

      {partial && (
        <p className="mt-6 text-sm leading-relaxed text-ink-500">
          {t(`최근 ${partial}건 내역 기준으로 집계했습니다.`, `Summarized from the latest ${partial} records.`)}{" "}
          {onMore && (
            <button
              type="button"
              onClick={onMore}
              className="underline underline-offset-2 text-ink-700 hover:text-ink-900 transition-colors"
            >
              {t("더 오래된 기록 읽기", "Load older")}
            </button>
          )}
        </p>
      )}
    </div>
  );
}
