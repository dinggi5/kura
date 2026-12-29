import type { RequestAgentView } from "@/lib/agentTypes";
import { agentName } from "@/lib/agents";
import { useAddressBook } from "@/lib/addressBook";
import { useChain, isLegacyArcChain } from "@/lib/chain";
import type { ResourceOriginInfo } from "@/lib/domain";
import { accountName, fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Account, PaymentRequest } from "@/lib/types";
import { AgentTrustLines } from "./AgentTrustLines";

export function ApprovalFacts({ request, accounts, chainMismatch, accountMismatch, showTrust, trusted, originInfo, who }: {
  request: PaymentRequest;
  who: RequestAgentView | null;
  accounts: Account[];
  chainMismatch: boolean;
  accountMismatch: boolean;
  showTrust: boolean;
  trusted: boolean | null;
  originInfo: ResourceOriginInfo | null;
}) {
  const chain = useChain();
  const isX402 = request.kind === "x402";
  const from = accounts.find((a) => request.from
    ? a.address.toLowerCase() === request.from.toLowerCase()
    : a.index === (request.account ?? 0));
  // 이름표는 봉인 밖 파일이라, 승인 창에서는 허용된 판매자·신뢰 주소일 때만 이름을 붙인다.
  const label = useAddressBook().nameOf(request.to);
  const toName = trusted === true ? label : null;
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
        <dd>
          {accountMismatch ? (
            <span className="text-danger">
              {!request.from?.trim()
                ? t(
                    "계정 정보가 없는 옛 요청입니다. 계정 1로 바꾸거나 AI 연결을 다시 하십시오.",
                    "This request carries no account (older AI connection). Switch to Account 1 or reconnect.",
                  )
                : t(
                    `${from ? accountName(from) : request.from} · 현재 계정과 다릅니다.`,
                    `${from ? accountName(from) : request.from} · Different from the active account.`,
                  )}
            </span>
          ) : (
            from ? accountName(from) : request.from || t("알 수 없는 계정", "Unknown account")
          )}
        </dd>
        {isX402 && request.resource && <>
          <dt className="text-ink-500">{t("결제 대상", "Resource")}</dt>
          <dd className="space-y-1">
            <p className="font-mono break-all"><bdi>{request.resource}</bdi></p>
            {originInfo?.isIdn && (
              <p className="text-danger break-all">
                {t("Punycode 도메인: ", "Punycode domain: ")}
                <span className="font-mono" dir="ltr">{originInfo.host}</span>
                {t(" · 유사 문자 위장에 주의하십시오.", " · Check carefully for lookalike characters.")}
              </p>
            )}
          </dd>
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
      {trusted != null && showTrust && (
        <p className="text-ink-700">{isX402
          ? (trusted
            ? t("허용 판매자(도메인·수취 주소 쌍)로 등록되어 있습니다.", "This seller (domain + recipient pair) is on your allowlist.")
            : t("아직 허용 판매자로 등록되지 않았습니다.", "This seller isn't on your allowlist yet."))
          : (trusted
            ? t("신뢰 주소로 등록되어 있습니다.", "This address is on your trusted list.")
            : t("신뢰 주소가 아닙니다.", "This address isn't on your trusted list."))}</p>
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
