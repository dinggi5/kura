// 온체인 금고 상태 조회(`get_vault_status`) 및 30초 미리보기(`preview_vault_action`) 훅.
// 세대 번호와 수동 요청 카운터로 경합·refreshing 고착을 막고, 배포 대기는 4초 주기로 자동 확정한다.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isSealBlocked } from "./seal";
import { useReviewQuery } from "./useReviewQuery";
import {
  canDisconnectOnVaultError,
  extractVaultErrorDetail,
  parseVaultErrorCode,
  vaultPreviewExpired,
  vaultStatusToLoadState,
  VAULT_PREVIEW_TTL_MS,
} from "./vaultCore";
import { vaultErrorMessage } from "./vaultFormat";
import type { VaultAction, VaultLoadState, VaultPreview, VaultStatus } from "./vaultTypes";

const PENDING_POLL_MS = 4_000;

export function useVaultStatus({
  chainId,
  rpcUrl,
  activeAccount,
  enabled,
  onSealBlocked,
  onPromoted,
}: {
  chainId: number | undefined;
  rpcUrl: string | undefined;
  activeAccount: number;
  enabled: boolean;
  onSealBlocked: () => void;
  onPromoted?: () => void;
}) {
  const [state, setState] = useState<VaultLoadState>({ kind: "idle" });
  const [refreshing, setRefreshing] = useState(false);
  const seqRef = useRef(0);
  const chainRef = useRef<number | undefined>(undefined);
  const manualBusy = useRef(0);
  const silentBusy = useRef(false);
  const lastFetchRef = useRef(0);
  const stateKindRef = useRef<VaultLoadState["kind"]>("idle");
  stateKindRef.current = state.kind;

  const blockRef = useRef(onSealBlocked);
  blockRef.current = onSealBlocked;
  const promotedRef = useRef(onPromoted);
  promotedRef.current = onPromoted;

  const fetchStatus = useCallback(
    async (silent: boolean) => {
      if (chainId === undefined || !enabled) return;
      if (silent && (silentBusy.current || manualBusy.current > 0)) return;
      const req = ++seqRef.current;
      const targetChain = chainId;
      lastFetchRef.current = Date.now();
      if (silent) {
        silentBusy.current = true;
      } else {
        manualBusy.current += 1;
        setRefreshing(true);
      }
      const prevKind = stateKindRef.current;
      try {
        const res = await invoke<VaultStatus>("get_vault_status", { chainId: targetChain });
        if (seqRef.current !== req) return;
        const next = vaultStatusToLoadState(res);
        setState(next);
        if (prevKind === "pending_deploy" && next.kind === "connected") {
          promotedRef.current?.();
        }
      } catch (e) {
        if (seqRef.current !== req) return;
        if (isSealBlocked(e)) {
          blockRef.current();
          setState({ kind: "idle" });
          return;
        }
        const raw = String(e);
        const code = parseVaultErrorCode(raw);
        if (code === "REVIEW_CHANGED") return;
        // 배경 갱신의 일시적 RPC 오류가 연결 상태나 배포 대기 폴링을 끊지 않도록 보존한다.
        if (silent && (prevKind === "connected" || prevKind === "pending_deploy") && code === "UNKNOWN") {
          return;
        }
        setState({
          kind: "error",
          chainId: targetChain,
          code,
          message: vaultErrorMessage(code, extractVaultErrorDetail(raw)),
          canDisconnect: canDisconnectOnVaultError(code),
        });
      } finally {
        if (silent) {
          silentBusy.current = false;
        } else {
          manualBusy.current = Math.max(0, manualBusy.current - 1);
          if (manualBusy.current === 0) setRefreshing(false);
        }
      }
    },
    [chainId, enabled],
  );

  // 체인·RPC·계정 변경 시 즉시 재조회(체인이 바뀌면 이전 체인 금고가 남지 않게 먼저 비운다).
  useEffect(() => {
    if (chainId === undefined || !enabled) {
      seqRef.current += 1;
      lastFetchRef.current = 0;
      setRefreshing(false);
      setState({ kind: "idle" });
      return;
    }
    lastFetchRef.current = 0;
    if (chainRef.current !== chainId) {
      chainRef.current = chainId;
      setState({ kind: "loading" });
    }
    void fetchStatus(false);
  }, [chainId, rpcUrl, activeAccount, enabled, fetchStatus]);

  // 배포 직후 채굴 대기 중에는 4초마다 상태를 확인해 온체인 확정 시 자동 승격한다.
  const pendingActive = state.kind === "pending_deploy" && !state.pending.failed;
  useEffect(() => {
    if (!pendingActive || !enabled) return;
    const h = setInterval(() => {
      if (!document.hidden) void fetchStatus(true);
    }, PENDING_POLL_MS);
    return () => clearInterval(h);
  }, [pendingActive, enabled, fetchStatus]);

  const refresh = useCallback(() => {
    void fetchStatus(false);
  }, [fetchStatus]);

  const refreshSilent = useCallback(
    (minGapMs = 0) => {
      if (minGapMs > 0 && Date.now() - lastFetchRef.current < minGapMs) return;
      void fetchStatus(true);
    },
    [fetchStatus],
  );

  const applyStatus = useCallback((next: VaultStatus) => {
    seqRef.current += 1;
    lastFetchRef.current = Date.now();
    setRefreshing(false);
    setState(vaultStatusToLoadState(next));
  }, []);

  /** 금고 생성 직후 get_vault_status 응답 전에도 즉시 배포 대기 상태로 전환해 빈 화면 깜빡임을 막는다. */
  const markPendingDeploy = useCallback(
    (info: { chainId: number; address: string; txHash: string }) => {
      setState((prev) => {
        const factory =
          prev.kind === "disconnected" || prev.kind === "pending_deploy" || prev.kind === "connected"
            ? prev.factoryAddress
            : "";
        return {
          kind: "pending_deploy",
          chainId: info.chainId,
          factoryAddress: factory,
          pending: {
            address: info.address,
            factory,
            txHash: info.txHash,
            connectedAt: Math.floor(Date.now() / 1000),
            failed: false,
          },
        };
      });
    },
    [],
  );

  return { state, refreshing, refresh, refreshSilent, applyStatus, markPendingDeploy };
}

export type VaultPreviewArgs = {
  action: VaultAction;
  chainId: number;
  account: number;
};

/** 금고 작업 미리보기 + 30초 TTL 만료 감시(useSimulation과 동일 계약). */
export function useVaultPreview(input: VaultPreviewArgs | null, scope = "") {
  const query = useReviewQuery<VaultPreview>("preview_vault_action", input, scope);
  const preview = query.data;
  const [, tick] = useState(0);

  useEffect(() => {
    if (!preview || preview.status !== "ok") return;
    const update = () => tick((n) => n + 1);
    const ms = preview.checkedAt * 1000 + VAULT_PREVIEW_TTL_MS - Date.now();
    const timer = setTimeout(update, Math.max(0, ms));
    window.addEventListener("focus", update);
    document.addEventListener("visibilitychange", update);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("focus", update);
      document.removeEventListener("visibilitychange", update);
    };
  }, [preview]);

  const expired = preview?.status === "ok" && vaultPreviewExpired(preview);
  return {
    preview,
    expired,
    loading: query.loading,
    error: query.error,
    refresh: query.refresh,
    canSubmit: () =>
      preview?.status === "ok" &&
      !vaultPreviewExpired(preview) &&
      Boolean(preview.reviewId) &&
      Boolean(preview.feeCeilingWei),
  };
}
