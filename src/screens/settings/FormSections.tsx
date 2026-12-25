// 설정 묶음 — 앱 · 네트워크 · 알림 · 보안. 결제는 PaySection, 정보는 AboutSection.

import { Bell, ChevronDown, Network, Power, ShieldCheck } from "lucide-react";
import { cn } from "@/lib/cn";
import { CHAINS, isLegacyArcChain, type ChainConfig } from "@/lib/chain";
import type { Settings } from "@/lib/types";
import { inputBase } from "@/components/ui";
import { t } from "@/lib/i18n";
import { FiatRow } from "./FiatRow";
import { LanguageRow, LockRow } from "./Rows";
import { RowGroup, Section, ToggleRow } from "./Section";
import { presetUrl, RPC_CUSTOM, rpcPresets, type BoolSettingKey } from "./settingsForm";

export function AppSection({
  autostart,
  dirty,
  fiat,
  onToggleAutostart,
}: {
  autostart: boolean | null;
  dirty: boolean;
  fiat: string | null | undefined;
  onToggleAutostart: () => void;
}) {
  return (
    <Section icon={<Power size={15} className="text-ok" />} title={t("앱", "App")}>
      <RowGroup first>
        <ToggleRow
          title={t("로그인 시 자동 시작", "Start at login")}
          checked={autostart ?? false}
          onToggle={onToggleAutostart}
        />
        <LanguageRow dirty={dirty} />
        <FiatRow key={fiat ?? "off"} initial={fiat} />
      </RowGroup>
    </Section>
  );
}

export function NetworkSection({
  s,
  currentChainId,
  chain,
  onSelectChain,
  onToggle,
}: {
  s: Settings;
  currentChainId: number | undefined;
  chain: ChainConfig;
  onSelectChain: (id: number) => void;
  onToggle: (key: BoolSettingKey) => void;
}) {
  return (
    <Section icon={<Network size={15} className="text-ok" />} title={t("네트워크", "Network")}>
      {isLegacyArcChain(currentChainId) && (
        <div className="mb-4 rounded-[var(--radius-control)] bg-danger-tint px-4 py-3">
          <p className="text-sm leading-relaxed text-ink-900">
            {t(
              "기존 설정이 지원 종료된 Arc 네트워크로 되어 있어 안전을 위해 Base Sepolia(테스트넷)로 동작 중입니다. 아래에서 Base 네트워크를 골라 저장하십시오. Arc에 남아 있는 자산은 기존 복구 문구로 Arc를 지원하는 신뢰할 수 있는 지갑에서 확인할 수 있으며, 여러 계정을 썼다면 기존 계정 주소가 일치하는지 확인하십시오. 복구 문구를 웹사이트나 AI 대화창에 입력하지 마십시오.",
              "Your saved settings still point to Arc, which is no longer supported, so Kura fell back safely to Base Sepolia (testnet). Pick a Base network below and save. Any funds left on Arc can be accessed with your existing recovery phrase in a trusted wallet that supports Arc — if you used multiple accounts, verify the derived account address matches. Never enter your recovery phrase on a website or in an AI chat.",
            )}
          </p>
        </div>
      )}
      <div className="grid grid-cols-2 gap-2.5">
        {CHAINS.map((c) => {
          const active = c.id === s.chain_id;
          const isMainnet = !c.testnet;
          return (
            <button
              key={c.id}
              type="button"
              aria-pressed={active}
              onClick={() => onSelectChain(c.id)}
              className={cn(
                "rounded-[var(--radius-control)] border px-3 py-3 text-sm transition-colors",
                active
                  ? isMainnet
                    ? "border-ok bg-ok-tint text-ok font-semibold"
                    : "border-ink-500 bg-surface text-ink-900 font-semibold"
                  : "border-line bg-bg text-ink-500 hover:border-ink-300 hover:text-ink-900",
              )}
            >
              <span className="inline-flex items-center justify-center gap-1.5">
                <span
                  aria-hidden
                  className={cn(
                    "w-1.5 h-1.5 shrink-0 rounded-full",
                    isMainnet ? "bg-ok" : "bg-ink-300",
                  )}
                />
                <span>{c.name}</span>
              </span>
              <span
                className={cn(
                  "block mt-0.5 text-sm font-normal",
                  active && isMainnet ? "text-ok/80" : "text-ink-500",
                )}
              >
                {c.testnet ? t("테스트용", "Testnet") : t("실제 자금", "Real funds")}
              </span>
            </button>
          );
        })}
      </div>
      {!chain.testnet && (
        <p className="mt-2.5 text-sm text-danger">{t("메인넷은 실제 자금이 오갑니다.", "Mainnet moves real funds.")}</p>
      )}

      {chain.erc8004 && (
        <RowGroup>
          <ToggleRow
            title={t("에이전트 신원 조회 (ERC-8004)", "Agent identity lookup (ERC-8004)")}
            desc={t(
              "상대의 에이전트 번호가 있으면 받는 주소·도메인을 온체인 기록과 대조해 승인 창에 표시합니다.",
              "When an agent ID is provided, compares recipient address and domain against on-chain records in the approval window.",
            )}
            checked={s.agent_lookup}
            onToggle={() => onToggle("agent_lookup")}
          />
        </RowGroup>
      )}
    </Section>
  );
}

