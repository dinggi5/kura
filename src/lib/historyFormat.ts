// 거래 내역·판매자 상세·검증 링크가 공유하는 단일 진실 공급원(시각·금액·상태·해시 포맷).

import { fmtAmount, fmtExact, shortenAddress } from "./format";
import { locale, t } from "./i18n";
import type { HistoryEntry } from "./types";

export type HistoryStatusTone = "ok" | "bad" | "idle";

export type HistoryStatusInfo = {
  label: string;
  tone: HistoryStatusTone;
  /** 실제 돈이 나가지 않은 취소·만료·차단·실패·되돌려짐 여부. */
  struck: boolean;
};

/** 거래 상태별 한국어·영어 문구 및 의미 톤(자금 미출금 안내 포함). */
export function historyStatusInfo(status: HistoryEntry["status"]): HistoryStatusInfo {
  switch (status) {
    case "received":
      return { label: t("받음", "Received"), tone: "ok", struck: false };
    case "sent":
      return { label: t("보냄", "Sent"), tone: "ok", struck: false };
    case "settled":
      return { label: t("정산됨", "Settled"), tone: "ok", struck: false };
    case "signed":
      return { label: t("정산 대기", "Awaiting settlement"), tone: "idle", struck: false };
    case "blocked":
      return { label: t("차단됨", "Blocked"), tone: "bad", struck: true };
    case "failed":
      return { label: t("실패", "Failed"), tone: "bad", struck: true };
    case "settle_failed":
      return { label: t("정산 미확인(실패 보고)", "Unconfirmed (reported failed)"), tone: "bad", struck: false };
    case "unknown":
      return { label: t("확인 필요", "Unconfirmed"), tone: "bad", struck: false };
    case "reverted":
      return { label: t("되돌려짐", "Reverted"), tone: "idle", struck: true };
    case "canceled":
      return { label: t("결제 취소 · 나가지 않음", "Canceled · not paid"), tone: "idle", struck: true };
    case "expired":
      return { label: t("만료 · 나가지 않음", "Expired · not paid"), tone: "idle", struck: true };
    default:
      return { label: t("실패", "Failed"), tone: "bad", struck: true };
  }
}

/** USDC는 소액 x402 금액이 반올림으로 왜곡되지 않게 그대로 표시하고, ETH는 5자리까지 축약한다. */
export function historyAmountText(entry: HistoryEntry): string {
  if (entry.token !== "ETH") return fmtExact(entry.amount);
  const short = fmtAmount(entry.amount, 5);
  return short === "0" && Number(entry.amount) > 0 ? entry.amount : short;
}

const TX_HASH_RE = /^0x[0-9a-fA-F]{64}$/;

/** 탐색기 링크에 사용할 온체인 tx 해시를 추출한다(유효한 32바이트 hex가 아니면 빈 문자열). */
export function historyTxHash(entry: HistoryEntry): string {
  const raw =
    entry.status === "sent" ||
    entry.status === "received" ||
    entry.status === "unknown" ||
    entry.status === "reverted"
      ? entry.detail
      : entry.status === "settled"
        ? entry.settle_tx ?? ""
        : "";
  const trimmed = raw.trim();
  return TX_HASH_RE.test(trimmed) ? trimmed : "";
}

/** 검증 링크 생성용 정산·송금 완료 tx 해시(실패·미확인 제외). */
export function historySettledTx(entry: HistoryEntry): string | null {
  if (entry.status !== "settled" && entry.status !== "sent" && entry.status !== "received") {
    return null;
  }
  const tx = historyTxHash(entry);
  return tx || null;
}

/** 거래 시각 절대 표기(올해는 연도 생략). */
export function fmtHistoryWhen(ts: number): string {
  const d = new Date(ts * 1000);
  const thisYear = d.getFullYear() === new Date().getFullYear();
  return d.toLocaleString(locale(), {
    ...(thisYear ? {} : { year: "numeric" }),
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** 판매자 origin에서 호스트를 추출한다(파싱 실패 시 원문 유지). */
export function historyOriginHost(origin: string | undefined): string {
  if (!origin) return "";
  try {
    return new URL(origin).host;
  } catch {
    return origin;
  }
}

/** 거래 상대 표시 문구와 고정폭 주소 여부(판매자 호스트 → 주소록 이름 → 축약 주소 → 컨트랙트). */
export function historyCounterparty(
  entry: Pick<HistoryEntry, "origin" | "to">,
  nameOf: (addr: string | null | undefined) => string | null,
): { label: string; mono: boolean } {
  const originHost = historyOriginHost(entry.origin);
  const named = nameOf(entry.to);
  if (originHost) return { label: originHost, mono: false };
  if (named) return { label: named, mono: false };
  if (entry.to) return { label: shortenAddress(entry.to), mono: true };
  return { label: t("컨트랙트에서", "From a contract"), mono: false };
}
