// AI별 원클릭 등록 실행 상태. 화면을 옮겨 다녀도 같은 AI의 등록이 겹쳐 돌지 않도록 상위에서 보관한다.

import { useCallback, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { PRIMARY_AGENT_IDS, type AgentId } from "@/lib/agentTypes";
import {
  CONNECT_COMMAND,
  agentName,
  cancelled,
  isOfficialAgent,
  toConnectError,
  withSealPassword,
} from "@/lib/agents";
import { isSealBlocked } from "@/lib/seal";
import type { ConnectError } from "@/lib/types";
import { t } from "@/lib/i18n";
import { useSealContext } from "@/screens/wallet/useSeal";

const PRIMARY_SET = new Set<string>(PRIMARY_AGENT_IDS);

export type Runner = {
  busy: boolean;
  error: ConnectError | null;
  connect: () => void;
};

export function useConnectRunners(onDone: () => void): (id: AgentId) => Runner {
  const seal = useSealContext();
  const [busy, setBusy] = useState<Partial<Record<AgentId, boolean>>>({});
  const [errors, setErrors] = useState<Partial<Record<AgentId, ConnectError | null>>>({});
  const running = useRef(new Set<AgentId>());

  const run = useCallback(async (id: AgentId) => {
    if (!PRIMARY_SET.has(id) || !isOfficialAgent(id) || running.current.has(id)) return;
    running.current.add(id);
    setBusy((b) => ({ ...b, [id]: true }));
    setErrors((e) => ({ ...e, [id]: null }));
    const name = agentName(id);
    try {
      await withSealPassword(seal.ask, t(`${name} 연결`, `Connect ${name}`), (password) =>
        invoke(CONNECT_COMMAND[id], { password }),
      );
    } catch (e) {
      if (e !== cancelled) {
        const err = toConnectError(e);
        if (isSealBlocked(err.message)) {
          seal.block();
          err.message = t("설정 보호를 먼저 확인하십시오.", "Review settings protection first.");
        }
        setErrors((x) => ({ ...x, [id]: err }));
      }
    } finally {
      running.current.delete(id);
      setBusy((b) => ({ ...b, [id]: false }));
      onDone();
    }
  }, [seal, onDone]);

  return (id) => ({
    busy: !!busy[id],
    error: errors[id] ?? null,
    connect: () => void run(id),
  });
}