export function NotifySection({ s, onToggle }: { s: Settings; onToggle: (key: BoolSettingKey) => void }) {
  return (
    <Section icon={<Bell size={15} className="text-ok" />} title={t("알림", "Notifications")}>
      <RowGroup first>
        <ToggleRow
          title={t("자동 승인 결제 완료", "Auto-approved payments")}
          desc={t(
            "자율 결제나 프로젝트 예산으로 자동 승인된 결제가 끝나면 알립니다.",
            "Notifies you when a payment approved by autopay or a project budget completes.",
          )}
          checked={s.notify_auto}
          onToggle={() => onToggle("notify_auto")}
        />
        {s.notify_auto && (
          <ToggleRow
            title={t("알림에 금액 표시 숨기기", "Hide amounts in notifications")}
            checked={s.notify_hide_amount}
            onToggle={() => onToggle("notify_hide_amount")}
          />
        )}
      </RowGroup>
    </Section>
  );
}

export function SecuritySection({
  s,
  chain,
  rpcCustom,
  onSetRpcCustom,
  onField,
  onToggle,
}: {
  s: Settings;
  chain: ChainConfig;
  rpcCustom: boolean;
  onSetRpcCustom: (v: boolean) => void;
  onField: (key: keyof Settings, value: string) => void;
  onToggle: (key: BoolSettingKey) => void;
}) {
  // 잠금은 자율 결제 세션에만 의미가 있어 자율 결제가 꺼져 있으면 흐리게 둔다.
  const autopayOff = !(Number(s.auto_approve_usdc) > 0 && Number(s.auto_daily_usdc) > 0);
  const presets = rpcPresets(chain);
  return (
    <Section icon={<ShieldCheck size={15} className="text-ok" />} title={t("보안", "Security")}>
      <div className={cn("transition-opacity duration-[var(--duration-base)]", autopayOff && "opacity-40")}>
        <RowGroup first>
          <LockRow value={s.auto_lock_mins} onChange={(v) => onField("auto_lock_mins", v)} />
          <ToggleRow
            title={t("자리 비우면 자동 잠금", "Lock when you step away")}
            desc={t(
              "다른 앱이나 화면으로 전환하면 자율 결제 세션을 즉시 잠급니다.",
              "Switching to another app or screen locks autopay right away.",
            )}
            checked={s.lock_on_blur}
            onToggle={() => onToggle("lock_on_blur")}
          />
        </RowGroup>
      </div>

      <p className="mt-7 text-md font-medium tracking-tight text-ink-900">{t("RPC 서버", "RPC server")}</p>
      <p className="mt-1.5 text-md win:text-md leading-relaxed text-ink-500">
        {t(
          "메인넷을 쓰거나 프라이버시가 중요하면 개인 전용 RPC 주소(Alchemy 등)를 입력해 주십시오.",
          "On mainnet or if privacy matters, enter a private RPC URL (such as Alchemy).",
        )}
      </p>
      <span className="relative mt-3.5 block">
        <select
          value={rpcCustom ? RPC_CUSTOM : presetUrl(s.rpc_url, chain)}
          aria-label={t("RPC 엔드포인트", "RPC endpoint")}
          onChange={(e) => {
            const v = e.target.value;
            if (v === RPC_CUSTOM) {
              onSetRpcCustom(true);
            } else {
              onSetRpcCustom(false);
              onField("rpc_url", v);
            }
          }}
          className={cn(inputBase, "appearance-none pr-10 text-md cursor-pointer")}
        >
          {presets.map((p) => (
            <option key={p.label} value={p.url}>
              {p.label}
            </option>
          ))}
          <option value={RPC_CUSTOM}>{t("직접 입력…", "Enter your own…")}</option>
        </select>
        <ChevronDown
          size={15}
          aria-hidden
          className="pointer-events-none absolute right-3.5 top-1/2 -translate-y-1/2 text-ink-500"
        />
      </span>
      {rpcCustom && (
        <input
          value={s.rpc_url}
          onChange={(e) => onField("rpc_url", e.target.value)}
          placeholder="https://…"
          spellCheck={false}
          autoCapitalize="off"
          className={cn(inputBase, "mt-2 font-mono text-sm")}
        />
      )}
    </Section>
  );
}
