import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { PaymentRequest, PaymentRisk, TaintReason, UnverifiedField } from "@/lib/types";

const unverified: Record<UnverifiedField, string> = {
  resource: t("판매자 사이트를 확인하지 못했습니다.", "Couldn't verify the merchant site."),
  history: t("과거 결제 내역을 확인하지 못했습니다.", "Couldn't check payment history."),
  owner: t("지갑 소유자를 확인하지 못했습니다.", "Couldn't verify the wallet owner."),
  taint: t("결제 요청의 출처를 확인하지 못했습니다.", "Couldn't verify the source of the payment request."),
  trusted: t("신뢰 주소를 확인하지 못했습니다.", "Couldn't check trusted addresses."),
  corpus: t("기존 주소를 확인하지 못했습니다.", "Couldn't check saved addresses."),
};

const taint: Record<TaintReason, string> = {
  body: t("최근 외부 응답에 이 결제 대상이 포함돼 있었습니다.", "A recent external response included this payment destination."),
  redirect: t("외부 사이트에서 이 결제 대상으로 연결했습니다.", "An external site redirected to this payment destination."),
  partial: t("외부 응답의 일부만 확인했습니다.", "Only part of an external response could be checked."),
  store: t("외부 응답 기록이 불완전합니다.", "External response records are incomplete."),
};

function warning(r: PaymentRisk, request: PaymentRequest) {
  switch (r.kind) {
    case "repeat":
      return t(`${r.secs}초 전에도 같은 주소로 같은 금액을 결제했습니다.`,
        `You paid the same amount to this address ${r.secs}s ago.`);
    case "amount_changed": {
      const change = `${fmtExact(r.amount)} → ${fmtExact(request.amount)} ${request.token}`;
      return t(`${r.secs}초 전과 결제 금액이 다릅니다. ${change}`, `The amount changed since ${r.secs}s ago. ${change}`);
    }
    case "rapid":
      return t(`최근 ${r.mins}분 동안 같은 곳에 ${r.count}번 결제했습니다.`,
        `You made ${r.count} payments to this destination in the last ${r.mins} minutes.`);
    case "pay_to_changed":
      return (
        <>
          <p>{t(`${r.host}에 전에 결제한 주소와 다릅니다.`, `The recipient differs from past payments to ${r.host}.`)}</p>
          <p className="mt-1.5 text-ink-700">{t("이전 주소", "Previous addresses")}</p>
          {r.known.map((addr) => <p className="font-mono text-ink-900" key={addr}>{addr}</p>)}
          {r.more > 0 && t(`외 ${r.more}개`, `and ${r.more} more`)}
        </>
      );
    case "tainted":
      return <>{taint[r.reason]} {r.source && <bdi className="font-mono">{r.source}</bdi>}</>;
    case "unverified":
      // 주소 확인 안내는 체크박스와 함께 한 번만 표시한다.
      return r.what === "corpus" || r.what === "trusted" ? null : unverified[r.what];
    case "similar_address":
      return null;
  }
}

export function RiskWarnings({ risks, request }: { risks: PaymentRisk[]; request: PaymentRequest }) {
  const warnings = risks.map((r) => warning(r, request)).filter(Boolean);
  if (!warnings.length) return null;
  return (
    <ul role="alert" className="space-y-2 rounded-[var(--radius-card)] bg-danger-tint px-4 py-3 text-sm text-danger">
      {warnings.map((item, i) => <li className="break-words [overflow-wrap:anywhere]" key={i}>{item}</li>)}
    </ul>
  );
}
