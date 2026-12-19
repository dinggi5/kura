// 승인 창의 요청 주체(서명한 AI·프로젝트)와, 같은 프로젝트로 이미 열린 예산.

import type { ProjectView, RequestAgentView } from "@/lib/agentTypes";
import { paymentKey } from "@/lib/payment";
import type { PaymentRequest } from "@/lib/types";
import { usePoll } from "@/lib/usePoll";
import { useReviewQuery } from "@/lib/useReviewQuery";

export function useRequestAgent(request: PaymentRequest, enabled: boolean) {
  const who = useReviewQuery<RequestAgentView>(
    "get_request_agent", enabled ? { id: request.id } : null, paymentKey(request),
  ).data ?? null;
  // 프로젝트 예산은 등록된 AI 키로 서명한 요청에만 열 수 있다.
  const withProject = who?.verdict === "registered" && !!who.project;
  const { data: current } = usePoll<ProjectView | null>("project_status", 3000, withProject);
  const open = withProject && who.project_open && current &&
    current.project === who.project && current.agent === who.agent &&
    (!request.chain_id || current.chain_id === request.chain_id) &&
    (!request.from || current.from === request.from.toLowerCase())
    ? current
    : null;
  return { who, withProject, open };
}
