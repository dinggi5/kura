// 큰 창·팝오버 탭 전환 및 미저장 설정 이탈 가드 훅.

import { useCallback, useEffect, useRef, useState } from "react";
import type { AppTab } from "@/components/WindowShell";
import type { SettingsGroupId } from "@/screens/SettingsScreen";
import { takeReturnPage } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { notifySync } from "@/lib/sync";
import { HISTORY_PAGE } from "./useWalletState";

// 언어 전환 리로드 직후 설정 화면으로 1회만 복귀한다(StrictMode 재마운트 중복 진입 방지).
let pendingReturn: string | null = isWindow ? takeReturnPage() : null;

export function useWalletNav({
  sendBusy,
  onResetMode,
  loadLimits,
  loadReady,
  setHistoryPage,
}: {
  sendBusy: React.MutableRefObject<boolean>;
  onResetMode: () => void;
  loadLimits: () => void;
  loadReady: () => void;
  setHistoryPage: (n: number) => void;
}) {
  const [tab, setTab] = useState<AppTab>(() =>
    pendingReturn?.startsWith("settings") ? "settings" : "home",
  );
  const [settingsGroup, setSettingsGroup] = useState<SettingsGroupId | undefined>(() =>
    pendingReturn === "settings:app" ? "app" : undefined,
  );
  const [helpTopic, setHelpTopic] = useState<string | undefined>(undefined);
  useEffect(() => {
    pendingReturn = null;
  }, []);

  const settingsGuard = useRef({ busy: false, dirty: false, since: 0 });
  const [settingsBusy, setSettingsBusy] = useState(false);
  const [leaveTo, setLeaveTo] = useState<AppTab | null>(null);

  const onSettingsGuard = useCallback((g: { busy: boolean; dirty: boolean }) => {
    const prev = settingsGuard.current;
    settingsGuard.current = {
      ...g,
      since: g.busy ? (prev.busy ? prev.since : Date.now()) : 0,
    };
    setSettingsBusy(g.busy);
  }, []);

  useEffect(() => {
    if (tab !== "settings") setLeaveTo(null);
  }, [tab]);

  const applyTab = useCallback(
    (next: AppTab) => {
      if (tab === "settings" && next !== "settings") {
        setSettingsGroup(undefined);
        loadLimits();
        notifySync();
      }
      if (tab === "connect" && next !== "connect") {
        loadReady();
      }
      if (next === "history" && tab !== "history") {
        setHistoryPage(HISTORY_PAGE);
      }
      if (next === "home") {
        onResetMode();
      }
      if (next !== "help") {
        setHelpTopic(undefined);
      }
      setTab(next);
    },
    [tab, loadLimits, loadReady, setHistoryPage, onResetMode],
  );

  const navigate = useCallback(
    (next: AppTab, onBeforeNavigate?: () => void) => {
      if (sendBusy.current) return;
      if (next === tab) return;
      if (tab === "settings") {
        const g = settingsGuard.current;
        if (g.busy && Date.now() - g.since < 10_000) return;
        if (g.dirty) {
          setLeaveTo(next);
          return;
        }
      }
      onBeforeNavigate?.();
      applyTab(next);
    },
    [tab, sendBusy, applyTab],
  );

  const discardAndLeave = useCallback(
    (target: AppTab, onBeforeNavigate?: () => void) => {
      setLeaveTo(null);
      onBeforeNavigate?.();
      applyTab(target);
    },
    [applyTab],
  );

  const openSettings = useCallback(
    (group?: SettingsGroupId, onBeforeNavigate?: () => void) => {
      if (sendBusy.current) return;
      if (tab === "settings") {
        if (group) setSettingsGroup(group);
        return;
      }
      setSettingsGroup(group);
      onBeforeNavigate?.();
      applyTab("settings");
    },
    [tab, sendBusy, applyTab],
  );

  const openHelp = useCallback(
    (topic?: string, onBeforeNavigate?: () => void) => {
      if (sendBusy.current) return;
      setHelpTopic(topic);
      if (tab === "help") return;
      onBeforeNavigate?.();
      applyTab("help");
    },
    [tab, sendBusy, applyTab],
  );

  return {
    tab,
    setTab,
    settingsGroup,
    setSettingsGroup,
    helpTopic,
    settingsBusy,
    onSettingsGuard,
    leaveTo,
    setLeaveTo,
    navigate,
    openSettings,
    openHelp,
    discardAndLeave,
  };
}
