import type { PaymentRequest } from "./types";

// 임대 갱신은 제외하고 결제 내용과 화면에 표시하는 에이전트 정보만 비교한다.
export function paymentKey(r: PaymentRequest) {
  return JSON.stringify([
    r.id, r.kind, r.chain_id, r.account, r.from, r.token, r.to, r.amount, r.memo,
    r.resource, r.created, r.result_protocol, r.taint_checked, r.tainted_from, r.agent, r.project, r.agent_sig,
  ]);
}
