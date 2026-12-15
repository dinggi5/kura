// 설정 화면 — 한도·자율 결제·신뢰 주소·네트워크·RPC·앱·정보.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { AnimatePresence, motion } from "framer-motion";
import {
  ArrowUpCircle,
  Check,
  ExternalLink,
  Gauge,
  Globe,
  Info,
  Loader2,
  Network,
  Power,
  RefreshCw,
  Settings as SettingsIcon,
  ShieldCheck,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import { cn } from "@/lib/cn";
import { CHAINS, chainFromId, isLegacyArcChain, isSupportedChainId, type ChainConfig } from "@/lib/chain";
import { fmtAmount, fmtExact, shortenAddress } from "@/lib/format";
import { GITHUB_URL } from "@/lib/helpContent";
import type { Settings, SpendView, TrustedAddrs } from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import { cardBase, enter, inputBase, modalCard, modalOverlay, primaryBtn, shell, Switch } from "@/components/ui";
import { chooseLang, holdLangReload, lang, t, type Lang } from "@/lib/i18n";

const RPC_CUSTOM = "__custom__";

type BoolSettingKey =
  | "lock_on_blur"
  | "notify_auto"
  | "notify_hide_amount"
  | "auto_trusted_only"
  | "agent_lookup";

// 공식 RPC 는 빈 문자열로 저장해 체인 전환 시 해당 체인의 기본 RPC 를 따르게 한다.
function rpcPresets(chain: ChainConfig): { label: string; url: string }[] {
  return [
    { label: t(`${chain.name} 공식`, `${chain.name} official`), url: "" },
    { label: t("PublicNode (로그 없음 표방)", "PublicNode (claims no logs)"), url: chain.publicNode },
  ];
}

// 기본 RPC URL 이 명시된 기존 설정을 공식 프리셋("")으로 정규화한다.
function presetUrl(rpc: string | undefined, chain: ChainConfig): string {
  return !rpc || rpc === chain.defaultRpc ? "" : rpc;
}

// 지원 종료 체인이 저장돼 있으면 표시용으로 Base Sepolia 를 선택한다.
function normalizeForm(settings: Settings | null): Settings | null {
  if (!settings || isSupportedChainId(settings.chain_id)) return settings;
  return { ...settings, chain_id: chainFromId(settings.chain_id).id };
}

export function SettingsScreen({
  current,
  spend,
  update,
  onClose,
}: {
  current: Settings | null;
  spend: SpendView | null;
  update: UpdateHook;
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

  // 미편집 상태에서 다른 창이 설정을 저장했으면 폼과 RPC 모드를 동기화한다.
  useEffect(() => {
    if (current && s && !dirty && !busy && current !== base.current) {
      base.current = current;
      chainPicked.current = false;
      rpcEdited.current = false;
      setS(normalizeForm(current));
      const c = chainFromId(current.chain_id);
      setRpcCustom(!rpcPresets(c).some((p) => p.url === presetUrl(current.rpc_url, c)));
    }
  }, [current, s, dirty, busy]);

  useEffect(() => {
    if (current && !s) {
      base.current = current;
      chainPicked.current = false;
      rpcEdited.current = false;
      setS(normalizeForm(current));
      const c = chainFromId(current.chain_id);
      setRpcCustom(!rpcPresets(c).some((p) => p.url === presetUrl(current.rpc_url, c)));
    }
  }, [current, s]);

  const chain = chainFromId(s?.chain_id);
  const presets = rpcPresets(chain);

  function field(key: keyof Settings, value: string) {
    if (key === "rpc_url") rpcEdited.current = true;
    setS((prev) => (prev ? { ...prev, [key]: value } : prev));
    setSaved(false);
    setDirty(true);
  }

  function toggle(key: BoolSettingKey) {
    setS((prev) => (prev ? { ...prev, [key]: !prev[key] } : prev));
    setSaved(false);
    setDirty(true);
  }

  // 체인 전환 시 프리셋(공식/PublicNode)은 새 체인으로 재매핑하고 커스텀 URL 은 공식으로 초기화한다.
  function selectChain(id: number) {
    const next = chainFromId(id);
    chainPicked.current = true;
    rpcEdited.current = false;
    setS((prev) => {
      if (!prev) return prev;
      const rpc_url = rpcCustom
        ? ""
        : presetUrl(prev.rpc_url, chain) === chain.publicNode
          ? next.publicNode
          : "";
      return { ...prev, chain_id: id, rpc_url };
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
      const changed = (Object.keys(s) as (keyof Settings)[]).filter((k) => {
        if (!from) return true;
        if (k === "chain_id" && !isSupportedChainId(from.chain_id)) {
          // 표시용 정규화만 된 상태는 네트워크 변경으로 보지 않아 백엔드 드리프트 검사를 유지한다.
          return chainPicked.current;
        }
        if (k === "rpc_url") {
          // 체인 전환에 따른 자동 매핑은 직접 편집으로 보지 않는다(실제 체인 변경 시 백엔드가 폼 RPC 를 반영).
          return rpcEdited.current && (chainPicked.current || s.rpc_url !== from.rpc_url);
        }
        return s[k] !== from[k];
      });
      await invoke("save_settings_edit", {
        form: s,
        changed,
        baseChainId: from?.chain_id ?? s.chain_id,
      });
      if (closed.current) return;
      setSaved(true);
      setDirty(false);
      // busy 를 유지해 자동 닫기 대기 0.5초 동안 폼 입력을 잠근다.
      closeTimer.current = setTimeout(onClose, 500);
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
    <main className={shell}>
      <div className="w-full max-w-md flex flex-col gap-3">
        <header className="flex items-center justify-between text-[12px] text-[var(--color-ink-500)]">
          <span className="flex items-center gap-2">
            <SettingsIcon size={12} className="text-[var(--color-accent)]" />
            {t("설정", "Settings")}
          </span>
          <button
            type="button"
            onClick={close}
            disabled={busy}
            className="hover:text-[var(--color-ink-900)] dark:hover:text-[#E8E5DD] transition-colors disabled:opacity-40 disabled:pointer-events-none"
          >
            {t("닫기", "Close")}
          </button>
        </header>

        {!s ? (
          <motion.section {...enter} className={cn(cardBase, "px-6 py-10")}>
            <div className="flex flex-col items-center">
              <Loader2 size={24} className="animate-spin text-[var(--color-accent)]" />
              <p className="mt-3 text-[13px] text-[var(--color-ink-500)]">
                {t("설정 불러오는 중…", "Loading settings…")}
              </p>
            </div>
          </motion.section>
        ) : (
          <fieldset disabled={busy} className="flex flex-col gap-3 border-0 p-0 m-0 min-w-0">
            <Section
              icon={<Gauge size={13} className="text-[var(--color-accent)]" />}
              title={t("한도", "Limits")}
              delay={0}
            >
              <p className="text-[13px] leading-relaxed text-[var(--color-ink-500)]">
                {t(
                  "단일 거래·하루 누적 한도를 넘으면 송금을 막아줘요. AI의 큰 지출을 막기 위한 안전 장치예요.",
                  "Anything over the per-payment or daily limit is blocked. This is the guardrail against a big spend by the AI.",
                )}
              </p>
              <p className="mt-1.5 text-[11px] text-[var(--color-ink-300)]">
                {t("0으로 두면 무제한이에요.", "Leave a limit at 0 for no limit.")}
              </p>

              <div className="mt-5 space-y-3">
                <LimitGroup
                  token="USDC"
                  single={s.single_usdc}
                  daily={s.daily_usdc}
                  onSingle={(v) => field("single_usdc", v)}
                  onDaily={(v) => field("daily_usdc", v)}
                  usedToday={spend?.usdc}
                />
                <LimitGroup
                  token="ETH"
                  single={s.single_eth}
                  daily={s.daily_eth}
                  onSingle={(v) => field("single_eth", v)}
                  onDaily={(v) => field("daily_eth", v)}
                  usedToday={spend?.eth}
                  frac={5}
                />
              </div>
            </Section>

            <Section
              icon={<Zap size={13} className="text-[var(--color-accent)]" />}
              title={t("자율 결제", "Autopay")}
              delay={0.04}
            >
              <p className="text-[13px] leading-relaxed text-[var(--color-ink-500)]">
                {t(
                  "이 금액 이하의 AI 결제 요청은, 세션을 잠금 해제해 두면 비번 없이 자동 승인돼요. 넘는 금액은 항상 비번을 받아요.",
                  "With the session unlocked, AI payments at or under this amount go through without your password. Anything larger always asks.",
                )}
              </p>
              <p className="mt-1.5 text-[11px] text-[var(--color-ink-300)]">
                {t(
                  "한도를 0으로 두면 자율 결제가 꺼져요(항상 비번). 단일·하루 한도는 그대로 함께 적용돼요.",
                  "Set the limit to 0 to turn autopay off (always ask). The per-payment and daily limits still apply on top.",
                )}
              </p>

              <div className="mt-5 rounded-[var(--radius-card)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] px-4 py-4">
                <div className="grid grid-cols-2 gap-3">
                  <UnitInput
                    label={t("자율 한도", "Autopay limit")}
                    unit="USDC"
                    value={s.auto_approve_usdc}
                    onChange={(v) => field("auto_approve_usdc", v)}
                  />
                  <UnitInput
                    label={t("자동 잠금", "Auto-lock")}
                    unit={t("분", "min")}
                    intOnly
                    value={s.auto_lock_mins}
                    onChange={(v) => field("auto_lock_mins", v)}
                  />
                </div>
                <p className="mt-2.5 text-[11px] text-[var(--color-ink-300)]">
                  {t(
                    "유휴 시간이 지나면 자동으로 다시 잠겨요. 0이면 유휴 잠금 안 함(앱 종료·긴급 잠금 시엔 항상 잠김).",
                    "The session locks itself after this much idle time. 0 means no idle lock (quitting the app or the emergency lock still locks it).",
                  )}
                </p>
              </div>

              <RowGroup>
                <ToggleRow
                  title={t("자리 비우면 자동 잠금", "Lock when you step away")}
                  desc={t(
                    "다른 앱으로 전환하거나 화면이 잠기면 세션을 즉시 잠가요.",
                    "Switching to another app or locking your screen locks the session at once.",
                  )}
                  checked={s.lock_on_blur}
                  onToggle={() => toggle("lock_on_blur")}
                />
                <ToggleRow
                  title={t("자율 결제 알림", "Autopay notifications")}
                  desc={t(
                    "비번 없이 자동 승인된 결제를 macOS 알림으로 알려줘요.",
                    "A macOS notification tells you about payments approved without your password.",
                  )}
                  checked={s.notify_auto}
                  onToggle={() => toggle("notify_auto")}
                />
                {s.notify_auto && (
                  <ToggleRow
                    title={t("알림에 금액 숨기기", "Hide amounts in notifications")}
                    desc={t(
                      "잠금 화면·화면 공유에 금액이 보이지 않게 「자율 결제」로만 알려줘요.",
                      "Notifications say just “Autopay,” so amounts don't show on the lock screen or a shared screen.",
                    )}
                    checked={s.notify_hide_amount}
                    onToggle={() => toggle("notify_hide_amount")}
                  />
                )}
                <ToggleRow
                  title={t("신뢰 주소에만 자율 결제", "Autopay to trusted addresses only")}
                  desc={t(
                    "비번으로 승인한 적 있는 주소에만 자율 결제를 허용해요. 새 주소는 첫 결제만 비번이 필요해요.",
                    "Autopay only goes to addresses you've approved with your password before. A new address needs your password once.",
                  )}
                  checked={s.auto_trusted_only}
                  onToggle={() => toggle("auto_trusted_only")}
                />
                <div className="flex items-center justify-between px-4 py-3.5">
                  <div className="min-w-0 pr-3">
                    <p className="text-[13px] tracking-tight">{t("신뢰 주소", "Trusted addresses")}</p>
                    <p className="mt-0.5 text-[11px] leading-snug text-[var(--color-ink-300)]">
                      {trusted === null
                        ? t("불러오는 중…", "Loading…")
                        : trusted.addrs.length === 0
                          ? t(
                              "아직 없어요 — 비번으로 승인하면 자동으로 학습돼요.",
                              "None yet — approving with your password adds one.",
                            )
                          : t(`${trusted.addrs.length}개 학습됨`, `${trusted.addrs.length} learned`)}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => {
                      setTrustedError(null);
                      setShowTrusted(true);
                    }}
                    disabled={!trusted || trusted.addrs.length === 0}
                    className="shrink-0 text-[12px] text-[var(--color-accent)] disabled:text-[var(--color-ink-300)] hover:underline transition-colors"
                  >
                    {t("주소 보기", "View")}
                  </button>
                </div>
              </RowGroup>
            </Section>

            <Section
              icon={<Network size={13} className="text-[var(--color-accent)]" />}
              title={t("네트워크", "Network")}
              delay={0.08}
            >
              <p className="text-[13px] leading-relaxed text-[var(--color-ink-500)]">
                {t(
                  "잔액·결제가 이뤄지는 블록체인이에요. 메인넷은 실제 자금이 오가고, 테스트넷은 가짜 코인으로 연습해요. 사용액·내역·신뢰 주소는 체인별로 따로, 한도는 모든 체인에 같이 적용돼요.",
                  "The blockchain your balance and payments live on. Mainnet moves real funds; the testnet is practice with fake coins. Spending, history, and trusted addresses are kept per chain; limits apply to every chain.",
                )}
              </p>
              {isLegacyArcChain(current?.chain_id) && (
                <div className="mt-3 rounded-[var(--radius-card)] border border-amber-500/30 bg-amber-500/5 px-3.5 py-2.5">
                  <p className="text-[11px] leading-relaxed text-amber-700 dark:text-amber-400">
                    {t(
                      "기존 설정이 지원 종료된 Arc 네트워크로 되어 있어 안전을 위해 Base Sepolia(테스트넷)로 동작 중이에요. 아래에서 Base 네트워크를 골라 저장하세요. Arc에 남아 있는 자산은 기존 복구 문구로 Arc를 지원하는 신뢰할 수 있는 지갑에서 확인할 수 있으며, 여러 계정을 썼다면 기존 계정 주소가 일치하는지 확인하세요. 복구 문구를 웹사이트나 AI 대화창에 입력하지 마세요.",
                      "Your saved settings still point to Arc, which is no longer supported, so Kura fell back safely to Base Sepolia (testnet). Pick a Base network below and save. Any funds left on Arc can be accessed with your existing recovery phrase in a trusted wallet that supports Arc — if you used multiple accounts, verify the derived account address matches. Never enter your recovery phrase on a website or in an AI chat.",
                    )}
                  </p>
                </div>
              )}
              <div className="mt-4 grid grid-cols-2 gap-2">
                {CHAINS.map((c) => {
                  const active = c.id === s.chain_id;
                  return (
                    <button
                      key={c.id}
                      type="button"
                      onClick={() => selectChain(c.id)}
                      className={cn(
                        "rounded-[var(--radius-card)] border px-2 py-3 text-[12px] tracking-tight transition-colors",
                        active
                          ? "border-[var(--color-accent)] bg-[var(--color-accent)]/10 text-[var(--color-accent)] font-medium"
                          : "border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] text-[var(--color-ink-500)] hover:border-[var(--color-ink-300)]",
                      )}
                    >
                      {c.name}
                      <span className="block mt-0.5 text-[10px] text-[var(--color-ink-300)]">
                        {c.testnet ? t("연습용", "Practice") : t("실제 자금", "Real funds")}
                      </span>
                    </button>
                  );
                })}
              </div>
              {chain.testnet ? (
                <p className="mt-2.5 text-[11px] text-[var(--color-ink-300)]">
                  {t("바꾼 뒤 저장을 누르면 적용돼요.", "Press save to apply the change.")}
                </p>
              ) : (
                <div className="mt-2.5 rounded-[var(--radius-card)] border border-amber-500/30 bg-amber-500/5 px-3.5 py-2.5">
                  <p className="text-[11px] leading-relaxed text-amber-600 dark:text-amber-500">
                    {t(
                      "메인넷은 실제 USDC·ETH가 오가요. 운영 예산만 소액 충전하고, 위의 한도를 확인해 두세요. 바꾼 뒤 저장을 누르면 적용돼요.",
                      "Mainnet moves real USDC and ETH. Top up only what the agent needs, and check your limits above. Press save to apply the change.",
                    )}
                  </p>
                </div>
              )}

              {chain.erc8004 && (
                <RowGroup>
                  <ToggleRow
                    title={t("에이전트 신원 조회 (ERC-8004)", "Agent identity lookup (ERC-8004)")}
                    desc={t(
                      "AI가 상대의 에이전트 번호를 알려주면, 받는 주소·도메인이 온체인 기록과 같은지 대조해 승인 창에 알려줘요. 쓰던 RPC로 읽기만 하고, 상대 웹사이트에는 접속하지 않아요.",
                      "When the AI knows the other side's agent number, Kura checks whether the address and domain match the on-chain record and says so in the approval window. It only reads over your existing RPC — it never visits their website.",
                    )}
                    checked={s.agent_lookup}
                    onToggle={() => toggle("agent_lookup")}
                  />
                </RowGroup>
              )}
            </Section>

            <Section
              icon={<Globe size={13} className="text-[var(--color-accent)]" />}
              title={t("RPC 서버", "RPC server")}
              delay={0.12}
            >
              <p className="text-[13px] leading-relaxed text-[var(--color-ink-500)]">
                {t(
                  "잔액 조회·송금에 쓰는 서버예요. 공개 RPC는 내 IP와 지갑 주소를 볼 수 있어요. 프라이버시가 중요하면 본인 키 엔드포인트(Alchemy/노드 등)를 직접 넣으세요.",
                  "The server used to read balances and send payments. A public RPC can see your IP and wallet address. If that matters to you, paste your own endpoint (Alchemy, your own node, and so on).",
                )}
              </p>
              <select
                value={rpcCustom ? RPC_CUSTOM : presetUrl(s.rpc_url, chain)}
                onChange={(e) => {
                  const v = e.target.value;
                  if (v === RPC_CUSTOM) {
                    setRpcCustom(true);
                  } else {
                    setRpcCustom(false);
                    field("rpc_url", v);
                  }
                }}
                className={cn(inputBase, "mt-4 text-[13px]")}
              >
                {presets.map((p) => (
                  <option key={p.label} value={p.url}>
                    {p.label}
                  </option>
                ))}
                <option value={RPC_CUSTOM}>{t("직접 입력…", "Enter your own…")}</option>
              </select>
              {rpcCustom && (
                <input
                  value={s.rpc_url}
                  onChange={(e) => field("rpc_url", e.target.value)}
                  placeholder="https://…"
                  spellCheck={false}
                  autoCapitalize="off"
                  className={cn(inputBase, "mt-2 font-mono text-[12px]")}
                />
              )}
            </Section>

            <Section
              icon={<Power size={13} className="text-[var(--color-accent)]" />}
              title={t("앱", "App")}
              delay={0.16}
            >
              <p className="text-[13px] leading-relaxed text-[var(--color-ink-500)]">
                {t(
                  "창을 닫아도 앱은 종료되지 않고 백그라운드에서 결제 요청을 받아요. 완전히 끄려면 ⌘Q를 누르세요.",
                  "Closing the window doesn't quit Kura — it keeps taking payment requests in the background. Press ⌘Q to quit for real.",
                )}
              </p>
              <RowGroup>
                <ToggleRow
                  title={t("로그인 시 자동 시작", "Start at login")}
                  desc={t(
                    "Mac에 로그인하면 지갑이 자동으로 켜져요. 끄고 켜는 즉시 적용돼요.",
                    "The wallet opens when you log in to your Mac. This applies the moment you flip it.",
                  )}
                  checked={autostart ?? false}
                  onToggle={toggleAutostart}
                />
                <LanguageRow dirty={dirty} />
              </RowGroup>
            </Section>

            {error && <p className="text-[12px] text-red-500 font-mono break-all">{error}</p>}

            <button type="button" onClick={save} disabled={busy} className={cn(primaryBtn, "mt-2")}>
              {saved ? (
                <Check size={15} />
              ) : busy ? (
                <Loader2 size={15} className="animate-spin" />
              ) : null}
              {saved ? t("저장됨", "Saved") : t("저장하고 닫기", "Save and close")}
            </button>
          </fieldset>
        )}

        {/* 정보 카드는 설정 로드 실패 시에도 표시되도록 폼 분기 밖에 둔다. */}
        <AboutSection update={update} autoCheck={current?.auto_check_update ?? false} />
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
    </main>
  );
}

function Section({
  icon,
  title,
  delay = 0,
  children,
}: {
  icon: ReactNode;
  title: string;
  delay?: number;
  children: ReactNode;
}) {
  return (
    <motion.section
      {...enter}
      transition={{ ...enter.transition, delay }}
      className={cn(cardBase, "px-6 py-5")}
    >
      <div className="flex items-center gap-1.5">
        {icon}
        <span className="text-[13px] tracking-tight">{title}</span>
      </div>
      <div className="mt-3">{children}</div>
    </motion.section>
  );
}

function AboutSection({ update, autoCheck }: { update: UpdateHook; autoCheck: boolean }) {
  const [version, setVersion] = useState<string | null>(null);
  const [autoCheckOn, setAutoCheckOn] = useState(autoCheck);

  useEffect(() => {
    let alive = true;
    getVersion()
      .then((v) => alive && setVersion(v))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => setAutoCheckOn(autoCheck), [autoCheck]);

  async function toggleAutoCheck() {
    const next = !autoCheckOn;
    setAutoCheckOn(next);
    try {
      await invoke("set_auto_check_update", { enabled: next });
    } catch {
      setAutoCheckOn(!next);
    }
  }

  return (
    <Section icon={<Info size={13} className="text-[var(--color-accent)]" />} title={t("정보", "About")} delay={0.2}>
      <div className="flex items-baseline justify-between">
        <span className="text-[13px] tracking-tight">Kura</span>
        <span className="num font-mono text-[11px] text-[var(--color-ink-300)]">
          {version ? `v${version}` : "—"}
        </span>
      </div>

      <UpdateBlock update={update} autoCheckOn={autoCheckOn} onToggleAutoCheck={toggleAutoCheck} />

      <p className="mt-3 text-[13px] leading-relaxed text-[var(--color-ink-500)]">
        {t(
          "Kura는 소스 코드가 MIT 라이선스로 공개돼 있어요. 열쇠와 돈을 다루는 코드를 직접 읽어 확인하고, 직접 빌드해서 쓸 수 있어요.",
          "Kura's source is public under the MIT license. You can read the code that handles your key and your money, and build it yourself.",
        )}
      </p>
      <p className="mt-1.5 text-[11px] leading-snug text-[var(--color-ink-300)]">
        {t(
          <>
            지갑 키·설정·거래 내역은 이 컴퓨터의 <span className="font-mono">~/.jigap</span>{" "}
            폴더에만 저장돼요. 잔액을 확인하고 송금할 때만 위에서 고른 RPC 서버로 요청이 나가요 —
            그쪽은 내 주소를 볼 수 있고, 보낸 거래는 공개 블록체인에 남아요.
          </>,
          <>
            Your key, settings, and history stay in the <span className="font-mono">~/.jigap</span>{" "}
            folder on this computer. Requests only leave for the RPC server you picked above, to read
            balances and send payments — that server can see your address, and payments you send stay
            on a public blockchain.
          </>,
        )}
      </p>

      <div className="mt-4 flex items-center justify-between">
        <button
          type="button"
          onClick={() => openUrl(GITHUB_URL).catch(() => {})}
          className="inline-flex items-center gap-1.5 text-[12px] text-[var(--color-accent)] hover:underline transition-colors"
        >
          <ExternalLink size={12} />
          {t("소스 코드 보기", "Read the source")}
        </button>
        <span className="text-[11px] text-[var(--color-ink-300)]">{t("MIT 라이선스", "MIT license")}</span>
      </div>
      {/* Pretendard OFL 1.1 라이선스 고지(전문은 fonts/LICENSE-Pretendard.txt 동봉) */}
      <p className="mt-3 text-[10px] text-[var(--color-ink-300)]">
        {t("글꼴 Pretendard — SIL Open Font License 1.1", "Pretendard typeface — SIL Open Font License 1.1")}
      </p>
    </Section>
  );
}

function TrustedAddrsModal({
  chainName,
  addrs,
  error,
  onRevoke,
  onClose,
}: {
  chainName: string;
  addrs: string[];
  error: string | null;
  onRevoke: (addr: string) => Promise<void>;
  onClose: () => void;
}) {
  const [confirming, setConfirming] = useState<string | null>(null);
  useEffect(() => {
    setConfirming(null);
  }, [chainName]);

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      onClick={onClose}
      className={modalOverlay}
    >
      <motion.section
        initial={{ scale: 0.9, opacity: 0, y: 12 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.95, opacity: 0 }}
        transition={{ type: "spring", stiffness: 340, damping: 24 }}
        onClick={(e) => e.stopPropagation()}
        className={cn(modalCard, "px-7 py-6")}
      >
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[11px] tracking-[0.04em] text-[var(--color-accent)]">
            <ShieldCheck size={13} />
            {t(`신뢰 주소 · ${chainName}`, `Trusted addresses · ${chainName}`)}
          </span>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("닫기", "Close")}
            className="p-1 text-[var(--color-ink-300)] hover:text-[var(--color-ink-900)] dark:hover:text-[#E8E5DD] transition-colors"
          >
            <X size={14} />
          </button>
        </div>
        <p className="mt-3 text-[12px] leading-relaxed text-[var(--color-ink-500)]">
          {t(
            "비번으로 승인하면 자동으로 학습돼요. 철회하면 다음 결제 때 다시 비번을 받아요.",
            "Approving with your password adds an address here. Remove one and the next payment to it asks again.",
          )}
        </p>
        {error && <p className="mt-2.5 text-[11px] leading-snug text-red-500">{error}</p>}

        {addrs.length === 0 ? (
          <p className="mt-5 mb-1 text-[12px] text-[var(--color-ink-300)]">
            {t(
              "학습된 신뢰 주소가 없어요. 비번으로 승인하면 자동으로 추가돼요.",
              "No trusted addresses on this network. Approving with your password adds them.",
            )}
          </p>
        ) : (
          <ul className="mt-4 max-h-72 overflow-y-auto space-y-0.5 -mx-2">
            {addrs.map((addr) => (
              <li
                key={addr}
                className="flex items-center justify-between gap-2 rounded-lg px-2 py-2 hover:bg-[var(--color-ivory-200)] dark:hover:bg-[var(--color-night-700)]/50 transition-colors"
              >
                <span className="num font-mono text-[12px] text-[var(--color-ink-500)]" title={addr}>
                  {shortenAddress(addr)}
                </span>
                {confirming === addr ? (
                  <span className="flex items-center gap-2 shrink-0">
                    <span className="text-[11px] text-[var(--color-ink-500)]">{t("철회할까요?", "Remove it?")}</span>
                    <button
                      type="button"
                      onClick={() => {
                        setConfirming(null);
                        void onRevoke(addr);
                      }}
                      className="text-[11px] font-medium text-red-500 hover:underline"
                    >
                      {t("철회", "Remove")}
                    </button>
                    <button
                      type="button"
                      onClick={() => setConfirming(null)}
                      className="text-[11px] text-[var(--color-ink-300)] hover:underline"
                    >
                      {t("취소", "Cancel")}
                    </button>
                  </span>
                ) : (
                  <button
                    type="button"
                    onClick={() => setConfirming(addr)}
                    aria-label={t(
                      `${shortenAddress(addr)} 철회`,
                      `Remove ${shortenAddress(addr)}`,
                    )}
                    title={t("신뢰 주소에서 철회", "Remove from trusted addresses")}
                    className="shrink-0 p-1 rounded-md text-[var(--color-ink-300)] hover:text-red-500 transition-colors"
                  >
                    <Trash2 size={13} />
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </motion.section>
    </motion.div>
  );
}

/** 업데이트 확인·설치 승인 블록(설치는 사용자 클릭 시에만 실행). */
function UpdateBlock({
  update,
  autoCheckOn,
  onToggleAutoCheck,
}: {
  update: UpdateHook;
  autoCheckOn: boolean;
  onToggleAutoCheck: () => void;
}) {
  const { info, checking, installing, progress, error, upToDate } = update;
  const pct =
    progress && progress.total
      ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100))
      : null;

  return (
    <div className="mt-4 rounded-[var(--radius-card)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] px-4 py-3.5">
      {installing ? (
        <div>
          <p className="flex items-center gap-2 text-[13px] tracking-tight">
            <Loader2 size={13} className="animate-spin text-[var(--color-accent)]" />
            {t("업데이트 설치 중…", "Installing the update…")}
          </p>
          <div className="mt-2.5 h-1 w-full overflow-hidden rounded-full bg-[var(--color-ivory-400)] dark:bg-[var(--color-night-700)]">
            <div
              className={cn(
                "h-full bg-[var(--color-accent)] transition-[width] duration-[var(--duration-base)]",
                pct === null && "animate-pulse w-1/3",
              )}
              style={pct === null ? undefined : { width: `${pct}%` }}
            />
          </div>
          <p className="mt-2 text-[11px] text-[var(--color-ink-300)]">
            {pct === null
              ? t(
                  `${fmtBytes(progress?.downloaded ?? 0)} 받는 중`,
                  `${fmtBytes(progress?.downloaded ?? 0)} downloaded`,
                )
              : `${pct}% · ${fmtBytes(progress?.downloaded ?? 0)}`}
            {" — "}
            {t("끝나면 앱이 저절로 다시 시작돼요.", "Kura restarts itself when it's done.")}
          </p>
        </div>
      ) : info ? (
        <div>
          <div className="flex items-baseline justify-between gap-3">
            <p className="text-[13px] tracking-tight">
              {t(
                <>
                  새 버전 <span className="num font-mono">{info.version}</span>
                </>,
                <>
                  Version <span className="num font-mono">{info.version}</span> is available
                </>,
              )}
            </p>
            <span className="num font-mono text-[11px] text-[var(--color-ink-300)]">
              {t(`지금 ${info.current_version}`, `now ${info.current_version}`)}
            </span>
          </div>
          {info.notes && (
            <p className="mt-2 whitespace-pre-wrap text-[11px] leading-snug text-[var(--color-ink-500)]">
              {info.notes}
            </p>
          )}
          <button
            type="button"
            onClick={() => void update.install()}
            className={cn(primaryBtn, "mt-3 h-9 text-[13px]")}
          >
            <ArrowUpCircle size={14} />
            {t("지금 설치하고 다시 시작", "Install now and restart")}
          </button>
        </div>
      ) : (
        <div className="flex items-center justify-between gap-3">
          <p className="min-w-0 text-[12px] text-[var(--color-ink-500)]">
            {checking
              ? t("확인 중…", "Checking…")
              : upToDate
                ? t("최신 버전이에요.", "You're on the latest version.")
                : t("업데이트를 확인할 수 있어요.", "You can check for an update.")}
          </p>
          <button
            type="button"
            onClick={() => void update.check()}
            disabled={checking}
            className={cn(
              "shrink-0 inline-flex items-center gap-1.5 h-8 px-3 rounded-[var(--radius-pill)]",
              "text-[12px] tracking-tight",
              "border border-[var(--color-ivory-400)] dark:border-[var(--color-night-700)]",
              "hover:border-[var(--color-accent)] disabled:opacity-40",
              "transition-colors duration-[var(--duration-base)]",
            )}
          >
            <RefreshCw size={12} className={cn(checking && "animate-spin")} />
            {t("업데이트 확인", "Check now")}
          </button>
        </div>
      )}

      {error && <p className="mt-2 text-[11px] leading-snug text-red-500">{error}</p>}

      <div className="mt-3 flex items-center justify-between gap-3 border-t border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] pt-3">
        <div className="min-w-0 pr-1">
          <p className="text-[12px] tracking-tight">{t("시작할 때 확인", "Check at startup")}</p>
          <p className="mt-0.5 text-[11px] leading-snug text-[var(--color-ink-300)]">
            {t(
              "앱을 켤 때 새 버전이 있는지 깃허브에 물어봐요(현재 버전과 IP가 그쪽에 남아요).",
              "On launch, Kura asks GitHub whether a new version exists (your current version and IP show up there).",
            )}
          </p>
        </div>
        <Switch
          checked={autoCheckOn}
          onToggle={onToggleAutoCheck}
          label={t("시작할 때 확인", "Check at startup")}
        />
      </div>
    </div>
  );
}

function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

function RowGroup({ children }: { children: ReactNode }) {
  return (
    <div
      className={cn(
        "mt-4 rounded-[var(--radius-card)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)]",
        "divide-y divide-[var(--color-ivory-300)] dark:divide-[var(--color-night-700)]",
      )}
    >
      {children}
    </div>
  );
}

function ToggleRow({
  title,
  desc,
  checked,
  onToggle,
}: {
  title: string;
  desc: string;
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <div className="flex items-center justify-between px-4 py-3.5">
      <div className="min-w-0 pr-3">
        <p className="text-[13px] tracking-tight">{title}</p>
        <p className="mt-0.5 text-[11px] leading-snug text-[var(--color-ink-300)]">{desc}</p>
      </div>
      <Switch checked={checked} onToggle={onToggle} label={title} />
    </div>
  );
}

/** 언어 선택 행 — 앱 관리 필드이므로 선택 즉시 저장·리로드한다. */
function LanguageRow({ dirty }: { dirty: boolean }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const current = lang();

  function pick(next: Lang) {
    if (next === current || busy || dirty) return;
    setBusy(true);
    setFailed(false);
    chooseLang(next).catch(() => {
      setBusy(false);
      setFailed(true);
    });
  }

  return (
    <div className="flex items-center justify-between px-4 py-3.5">
      <div className="min-w-0 pr-3">
        <p className="text-[13px] tracking-tight">{t("언어", "Language")}</p>
        <p
          className={cn(
            "mt-0.5 text-[11px] leading-snug",
            failed ? "text-red-500/90" : "text-[var(--color-ink-300)]",
          )}
        >
          {failed
            ? t("언어를 저장하지 못했어요. 그대로 뒀어요.", "Couldn't save the language, so nothing changed.")
            : dirty
              ? t(
                  "저장 안 한 변경이 있어요. 먼저 저장한 뒤에 바꿔주세요.",
                  "You have unsaved changes. Save them first, then switch.",
                )
              : t("고르면 창이 새 언어로 다시 열려요.", "Picking one reopens the window in that language.")}
        </p>
      </div>
      <div className="shrink-0 flex gap-1 p-1 rounded-[var(--radius-pill)] bg-[var(--color-ivory-200)] dark:bg-[var(--color-night-900)]">
        {(
          [
            { code: "ko", label: "한국어" },
            { code: "en", label: "English" },
          ] as { code: Lang; label: string }[]
        ).map((o) => (
          <button
            key={o.code}
            type="button"
            onClick={() => pick(o.code)}
            aria-pressed={o.code === current}
            disabled={dirty}
            className={cn(
              "h-7 px-3 rounded-[var(--radius-pill)] text-[12px] tracking-tight",
              "transition-colors duration-[var(--duration-base)]",
              "disabled:opacity-40 disabled:cursor-not-allowed",
              o.code === current
                ? "bg-[var(--color-ivory-50)] dark:bg-[var(--color-night-700)] text-[var(--color-ink-900)] dark:text-[#E8E5DD] shadow-[var(--shadow-soft)]"
                : "text-[var(--color-ink-500)] hover:text-[var(--color-ink-700)]",
            )}
          >
            {o.label}
          </button>
        ))}
      </div>
    </div>
  );
}

function UnitInput({
  label,
  unit,
  value,
  onChange,
  intOnly = false,
}: {
  label: string;
  unit: string;
  value: string;
  onChange: (v: string) => void;
  intOnly?: boolean;
}) {
  return (
    <label className="block">
      <span className="text-[11px] text-[var(--color-ink-500)]">{label}</span>
      <span className="relative block mt-1.5">
        <input
          value={value}
          onChange={(e) => onChange(e.target.value)}
          inputMode={intOnly ? "numeric" : "decimal"}
          className={cn(inputBase, "num text-[14px] pr-14")}
        />
        <span
          aria-hidden
          className="pointer-events-none absolute right-3.5 top-1/2 -translate-y-1/2 text-[11px] text-[var(--color-ink-300)]"
        >
          {unit}
        </span>
      </span>
    </label>
  );
}

function LimitGroup({
  token,
  single,
  daily,
  onSingle,
  onDaily,
  usedToday,
  frac = 2,
}: {
  token: string;
  single: string;
  daily: string;
  onSingle: (v: string) => void;
  onDaily: (v: string) => void;
  usedToday: string | undefined;
  frac?: number;
}) {
  const used = token === "ETH" ? fmtAmount(usedToday, frac) : fmtExact(usedToday);
  return (
    <div className="rounded-[var(--radius-card)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] px-4 py-4">
      <div className="flex items-center justify-between">
        <span className="text-[13px] tracking-tight">{token}</span>
        <span className="text-[11px] text-[var(--color-ink-300)] num">
          {t(`오늘 ${used} 사용`, `${used} used today`)}
        </span>
      </div>
      <div className="mt-3 grid grid-cols-2 gap-3">
        <UnitInput
          label={t("단일 거래 한도", "Per payment")}
          unit={token}
          value={single}
          onChange={onSingle}
        />
        <UnitInput
          label={t("하루 누적 한도", "Per day")}
          unit={token}
          value={daily}
          onChange={onDaily}
        />
      </div>
    </div>
  );
}
