// 설정 폼 상태·체인 전환·저장 및 자동 시작 토글 훅.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { chainFromId } from "@/lib/chain";
import { holdLangReload, t } from "@/lib/i18n";
import type { Settings } from "@/lib/types";
import { isWindow } from "@/lib/win";
import { cancelled, useSealContext } from "@/screens/wallet/useSeal";
import { settingsEdit } from "./settingsEdit";
import {
  isLimitField,
  limitsForChain,
  normalizeForm,
  presetUrl,
  rpcPresets,
  type BoolSettingKey,
} from "./settingsForm";

export type SettingsGroupId = "app" | "network" | "pay" | "notify" | "security" | "about";

export function useSettingsForm({
  current,
  onGuard,
  onSaved,
  onClose,
  onJumpGroup,
}: {
  current: Settings | null;
  onGuard?: (g: { busy: boolean; dirty: boolean }) => void;
  onSaved?: () => Promise<Settings | null>;
  onClose: () => void;
  onJumpGroup: (g: SettingsGroupId) => void;
}) {
  const { protectedEdit } = useSealContext();
  const [s, setS] = useState<Settings | null>(() => normalizeForm(current));
  const base = useRef<Settings | null>(current);
  const chainPicked = useRef(false);
  const rpcEdited = useRef(false);
  const [busy, setBusy] = useState(false);
  // 팝오버 저장 완료 후 0.5초 닫힘 대기 중에는 입력만 잠그고 탭 이탈 가드는 푼다.
  const [closing, setClosing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [rpcCustom, setRpcCustom] = useState<boolean>(() => {
    const c = chainFromId(current?.chain_id);
    return !rpcPresets(c).some((p) => p.url === presetUrl(current?.rpc_url, c));
  });
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const closed = useRef(false);

  useEffect(() => {
    onGuard?.({ busy, dirty });
  }, [busy, dirty, onGuard]);
  useEffect(() => () => onGuard?.({ busy: false, dirty: false }), [onGuard]);

  useEffect(() => {
    invoke<boolean>("get_autostart")
      .then(setAutostart)
      .catch(() => setAutostart(false));
  }, []);

  useEffect(() => {
    closed.current = false;
    return () => {
      closed.current = true;
      if (closeTimer.current) clearTimeout(closeTimer.current);
    };
  }, []);

  useEffect(() => (dirty ? holdLangReload() : undefined), [dirty]);

  function syncFrom(next: Settings) {
    base.current = next;
    chainPicked.current = false;
    rpcEdited.current = false;
    setS(normalizeForm(next));
    const c = chainFromId(next.chain_id);
    setRpcCustom(!rpcPresets(c).some((p) => p.url === presetUrl(next.rpc_url, c)));
  }

  useEffect(() => {
    if (current && s && !dirty && !busy && !closing && current !== base.current) syncFrom(current);
  }, [current, s, dirty, busy, closing]);

  useEffect(() => {
    if (current && !s) syncFrom(current);
  }, [current, s]);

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
      return { ...prev, chain_id: id, rpc_url, ...nextLimits, limits_by_chain: byChain };
    });
    setRpcCustom(false);
    setSaved(false);
    setDirty(true);
  }

  async function save() {
    if (!s || busy || closing) return;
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
        }, 1600);
      } else {
        setSaved(true);
        setDirty(false);
        setBusy(false);
        setClosing(true);
        onGuard?.({ busy: false, dirty: false });
        closeTimer.current = setTimeout(onClose, 500);
      }
    } catch (e) {
      if (closed.current) return;
      if (e !== cancelled) {
        const msg = String(e);
        setError(msg);
        if (isWindow) {
          const g: SettingsGroupId | null = /RPC|자동 잠금|auto-lock/i.test(msg)
            ? "security"
            : /자율|autopay|한도|limit/i.test(msg)
              ? "pay"
              : /네트워크|network|체인|chain/i.test(msg)
                ? "network"
                : null;
          if (g) onJumpGroup(g);
        }
      }
      setBusy(false);
    }
  }

  function close() {
    if (closeTimer.current) clearTimeout(closeTimer.current);
    onClose();
  }

  return {
    s,
    chain: chainFromId(s?.chain_id),
    busy: busy || closing,
    error,
    saved,
    dirty,
    rpcCustom,
    setRpcCustom,
    autostart,
    closed,
    toggleAutostart,
    field,
    toggle,
    selectChain,
    save,
    close,
  };
}
