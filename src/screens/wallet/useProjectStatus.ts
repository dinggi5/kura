// 큰 창 홈·거래 내역 공용 프로젝트 예산 폴링 및 종료 훅.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { ProjectView } from "@/lib/agentTypes";
import { notifySync } from "@/lib/sync";
import { usePoll } from "@/lib/usePoll";

export function useProjectStatus(chainId: number, address: string, enabled: boolean) {
  const poll = usePoll<ProjectView | null>("project_status", 3000, enabled);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);

  const active =
    poll.data &&
    poll.data.chain_id === chainId &&
    poll.data.from.toLowerCase() === address.toLowerCase()
      ? poll.data
      : null;

  useEffect(() => {
    setError(null);
  }, [active?.project, chainId, address]);

  const end = useCallback(async () => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await invoke("end_project");
      notifySync();
    } catch (e) {
      setError(String(e));
    } finally {
      running.current = false;
      setBusy(false);
      poll.refresh();
    }
  }, [poll.refresh]);

  return { active, end, busy, error };
}
