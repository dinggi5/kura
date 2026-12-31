// 앱 루트 — 지갑 상태에 따라 초기 설정 화면 또는 지갑 메인 화면을 렌더링한다.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { WalletStatus } from "@/lib/types";
import { initDataDirLabel } from "@/lib/dataDir";
import { initLang, t } from "@/lib/i18n";
import { shell } from "@/components/ui";
import { SetupScreen } from "@/screens/SetupScreen";
import { WalletScreen } from "@/screens/WalletScreen";
import { hasModKey, isLetterKey, isMac, markPlatform } from "@/lib/platform";
import { isWindow, markWindowKind } from "@/lib/win";
import { notifySync, useSealChanged, useSync } from "@/lib/sync";
import { SealContext, useSeal } from "@/screens/wallet/useSeal";
import { SealDialogs } from "@/components/SealDialogs";
import "./App.css";

markWindowKind();
markPlatform();

/** 큰 창의 상단 드래그 영역(제목 표시줄을 숨긴 macOS 창에서 이동·확대 처리). */
function DragStrip() {
  return <div data-tauri-drag-region className="fixed inset-x-0 top-0 h-8 z-30" aria-hidden />;
}

function App() {
  const view = <AppView />;
  return isWindow ? (
    <>
      {isMac && <DragStrip />}
      {view}
    </>
  ) : (
    view
  );
}

function ProtectedWallet({ children }: { children: React.ReactNode }) {
  const seal = useSeal();
  return (
    <SealContext.Provider value={seal}>
      <div inert={seal.dialogOpen || undefined}>{children}</div>
      {seal.dialogOpen && <SealDialogs />}
    </SealContext.Provider>
  );
}

function AppView() {
  const [status, setStatus] = useState<WalletStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const statusSeq = useRef(0);
  const updateStatus = useCallback((next: WalletStatus) => {
    statusSeq.current++;
    setStatusError(null);
    setStatus(next);
  }, []);
  const loadStatus = useCallback((initial = false) => {
    const ticket = ++statusSeq.current;
    invoke<WalletStatus>("get_wallet_status")
      .then((next) => { if (ticket === statusSeq.current) updateStatus(next); })
      .catch((e) => { if (initial && ticket === statusSeq.current) setStatusError(String(e)); });
  }, [updateStatus]);

  useEffect(() => {
    void initLang();
    void initDataDirLabel();
  }, []);

  // decorations: false 창에서는 macOS 기본 ⌘W 메뉴 항목이 비활성화되고 Windows에는 앱 메뉴가 없으므로,
  // 웹뷰에서 ⌘W · Ctrl+W를 받아 직접 창 숨김을 호출한다.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!hasModKey(e) || !isLetterKey(e, "w")) return;
      e.preventDefault();
      void invoke("hide_main_window");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => loadStatus(true), [loadStatus]);

  useSync(() => {
    void initLang();
    loadStatus(!status);
  });
  useSealChanged(() => loadStatus(false));

  if (!status && !statusError) {
    return (
      <main className={shell}>
        <div />
        <span className="text-sm text-ink-500 font-mono">
          {t("지갑 여는 중…", "Opening your wallet…")}
        </span>
        <div />
      </main>
    );
  }

  if (statusError) {
    return (
      <main className={shell}>
        <div />
        <p className="text-sm text-danger font-mono max-w-md text-center">
          {t("지갑 상태를 읽지 못했습니다: ", "Couldn't read wallet status: ")}
          {statusError}
        </p>
        <div />
      </main>
    );
  }

  if (status!.state !== "encrypted") {
    return (
      <SetupScreen
        status={status!}
        onDone={(address, backedUp) => {
          updateStatus({
            state: "encrypted",
            address,
            backed_up: backedUp,
            accounts: [{ index: 0, address, label: "" }],
            active: 0,
            accounts_verified: false,
          });
          loadStatus(false);
          notifySync();
        }}
      />
    );
  }

  return (
    <ProtectedWallet>
      <WalletScreen
        status={status!}
        onAccountsChange={updateStatus}
      />
    </ProtectedWallet>
  );
}

export default App;
