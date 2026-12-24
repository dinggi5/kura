// 설정 묶음 — 앱 · 네트워크 · 알림 · 보안. 결제는 PaySection, 정보는 AboutSection.

import { Bell, ChevronDown, Network, Power, ShieldCheck } from "lucide-react";
import { cn } from "@/lib/cn";
import { CHAINS, isLegacyArcChain, type ChainConfig } from "@/lib/chain";
import type { Settings } from "@/lib/types";
import { inputBase } from "@/components/ui";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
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
      <p className="text-sm leading-relaxed text-ink-500">
        {t(
          "창을 닫아도 앱은 종료되지 않고 백그라운드에서 결제 요청을 받습니다. 완전히 끄려면 ⌘Q를 누르십시오.",
          "Closing the window doesn't quit Kura — it keeps taking payment requests in the background. Press ⌘Q to quit for real.",
        )}
      </p>
      <RowGroup>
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
          return (
            <button
              key={c.id}
              type="button"
              aria-pressed={active}
              onClick={() => onSelectChain(c.id)}
              className={cn(
                "rounded-[var(--radius-control)] px-3 py-3.5 text-md tracking-tight transition-colors",
                active
                  ? "bg-ok-tint text-ink-900 font-semibold ring-1 ring-inset ring-ok"
                  : isWindow
                    ? "bg-surface text-ink-700 hover:bg-surface-hover"
                    : "bg-bg text-ink-700 hover:bg-surface-hover",
              )}
            >
              {c.name}
              <span className={cn("block mt-0.5 text-sm font-normal", active ? "text-ink-700" : "text-ink-500")}>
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
              "AI가 상대의 에이전트 번호를 알려 주면, 받는 주소·도메인이 온체인 기록과 같은지 대조해 승인 창에 알려 줍니다. 쓰던 RPC로 읽기만 하고 상대 웹사이트에는 접속하지 않습니다.",
              "When the AI knows the other side's agent number, Kura checks whether the address and domain match the on-chain record and says so in the approval window. It only reads over your existing RPC — it never visits their website.",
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
              "다른 앱이나 다른 화면으로 넘어가면 자율 결제를 바로 잠급니다.",
              "Switching to another app or another screen locks autopay right away.",
            )}
            checked={s.lock_on_blur}
            onToggle={() => onToggle("lock_on_blur")}
          />
        </RowGroup>
      </div>

      <p className="mt-7 text-md font-medium tracking-tight text-ink-900">{t("RPC 서버", "RPC server")}</p>
      <p className="mt-1.5 text-sm leading-relaxed text-ink-500">
        {t(
          "메인넷을 쓰거나 프라이버시가 중요하면 개인 전용(프라이빗) RPC 주소(Alchemy 등)를 입력해 주십시오.",
          "On mainnet or if privacy matters, enter a private RPC URL (such as Alchemy).",
        )}
      </p>
      <span className="relative mt-3 block">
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
