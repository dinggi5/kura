// 설정 폼 상태·체인 전환·자율 결제 동기화·저장 및 자동 시작 토글 훅.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  deriveAutopayMode,
  deriveAutopayModes,
  firstAutopayError,
  isGlobalUsdcUnlimited,
  isPositiveUsdc,
  validateAutopayChain,
  type AutopayErrors,
  type AutopayMode,
} from "@/lib/autopay";
import { CHAINS, chainFromId } from "@/lib/chain";
import { holdLangReload, t } from "@/lib/i18n";
import type { ChainLimits, Settings } from "@/lib/types";
import { isWindow } from "@/lib/win";
import { cancelled, useSealContext } from "@/screens/wallet/useSeal";
import { settingsEdit } from "./settingsEdit";
import {
  isLimitField,
  LIMIT_FIELDS,
  limitsForChain,
  normalizeForm,
  presetUrl,
  rpcPresets,
  type BoolSettingKey,
} from "./settingsForm";

export type SettingsGroupId = "app" | "network" | "pay" | "notify" | "security" | "about";
export type AutopayTouched = { single: boolean; daily: boolean };

const UNTOUCHED: AutopayTouched = { single: false, daily: false };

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
  const [autopayByChain, setAutopayByChain] = useState<Record<string, AutopayMode>>(() =>
    deriveAutopayModes(normalizeForm(current), limitsForChain),
  );
  const autopayRef = useRef(autopayByChain);
  const [autopayTouched, setAutopayTouched] = useState<AutopayTouched>(UNTOUCHED);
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

  function setModes(next: Record<string, AutopayMode>) {
    autopayRef.current = next;
    setAutopayByChain(next);
  }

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
    const normalized = normalizeForm(next);
    setS(normalized);
    setModes(deriveAutopayModes(normalized, limitsForChain));
    setAutopayTouched(UNTOUCHED);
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

  function applyChainLimits(prev: Settings, cid: string, nextLimits: ChainLimits): Settings {
    return {
      ...prev,
      ...nextLimits,
      limits_by_chain: {
        ...(prev.limits_by_chain ?? {}),
        [cid]: nextLimits,
      },
    };
  }

  function field(key: keyof Settings, value: string) {
    if (key === "rpc_url") rpcEdited.current = true;
    setS((prev) => {
      if (!prev) return prev;
      if (isLimitField(key)) {
        const cid = String(chainFromId(prev.chain_id).id);
        const curLimits = limitsForChain(prev, prev.chain_id);
        const mode = autopayRef.current[cid] ?? deriveAutopayMode(curLimits);
        const nextLimits: ChainLimits = { ...curLimits, [key]: value };
        // 자율 결제가 전역 한도 동기화 상태면 USDC 전역 한도 수정 시 자율 한도도 함께 맞춘다.
        if (mode.enabled && !mode.custom) {
          if (key === "single_usdc") nextLimits.auto_approve_usdc = value;
          if (key === "daily_usdc") nextLimits.auto_daily_usdc = value;
        }
        return applyChainLimits(prev, cid, nextLimits);
      }
      return { ...prev, [key]: value };
    });
    setError(null);
    setSaved(false);
    setDirty(true);
  }

  function toggleAutopay() {
    if (!s) return;
    const cid = String(chainFromId(s.chain_id).id);
    const curLimits = limitsForChain(s, s.chain_id);
    const mode = autopayRef.current[cid] ?? deriveAutopayMode(curLimits);
    if (!mode.enabled) {
      // 테스트넷 무제한(0) 또는 유효하지 않은 전역 USDC 한도에서는 자율 결제 활성화를 막는다.
      if (
        isGlobalUsdcUnlimited(curLimits.single_usdc, curLimits.daily_usdc) ||
        !isPositiveUsdc(curLimits.single_usdc) ||
        !isPositiveUsdc(curLimits.daily_usdc)
      ) {
        return;
      }
      const nextLimits: ChainLimits = {
        ...curLimits,
        auto_approve_usdc: curLimits.single_usdc.trim(),
        auto_daily_usdc: curLimits.daily_usdc.trim(),
      };
      setModes({ ...autopayRef.current, [cid]: { enabled: true, custom: false } });
      setAutopayTouched(UNTOUCHED);
      setS((prev) => (prev ? applyChainLimits(prev, cid, nextLimits) : prev));
    } else {
      const nextLimits: ChainLimits = {
        ...curLimits,
        auto_approve_usdc: "0",
        auto_daily_usdc: "0",
      };
      setModes({ ...autopayRef.current, [cid]: { enabled: false, custom: false } });
      setAutopayTouched(UNTOUCHED);
      setS((prev) => (prev ? applyChainLimits(prev, cid, nextLimits) : prev));
    }
    setError(null);
    setSaved(false);
    setDirty(true);
  }

  function toggleAutopayCustom() {
    if (!s) return;
    const cid = String(chainFromId(s.chain_id).id);
    const curLimits = limitsForChain(s, s.chain_id);
    const mode = autopayRef.current[cid] ?? deriveAutopayMode(curLimits);
    if (!mode.enabled) return;

    if (!mode.custom) {
      setModes({ ...autopayRef.current, [cid]: { enabled: true, custom: true } });
      setAutopayTouched(UNTOUCHED);
      setError(null);
      return;
    }

    // 별도 소액 상한을 끄면 전역 한도와 동기화한다. 전역이 무제한(0)이면 전환을 막는다.
    if (
      isGlobalUsdcUnlimited(curLimits.single_usdc, curLimits.daily_usdc) ||
      !isPositiveUsdc(curLimits.single_usdc) ||
      !isPositiveUsdc(curLimits.daily_usdc)
    ) {
      return;
    }
    const nextSingle = curLimits.single_usdc.trim();
    const nextDaily = curLimits.daily_usdc.trim();
    const changed =
      curLimits.auto_approve_usdc !== nextSingle || curLimits.auto_daily_usdc !== nextDaily;
    setModes({ ...autopayRef.current, [cid]: { enabled: true, custom: false } });
    setAutopayTouched(UNTOUCHED);
    setError(null);
    if (changed) {
      const nextLimits: ChainLimits = {
        ...curLimits,
        auto_approve_usdc: nextSingle,
        auto_daily_usdc: nextDaily,
      };
      setS((prev) => (prev ? applyChainLimits(prev, cid, nextLimits) : prev));
      setSaved(false);
      setDirty(true);
    }
  }

  function touchAutopay(which: "single" | "daily") {
    setAutopayTouched((prev) => (prev[which] ? prev : { ...prev, [which]: true }));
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
    if (s && !autopayRef.current[String(next.id)]) {
      const nextLimits = s.limits_by_chain?.[String(next.id)] ?? limitsForChain(s, next.id);
      setModes({ ...autopayRef.current, [String(next.id)]: deriveAutopayMode(nextLimits) });
    }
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
    setAutopayTouched(UNTOUCHED);
    setRpcCustom(false);
    setError(null);
    setSaved(false);
    setDirty(true);
  }

  async function save() {
    if (!s || busy || closing) return;

    const activeCid = chainFromId(s.chain_id).id;
    const chainsToValidate = new Set<number>([activeCid]);
    if (base.current) {
      for (const c of CHAINS) {
        const after = limitsForChain(s, c.id);
        const before = limitsForChain(base.current, c.id);
        if (LIMIT_FIELDS.some((f) => after[f] !== before[f])) {
          chainsToValidate.add(c.id);
        }
      }
    } else {
      for (const c of CHAINS) chainsToValidate.add(c.id);
    }

    for (const cid of chainsToValidate) {
      const c = chainFromId(cid);
      const lim = limitsForChain(s, cid);
      const mode = autopayRef.current[String(cid)] ?? deriveAutopayMode(lim);
      const msg = firstAutopayError(validateAutopayChain(lim, mode, c.testnet));
      if (msg) {
        if (cid === activeCid) setAutopayTouched({ single: true, daily: true });
        setError(cid === activeCid ? msg : `${c.name}: ${msg}`);
        if (isWindow) onJumpGroup("pay");
        return;
      }
    }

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

  const chain = chainFromId(s?.chain_id);
  const activeLimits = s ? limitsForChain(s, s.chain_id) : null;
  const autopay: AutopayMode = activeLimits
    ? (autopayByChain[String(chain.id)] ?? deriveAutopayMode(activeLimits))
    : { enabled: false, custom: false };
  const autopayErrors: AutopayErrors = activeLimits
    ? validateAutopayChain(activeLimits, autopay, chain.testnet)
    : {};

  return {
    s,
    chain,
    autopay,
    autopayErrors,
    autopayTouched,
    busy: busy || closing,
    error,
    saved,
    dirty,
    rpcCustom,
    setRpcCustom,
    autostart,
    closed,
    toggleAutostart,
    toggleAutopay,
    toggleAutopayCustom,
    touchAutopay,
    field,
    toggle,
    selectChain,
    save,
    close,
  };
}
