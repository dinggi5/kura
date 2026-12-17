import { useChain, isLegacyArcChain } from "@/lib/chain";
import { accountName } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Account, PaymentRequest } from "@/lib/types";
import { useReviewQuery } from "@/lib/useReviewQuery";
import { AgentTrustLines } from "./AgentTrustLines";

export function ApprovalFacts({ request, accounts, chainMismatch, showTrust }: {
  request: PaymentRequest;
  accounts: Account[];
  chainMismatch: boolean;
  showTrust: boolean;
}) {
  const chain = useChain();
  const from = accounts.find((a) => request.from
    ? a.address.toLowerCase() === request.from.toLowerCase()
    : a.index === (request.account ?? 0));
  const trusted = useReviewQuery<boolean>("is_trusted_addr",
    showTrust && !chainMismatch ? { to: request.to } : null, String(chain.id));
  return (
    <section className="space-y-2 text-sm">
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-ink-700 [overflow-wrap:anywhere]">
        <dt className="text-ink-500">{t("네트워크", "Network")}</dt>
        <dd>{chainMismatch ? (
          <span className="text-danger">
            {isLegacyArcChain(request.chain_id)
              ? t("지원이 끝난 Arc 요청이에요.", "Arc is no longer supported.")
              : t(`현재 네트워크와 달라요. 체인 ${request.chain_id}`, `Wrong network. Chain ${request.chain_id}`)}
          </span>
        ) : <>{chain.name}{!chain.testnet && t(" · 실제 자금", " · real funds")}</>}</dd>
        <dt className="text-ink-500">{t("보내는 계정", "From")}</dt>
        <dd>{from ? accountName(from) : request.from || t("알 수 없는 계정", "Unknown account")}</dd>
        {request.kind === "x402" && request.resource && <>
          <dt className="text-ink-500">{t("결제 대상", "Resource")}</dt>
          <dd className="font-mono break-all"><bdi>{request.resource}</bdi></dd>
        </>}
        <dt className="text-ink-500">{t("결제 사유", "Reason")}</dt>
        <dd><bdi>{request.memo || t("사유 없음", "No reason given")}</bdi></dd>
        <dt className="text-ink-500">{t("받는 주소", "Recipient")}</dt>
        <dd className="font-mono break-all select-text" dir="ltr">{request.to}</dd>
      </dl>
      {trusted.data != null && showTrust && (
        <p className="text-ink-700">{trusted.data
          ? t("신뢰 주소에 등록돼 있어요.", "This address is on your trusted list.")
          : t("신뢰 주소에 없는 주소예요.", "This address isn't on your trusted list.")}</p>
      )}
      {request.agent && <AgentTrustLines agent={request.agent} />}
    </section>
  );
}
