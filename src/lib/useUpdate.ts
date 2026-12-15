// 인앱 업데이트 상태 훅(자동 확인만 지원하고 설치는 반드시 사용자 클릭으로 호출).

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { UpdateInfo, UpdateProgress } from "@/lib/types";

export type UpdateHook = {
  info: UpdateInfo | null;
  checking: boolean;
  installing: boolean;
  progress: UpdateProgress | null;
  error: string | null;
  upToDate: boolean;
  check: (opts?: { silent?: boolean }) => Promise<void>;
  install: () => Promise<void>;
  bannerHidden: boolean;
  hideBanner: () => void;
};

export function useUpdate(): UpdateHook {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  // 다른 창이 후보를 바꿀 수 있으므로 설치 시 화면에 표시된 버전을 고정 전달한다.
  const shownVersion = useRef<string | null>(null);
  shownVersion.current = info?.version ?? null;
  const [checking, setChecking] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [upToDate, setUpToDate] = useState(false);
  const [bannerHidden, setBannerHidden] = useState(false);
  const alive = useRef(true);

  useEffect(() => {
    alive.current = true;
    const un = listen<UpdateProgress>("update://progress", (e) => {
      if (alive.current) setProgress(e.payload);
    });
    return () => {
      alive.current = false;
      un.then((f) => f()).catch(() => {});
    };
  }, []);

  const check = useCallback(async ({ silent = false }: { silent?: boolean } = {}) => {
    if (!alive.current) return;
    setChecking(true);
    setError(null);
    setUpToDate(false);
    try {
      const found = await invoke<UpdateInfo | null>("check_update");
      if (!alive.current) return;
      setInfo(found);
      setUpToDate(!found);
    } catch (e) {
      if (!alive.current) return;
      if (!silent) setError(String(e));
    } finally {
      if (alive.current) setChecking(false);
    }
  }, []);

  const install = useCallback(async () => {
    if (!alive.current) return;
    setInstalling(true);
    setError(null);
    setProgress(null);
    try {
      await invoke("install_update", { version: shownVersion.current });
    } catch (e) {
      if (!alive.current) return;
      setError(String(e));
      setInstalling(false);
    }
  }, []);

  const hideBanner = useCallback(() => setBannerHidden(true), []);

  return {
    info,
    checking,
    installing,
    progress,
    error,
    upToDate,
    check,
    install,
    bannerHidden,
    hideBanner,
  };
}
