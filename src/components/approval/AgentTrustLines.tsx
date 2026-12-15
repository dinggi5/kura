// ERC-8004 온체인 신원 대조 결과 표시(결제 승인 모달 전용).

import { AlertTriangle, Fingerprint } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentTrust } from "@/lib/types";
import { t } from "@/lib/i18n";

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
export function AgentTrustLines({ agent }: { agent: AgentTrust }) {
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
