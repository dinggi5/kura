// 설정 화면 — 앱 · 네트워크 · 결제 · 알림 · 보안 · 정보 묶음의 폼 상태 관리 및 저장.
// 큰 창은 왼쪽 묶음 목록에서 고른 하나만, 팝오버는 묶음 카드를 차례로 쌓는다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AnimatePresence, motion } from "framer-motion";
import { Check, Loader2, Settings as SettingsIcon } from "lucide-react";
import { cn } from "@/lib/cn";
import { chainFromId } from "@/lib/chain";
import { cancelled, useSealContext } from "./wallet/useSeal";
import { settingsEdit } from "./settings/settingsEdit";
import type { Settings, SpendView } from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import { cardBase, enter, primaryBtn } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { holdLangReload, t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { AboutSection } from "@/screens/settings/AboutSection";
import { AppSection, NetworkSection, NotifySection, SecuritySection } from "@/screens/settings/FormSections";
import { PaySection } from "@/screens/settings/PaySection";
import { NavCtx } from "@/screens/settings/Section";
import {
  isLimitField,
  limitsForChain,
  normalizeForm,
  presetUrl,
  rpcPresets,
  type BoolSettingKey,
} from "@/screens/settings/settingsForm";
import { AddressBookModal } from "@/screens/settings/AddressBookModal";
import { useTrustedAddrs } from "@/screens/settings/useTrustedAddrs";
import { RailItem, RailPage } from "@/components/RailPage";

/** 큰 창 왼쪽 목록의 묶음. 이름은 각 Section 제목과 같아야 그 묶음만 그려진다. */
type GroupId = "app" | "network" | "pay" | "notify" | "security" | "about";

export function SettingsScreen({
  current,
  spend,
  update,
  onBusyChange,
  onModalOpenChange,
  onSaved,
  onClose,
}: {
  current: Settings | null;
  spend: SpendView | null;
  update: UpdateHook;
  onBusyChange?: (busy: boolean) => void;
  onModalOpenChange?: (open: boolean) => void;
  onSaved?: () => Promise<Settings | null>;
  onClose: () => void;
}) {
  const { protectedEdit } = useSealContext();
  const [s, setS] = useState<Settings | null>(() => normalizeForm(current));
  // 다중 창 동시 편집 시 수정한 필드만 병합하기 위한 원본 스냅샷.
  const base = useRef<Settings | null>(current);
  // 지원 종료 체인의 표시용 정규화와 사용자의 명시적 네트워크 선택을 구분한다.
  const chainPicked = useRef(false);
  // 체인 전환 시 자동 재매핑된 RPC 와 사용자의 직접 RPC 편집을 구분한다.
  const rpcEdited = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [rpcCustom, setRpcCustom] = useState<boolean>(() => {
    const c = chainFromId(current?.chain_id);
    return !rpcPresets(c).some((p) => p.url === presetUrl(current?.rpc_url, c));
  });
  const [showTrusted, setShowTrusted] = useState(false);
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const closed = useRef(false);
  const {
    trusted,
    error: trustedError,
    setError: setTrustedError,
    revoke: revokeTrusted,
    revokeSeller: revokeTrustedSeller,
  } = useTrustedAddrs(current?.chain_id, closed);
  const [navId, setNavId] = useState<GroupId>("app");

  useEffect(() => {
    onBusyChange?.(busy);
  }, [busy, onBusyChange]);
  useEffect(() => () => onBusyChange?.(false), [onBusyChange]);
  useEffect(() => {
    onModalOpenChange?.(showTrusted);
  }, [showTrusted, onModalOpenChange]);
  useEffect(() => () => onModalOpenChange?.(false), [onModalOpenChange]);

  useEffect(() => {
    invoke<boolean>("get_autostart")
      .then(setAutostart)
      .catch(() => setAutostart(false));
  }, []);

  // 언마운트 시 닫힘 표시와 타이머 정리(StrictMode 재마운트 시 false 로 복원).
  useEffect(() => {
    closed.current = false;
    return () => {
      closed.current = true;
      if (closeTimer.current) clearTimeout(closeTimer.current);
    };
  }, []);

  async function toggleAutostart() {
    if (autostart === null) return;
    const next = !autostart;
    setAutostart(next);
    try {
      await invoke("set_autostart", { enabled: next });
    } catch {
      setAutostart(!next);
    }
  }

  // 미저장 변경이 있는 동안 다른 창의 언어 변경으로 창이 리로드되지 않게 보류한다.
  useEffect(() => (dirty ? holdLangReload() : undefined), [dirty]);

  function syncFrom(next: Settings) {
    base.current = next;
    chainPicked.current = false;
    rpcEdited.current = false;
    setS(normalizeForm(next));
    const c = chainFromId(next.chain_id);
    setRpcCustom(!rpcPresets(c).some((p) => p.url === presetUrl(next.rpc_url, c)));
  }

  // 미편집 상태에서 다른 창이 설정을 저장했으면 폼과 RPC 모드를 동기화한다.
  useEffect(() => {
    if (current && s && !dirty && !busy && current !== base.current) syncFrom(current);
  }, [current, s, dirty, busy]);

  useEffect(() => {
    if (current && !s) syncFrom(current);
  }, [current, s]);

  const chain = chainFromId(s?.chain_id);

  function field(key: keyof Settings, value: string) {
    if (key === "rpc_url") rpcEdited.current = true;
    setS((prev) => {
      if (!prev) return prev;
      if (isLimitField(key)) {
        const cid = String(chainFromId(prev.chain_id).id);
        const curLimits = limitsForChain(prev, prev.chain_id);
        return {
          ...prev,
          [key]: value,
          limits_by_chain: {
            ...(prev.limits_by_chain ?? {}),
            [cid]: { ...curLimits, [key]: value },
          },
        };
      }
      return { ...prev, [key]: value };
    });
    setSaved(false);
    setDirty(true);
  }

  function toggle(key: BoolSettingKey) {
    setS((prev) => (prev ? { ...prev, [key]: !prev[key] } : prev));
    setSaved(false);
    setDirty(true);
  }

  // 체인 전환 시 현재 체인 한도를 맵에 보관하고 새 체인 한도를 불러오며, RPC 프리셋을 재매핑한다.
  function selectChain(id: number) {
    const next = chainFromId(id);
    chainPicked.current = true;
    rpcEdited.current = false;
    setS((prev) => {
      if (!prev) return prev;
      const prevChain = chainFromId(prev.chain_id);
      const rpc_url = rpcCustom
        ? ""
        : presetUrl(prev.rpc_url, prevChain) === prevChain.publicNode
          ? next.publicNode
          : "";
      const byChain = {
        ...(prev.limits_by_chain ?? {}),
        [String(prevChain.id)]: limitsForChain(prev, prevChain.id),
      };
      const nextLimits = byChain[String(next.id)] ?? limitsForChain(prev, next.id);
      byChain[String(next.id)] = nextLimits;
      return {
        ...prev,
        chain_id: id,
        rpc_url,
        ...nextLimits,
        limits_by_chain: byChain,
      };
    });
    setRpcCustom(false);
    setSaved(false);
    setDirty(true);
  }

  async function save() {
    if (!s) return;
    setBusy(true);
    setError(null);
    try {
      if (base.current) {
        const edit = settingsEdit(s, base.current, chainPicked.current, rpcEdited.current);
        await protectedEdit("save_settings_edit", { edit }, t("설정 변경 저장", "Save settings changes"));
      } else {
        await protectedEdit("set_settings", { settings: s }, t("설정 저장", "Save settings"));
      }
      if (closed.current) return;
      if (isWindow) {
        const fresh = onSaved ? await onSaved() : null;
        if (closed.current) return;
        if (fresh) syncFrom(fresh);
        setSaved(true);
        setDirty(false);
        setBusy(false);
        if (closeTimer.current) clearTimeout(closeTimer.current);
        closeTimer.current = setTimeout(() => {
          if (!closed.current) setSaved(false);
        }, 1800);
      } else {
        setSaved(true);
        setDirty(false);
        // busy 를 유지해 자동 닫기 대기 0.5초 동안 폼 입력을 잠근다.
        closeTimer.current = setTimeout(onClose, 500);
      }
    } catch (e) {
      if (closed.current) return;
      if (e !== cancelled) {
        const msg = String(e);
        setError(msg);
        // 큰 창은 한 묶음만 보이므로 오류가 가리키는 칸이 숨은 묶음에 있으면 그 묶음으로 옮긴다.
        if (isWindow) {
          const g: GroupId | null = /RPC|자동 잠금|auto-lock/i.test(msg)
            ? "security"
            : /자율|autopay|한도|limit/i.test(msg)
              ? "pay"
              : /네트워크|network|체인|chain/i.test(msg)
                ? "network"
                : null;
          if (g) setNavId(g);
        }
      }
      setBusy(false);
    }
  }

  function close() {
    closed.current = true;
    if (closeTimer.current) clearTimeout(closeTimer.current);
    onClose();
  }

  const groups: { id: GroupId; label: string }[] = [
    { id: "app", label: t("앱", "App") },
    { id: "network", label: t("네트워크", "Network") },
    { id: "pay", label: t("결제", "Payments") },
    { id: "notify", label: t("알림", "Notifications") },
    { id: "security", label: t("보안", "Security") },
    { id: "about", label: t("정보", "About") },
  ];
  const active = groups.find((g) => g.id === navId) ?? groups[0];
  const aboutInWindow = isWindow && navId === "about";

  const saveBar = (
    <>
      {error && <p className="text-sm text-danger font-mono break-all">{error}</p>}
      <button
        type="button"
        onClick={save}
        disabled={busy || (isWindow && !dirty)}
        className={cn(primaryBtn, isWindow ? "mt-8 w-auto self-start px-6" : "mt-1")}
      >
        {saved ? <Check size={15} /> : busy ? <Loader2 size={15} className="animate-spin" /> : null}
        {saved
          ? t("저장됨", "Saved")
          : isWindow
            ? t("저장하기", "Save")
            : t("저장하고 닫기", "Save and close")}
      </button>
    </>
  );

  const body = (
    <>
      {!s ? (
        <motion.section {...enter} className={cn(!isWindow && cn(cardBase, "px-6 py-10"), isWindow && "py-12")}>
          <div className="flex flex-col items-center">
            <Loader2 size={24} className="animate-spin text-ok" />
            <p className="mt-3 text-md text-ink-500">{t("설정 불러오는 중…", "Loading settings…")}</p>
          </div>
        </motion.section>
      ) : (
        <fieldset disabled={busy} className={cn("flex flex-col border-0 p-0 m-0 min-w-0", !isWindow && "gap-3.5")}>
          <AppSection autostart={autostart} dirty={dirty} fiat={current?.fiat} onToggleAutostart={toggleAutostart} />
          <NetworkSection
            s={s}
            currentChainId={current?.chain_id}
            chain={chain}
            onSelectChain={selectChain}
            onToggle={toggle}
          />
          <PaySection
            s={s}
            chain={chain}
            spend={chain.id === chainFromId(current?.chain_id).id ? spend : null}
            trusted={trusted}
            onField={field}
            onToggle={toggle}
            onOpenAddressBook={() => {
              setTrustedError(null);
              setShowTrusted(true);
            }}
          />
          <NotifySection s={s} onToggle={toggle} />
          <SecuritySection
            s={s}
            chain={chain}
            rpcCustom={rpcCustom}
            onSetRpcCustom={setRpcCustom}
            onField={field}
            onToggle={toggle}
          />
          {!aboutInWindow && saveBar}
        </fieldset>
      )}

      {/* 정보 묶음은 설정 로드 실패 시에도 보이도록 폼 분기 밖에 둔다. */}
      <AboutSection update={update} autoCheck={current?.auto_check_update ?? false} />
      {aboutInWindow && s && (dirty || error) && <div className="flex flex-col">{saveBar}</div>}
    </>
  );

  return (
    <>
      <div inert={showTrusted ? true : undefined}>
        {isWindow ? (
          <NavCtx.Provider value={active.label}>
            <RailPage
              title={t("설정", "Settings")}
              nav={
                <ul className="flex flex-col gap-0.5">
                  {groups.map((g) => (
                    <li key={g.id}>
                      <RailItem on={navId === g.id} onClick={() => setNavId(g.id)}>
                        {g.label}
                      </RailItem>
                    </li>
                  ))}
                </ul>
              }
            >
              {body}
            </RailPage>
          </NavCtx.Provider>
        ) : (
          <SubPageShell
            icon={<SettingsIcon size={13} />}
            title={t("설정", "Settings")}
            onClose={close}
            closeDisabled={busy}
          >
            <div className="w-full flex flex-col gap-3.5">{body}</div>
          </SubPageShell>
        )}
      </div>

      <AnimatePresence>
        {showTrusted && trusted && (
          <AddressBookModal
            chainName={chainFromId(trusted.chain_id).name}
            trustedAddrs={trusted.addrs}
            trustedSellers={trusted.sellers}
            error={trustedError}
            setError={setTrustedError}
            onRevoke={revokeTrusted}
            onRevokeSeller={revokeTrustedSeller}
            onClose={() => {
              setTrustedError(null);
              setShowTrusted(false);
            }}
          />
        )}
      </AnimatePresence>
    </>
  );
}
