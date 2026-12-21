import type { RequestAgentView } from "@/lib/agentTypes";
import { agentName } from "@/lib/agents";
import { useAddressBook } from "@/lib/addressBook";
import { useChain, isLegacyArcChain } from "@/lib/chain";
import { accountName, fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Account, PaymentRequest } from "@/lib/types";
import { useReviewQuery } from "@/lib/useReviewQuery";
import { AgentTrustLines } from "./AgentTrustLines";

export function ApprovalFacts({ request, accounts, chainMismatch, showTrust, who }: {
  request: PaymentRequest;
  who: RequestAgentView | null;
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
  // 이름표는 봉인 밖 파일이라, 승인 창에서는 비밀번호로 승인한 신뢰 주소일 때만 이름을 붙인다.
  const label = useAddressBook().nameOf(request.to);
  const toName = trusted.data === true ? label : null;
  return (
    <section className="space-y-2 text-sm">
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-ink-700 [overflow-wrap:anywhere]">
        <dt className="text-ink-500">{t("네트워크", "Network")}</dt>
        <dd>{chainMismatch ? (
          <span className="text-danger">
            {isLegacyArcChain(request.chain_id)
              ? t("지원이 끝난 Arc 요청입니다.", "Arc is no longer supported.")
              : t(`현재 네트워크와 다릅니다. 체인 ${request.chain_id}`, `Wrong network. Chain ${request.chain_id}`)}
          </span>
        ) : <>{chain.name}{!chain.testnet && t(" · 실제 자금", " · real funds")}</>}</dd>
        <dt className="text-ink-500">{t("보내는 계정", "From")}</dt>
        <dd>{from ? accountName(from) : request.from || t("알 수 없는 계정", "Unknown account")}</dd>
        {request.kind === "x402" && request.resource && <>
          <dt className="text-ink-500">{t("결제 대상", "Resource")}</dt>
          <dd className="font-mono break-all"><bdi>{request.resource}</bdi></dd>
        </>}
        {who && <>
          <dt className="text-ink-500">AI</dt>
          <dd><RequestAgent who={who} /></dd>
        </>}
        {who?.project && <>
          <dt className="text-ink-500">{t("프로젝트", "Project")}</dt>
          <dd><bdi>{who.project}</bdi></dd>
        </>}
        <dt className="text-ink-500">{t("결제 사유", "Reason")}</dt>
        <dd><bdi>{request.memo || t("사유 없음", "No reason given")}</bdi></dd>
        <dt className="text-ink-500">{t("받는 주소", "Recipient")}</dt>
        <dd>
          {toName && <p className="text-ink-900"><bdi>{toName}</bdi></p>}
          <p className="font-mono break-all select-text" dir="ltr">{request.to}</p>
        </dd>
      </dl>
      {trusted.data != null && showTrust && (
        <p className="text-ink-700">{trusted.data
          ? t("신뢰 주소로 등록되어 있습니다.", "This address is on your trusted list.")
          : t("신뢰 주소가 아닙니다.", "This address isn't on your trusted list.")}</p>
      )}
      {request.agent && <AgentTrustLines agent={request.agent} />}
    </section>
  );
}

function RequestAgent({ who }: { who: RequestAgentView }) {
  if (who.verdict === "registered") {
    return <>{agentName(who.agent)}{who.mandate_left != null && (
      <span className="text-ink-500">{t(` · AI 예산 ${fmtExact(who.mandate_left)} 남음`, ` · ${fmtExact(who.mandate_left)} left in AI budget`)}</span>
    )}</>;
  }
  if (who.verdict === "keyless") return <span className="text-ink-500">{t("키 없는 연결", "Keyless connection")}</span>;
  return <span className="text-danger">{who.verdict === "unregistered"
    ? t("등록되지 않은 키입니다", "Key isn't registered")
    : t("서명이 맞지 않습니다", "Signature doesn't match")}</span>;
}
