// 지갑 화면용 금고 상태·모달 제어·다중 창 동기화 컨트롤러 훅.
// WalletScreen / useWalletState 의 파일 길이를 늘리지 않고 금고 라이프사이클을 독립 관리한다.

import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { notifySync, useSync } from "@/lib/sync";
import { useVaultStatus } from "@/lib/useVault";
import type { VaultLoadState, VaultSheetEntry, VaultStatus } from "@/lib/vaultTypes";

export type VaultController = {
  state: VaultLoadState;
  refreshing: boolean;
  sheetOpen: boolean;
  sheetEntry: VaultSheetEntry;
  openSheet: (entry?: VaultSheetEntry) => void;
  closeSheet: () => void;
  refresh: () => void;
  applyStatus: (next: VaultStatus) => void;
  onActionDone: () => void;
};

export function useVaultController({
  chainId,
  rpcUrl,
  activeAccount,
  enabled,
  sendBusy,
  onSealBlocked,
  onMutated,
}: {
  chainId: number | undefined;
  rpcUrl: string | undefined;
  activeAccount: number;
  enabled: boolean;
  sendBusy: React.MutableRefObject<boolean>;
  onSealBlocked: () => void;
  onMutated: () => void;
}): VaultController {
  const [sheetOpen, setSheetOpen] = useState(false);
  const [sheetEntry, setSheetEntry] = useState<VaultSheetEntry>("overview");

  const { state, refreshing, refresh, refreshSilent, applyStatus } = useVaultStatus({
    chainId,
    rpcUrl,
    activeAccount,
    enabled,
    onSealBlocked,
    onPromoted: () => {
      onMutated();
      notifySync();
    },
  });

  // 다른 창 동기화·포커스 복귀·온체인 내역/입금 변동 시 조용히 금고 상태를 맞춘다.
  useSync(() => {
    refreshSilent();
  });

  useEffect(() => {
    const offHistory = listen<number>("history-changed", () => {
      if (!document.hidden) refreshSilent();
    });
    const offDeposits = listen<number>("deposits-changed", () => {
      if (!document.hidden) refreshSilent();
    });
    return () => {
      void offHistory.then((f) => f());
      void offDeposits.then((f) => f());
    };
  }, [refreshSilent]);

  // 30초 주기로 연결된 금고 상태를 조용히 갱신한다(미연결 시 RPC 미호출).
  useEffect(() => {
    if (!enabled) return;
    const h = setInterval(() => {
      if (!document.hidden && state.kind === "connected") refreshSilent();
    }, 30_000);
    return () => clearInterval(h);
  }, [enabled, state.kind, refreshSilent]);

  const openSheet = useCallback(
    (entry: VaultSheetEntry = "overview") => {
      if (sendBusy.current) return;
      setSheetEntry(entry);
      setSheetOpen(true);
      refreshSilent();
    },
    [sendBusy, refreshSilent],
  );

  const closeSheet = useCallback(() => {
    if (sendBusy.current) return;
    setSheetOpen(false);
  }, [sendBusy]);

  const onActionDone = useCallback(() => {
    refresh();
    onMutated();
    notifySync();
  }, [refresh, onMutated]);

  return {
    state,
    refreshing,
    sheetOpen,
    sheetEntry,
    openSheet,
    closeSheet,
    refresh,
    applyStatus,
    onActionDone,
  };
}
