import { CHAINS, isSupportedChainId } from "@/lib/chain";
import type { Settings } from "@/lib/types";
import { isLimitField, LIMIT_FIELDS, limitsForChain } from "./SettingsPrimitives";

// 다른 창에서 변경한 값이 덮이지 않도록 편집한 필드만 보낸다.
export function settingsEdit(s: Settings, from: Settings, chainPicked: boolean, rpcEdited: boolean) {
  const changed: string[] = [];
  for (const k of Object.keys(s) as (keyof Settings)[]) {
    if (k === "limits_by_chain" || isLimitField(k)) continue;
    if (k === "chain_id" && !isSupportedChainId(from.chain_id)) {
      // 표시용 정규화만 된 상태는 네트워크 변경으로 보지 않아 백엔드 드리프트 검사를 유지한다.
      if (chainPicked) changed.push(k);
      continue;
    }
    if (k === "rpc_url") {
      // 체인 전환에 따른 자동 매핑은 직접 편집으로 보지 않는다(실제 체인 변경 시 백엔드가 폼 RPC 를 반영).
      if (rpcEdited && (chainPicked || s.rpc_url !== from.rpc_url)) {
        changed.push(k);
      }
      continue;
    }
    if (s[k] !== from[k]) changed.push(k);
  }
  for (const c of CHAINS) {
    const after = limitsForChain(s, c.id);
    const before = limitsForChain(from, c.id);
    for (const f of LIMIT_FIELDS) {
      if (after[f] !== before[f]) {
        changed.push(`limits:${c.id}:${f}`);
      }
    }
  }
  return { form: s, changed, baseChainId: from.chain_id };
}
