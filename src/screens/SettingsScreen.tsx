// 설정 화면 — 한도·자율 결제·신뢰 주소·네트워크·RPC·앱·정보 폼 상태 관리 및 저장.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AnimatePresence, motion } from "framer-motion";
import { Check, Loader2, Settings as SettingsIcon } from "lucide-react";
import { cn } from "@/lib/cn";
import { CHAINS, chainFromId, isSupportedChainId } from "@/lib/chain";
import type { Settings, SpendView, TrustedAddrs } from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import { cardBase, enter, primaryBtn } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { holdLangReload, t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { AboutSection } from "@/screens/settings/AboutSection";
import {
  AppSection,
  AutopaySection,
  LimitsSection,
  NetworkSection,
  RpcSection,
} from "@/screens/settings/SettingsCards";
import {
  LIMIT_FIELDS,
  isLimitField,
  limitsForChain,
  normalizeForm,
  presetUrl,
  rpcPresets,
  type BoolSettingKey,
} from "@/screens/settings/SettingsPrimitives";
import { TrustedAddrsModal } from "@/screens/settings/TrustedAddrsModal";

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
  onSaved?: (fresh?: Settings | null) => void;
  onClose: () => void;
}) {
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
  const [trusted, setTrusted] = useState<TrustedAddrs | null>(null);
  const [trustedError, setTrustedError] = useState<string | null>(null);
  const [showTrusted, setShowTrusted] = useState(false);
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const closed = useRef(false);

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

  // 신뢰 주소는 체인별 파일이므로 활성 체인 변경 시 재조회한다.
  const currentChainId = current?.chain_id;
  useEffect(() => {
    let active = true;
    invoke<TrustedAddrs>("get_trusted_addrs")
      .then((res) => {
        if (!active) return;
        setTrusted(res);
      })
      .catch(() => {
        if (!active) return;
        setTrusted({ chain_id: chainFromId(currentChainId).id, addrs: [] });
      });
    return () => {
      active = false;
    };
  }, [currentChainId]);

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

  async function revokeTrusted(addr: string) {
    if (!trusted) return;
    setTrustedError(null);
    try {
      const updated = await invoke<TrustedAddrs>("remove_trusted_addr", {
        to: addr,
        chainId: trusted.chain_id,
      });
      if (!closed.current) setTrusted(updated);
    } catch (e) {
      if (closed.current) return;
      setTrustedError(String(e));
      invoke<TrustedAddrs>("get_trusted_addrs")
        .then((fresh) => {
          if (!closed.current) setTrusted(fresh);
        })
        .catch(() => {});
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
      const from = base.current;
      const changed: string[] = [];
      for (const k of Object.keys(s) as (keyof Settings)[]) {
        if (k === "limits_by_chain" || isLimitField(k)) continue;
        if (!from) {
          changed.push(k);
          continue;
        }
        if (k === "chain_id" && !isSupportedChainId(from.chain_id)) {
          // 표시용 정규화만 된 상태는 네트워크 변경으로 보지 않아 백엔드 드리프트 검사를 유지한다.
          if (chainPicked.current) changed.push(k);
          continue;
        }
        if (k === "rpc_url") {
          // 체인 전환에 따른 자동 매핑은 직접 편집으로 보지 않는다(실제 체인 변경 시 백엔드가 폼 RPC 를 반영).
          if (rpcEdited.current && (chainPicked.current || s.rpc_url !== from.rpc_url)) {
            changed.push(k);
          }
          continue;
        }
        if (s[k] !== from[k]) changed.push(k);
      }
      for (const c of CHAINS) {
        const after = limitsForChain(s, c.id);
        const before = from ? limitsForChain(from, c.id) : null;
        for (const f of LIMIT_FIELDS) {
          if (!before || after[f] !== before[f]) {
            changed.push(`limits:${c.id}:${f}`);
          }
        }
      }
      await invoke("save_settings_edit", {
        form: s,
        changed,
        baseChainId: from?.chain_id ?? s.chain_id,
      });
      if (closed.current) return;
      if (isWindow) {
        const fresh = await invoke<Settings>("get_settings").catch(() => null);
        if (closed.current) return;
        if (fresh) syncFrom(fresh);
        setSaved(true);
        setDirty(false);
        setBusy(false);
        onSaved?.(fresh);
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
      setError(String(e));
      setBusy(false);
    }
  }

  function close() {
    closed.current = true;
    if (closeTimer.current) clearTimeout(closeTimer.current);
    onClose();
  }

  return (
    <>
      <div inert={showTrusted ? true : undefined}>
      <SubPageShell
        icon={<SettingsIcon size={isWindow ? 18 : 13} />}
        title={t("설정", "Settings")}
        onClose={isWindow ? undefined : close}
        closeDisabled={busy}
      >
        <div className={cn("w-full flex flex-col", isWindow ? "gap-10" : "gap-3.5")}>
          {!s ? (
            <motion.section {...enter} className={cn(!isWindow && cn(cardBase, "px-6 py-10"), isWindow && "py-12")}>
              <div className="flex flex-col items-center">
                <Loader2 size={24} className="animate-spin text-ok" />
                <p className="mt-3 text-md text-ink-500">
                  {t("설정 불러오는 중…", "Loading settings…")}
                </p>
              </div>
            </motion.section>
          ) : (
            <fieldset
              disabled={busy}
              className={cn("flex flex-col border-0 p-0 m-0 min-w-0", isWindow ? "gap-10" : "gap-3.5")}
            >
              <LimitsSection
                s={s}
                chain={chain}
                spend={chain.id === chainFromId(current?.chain_id).id ? spend : null}
                onField={field}
              />
              <AutopaySection
                s={s}
                trusted={trusted}
                onField={field}
                onToggle={toggle}
                onOpenTrusted={() => {
                  setTrustedError(null);
                  setShowTrusted(true);
                }}
              />
              <NetworkSection
                s={s}
                currentChainId={current?.chain_id}
                chain={chain}
                onSelectChain={selectChain}
                onToggle={toggle}
              />
              <RpcSection
                s={s}
                chain={chain}
                rpcCustom={rpcCustom}
                onSetRpcCustom={setRpcCustom}
                onField={field}
              />
              <AppSection autostart={autostart} dirty={dirty} onToggleAutostart={toggleAutostart} />

              {error && <p className="text-sm text-danger font-mono break-all">{error}</p>}

              <button type="button" onClick={save} disabled={busy} className={cn(primaryBtn, "mt-1")}>
                {saved ? (
                  <Check size={15} />
                ) : busy ? (
                  <Loader2 size={15} className="animate-spin" />
                ) : null}
                {saved
                  ? t("저장됨", "Saved")
                  : isWindow
                    ? t("저장", "Save")
                    : t("저장하고 닫기", "Save and close")}
              </button>
            </fieldset>
          )}

          {/* 정보 섹션은 설정 로드 실패 시에도 표시되도록 폼 분기 밖에 둔다. */}
          <AboutSection update={update} autoCheck={current?.auto_check_update ?? false} />
        </div>
      </SubPageShell>
      </div>

      <AnimatePresence>
        {showTrusted && trusted && (
          <TrustedAddrsModal
            chainName={chainFromId(trusted.chain_id).name}
            addrs={trusted.addrs}
            error={trustedError}
            onRevoke={revokeTrusted}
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
