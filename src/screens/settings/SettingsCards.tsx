// 설정 화면의 개별 설정 카드(한도, 자율 결제, 네트워크, RPC, 앱).

import { Gauge, Globe, Network, Power, Zap } from "lucide-react";
import { cn } from "@/lib/cn";
import { CHAINS, isLegacyArcChain, type ChainConfig } from "@/lib/chain";
import type { Settings, SpendView, TrustedAddrs } from "@/lib/types";
import { inputBase } from "@/components/ui";
import { t } from "@/lib/i18n";
import {
  LanguageRow,
  LimitGroup,
  presetUrl,
  RPC_CUSTOM,
  rpcPresets,
  RowGroup,
  Section,
  ToggleRow,
  UnitInput,
  type BoolSettingKey,
} from "./SettingsPrimitives";

export function LimitsSection({
  s,
  chain,
  spend,
  onField,
}: {
  s: Settings;
  chain: ChainConfig;
  spend: SpendView | null;
  onField: (key: keyof Settings, value: string) => void;
}) {
  return (
    <Section
      icon={<Gauge size={13} className="text-[var(--color-accent)]" />}
      title={t("한도", "Limits")}
      badge={chain.name}
      delay={0}
    >
      <p className="text-[13px] leading-relaxed text-[var(--color-ink-500)]">
        {t(
          "단일 거래·하루 누적 한도를 넘으면 송금을 막아줘요. AI의 큰 지출을 막기 위한 안전 장치예요.",
          "Anything over the per-payment or daily limit is blocked. This is the guardrail against a big spend by the AI.",
        )}
      </p>
      <p className="mt-1.5 text-[11px] text-[var(--color-ink-300)]">
        {chain.testnet
          ? t(
              "테스트넷에서는 0으로 두면 무제한이에요. 한도는 체인별로 따로 저장돼요.",
              "On testnet, 0 means no limit. Limits are saved separately per chain.",
            )
          : t(
              "메인넷에서는 0(무제한)으로 설정할 수 없어요. 한도는 체인별로 따로 저장돼요.",
              "0 (unlimited) isn't allowed on mainnet. Limits are saved separately per chain.",
            )}
      </p>

      <div className="mt-5 space-y-3">
        <LimitGroup
          token="USDC"
          single={s.single_usdc}
          daily={s.daily_usdc}
          onSingle={(v) => onField("single_usdc", v)}
          onDaily={(v) => onField("daily_usdc", v)}
          usedToday={spend?.usdc}
        />
        <LimitGroup
          token="ETH"
          single={s.single_eth}
          daily={s.daily_eth}
          onSingle={(v) => onField("single_eth", v)}
          onDaily={(v) => onField("daily_eth", v)}
          usedToday={spend?.eth}
        />
      </div>
    </Section>
  );
}

export function AutopaySection({
  s,
  trusted,
  onField,
  onToggle,
  onOpenTrusted,
}: {
  s: Settings;
  trusted: TrustedAddrs | null;
  onField: (key: keyof Settings, value: string) => void;
  onToggle: (key: BoolSettingKey) => void;
  onOpenTrusted: () => void;
}) {
  return (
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
          "한도를 0으로 두면 자율 결제가 꺼져요(항상 비번). 자율 한도와 신뢰 주소는 체인별로 따로 적용돼요.",
          "Set the limit to 0 to turn autopay off (always ask). The autopay limit and trusted addresses are kept per chain.",
        )}
      </p>

      <div className="mt-5 rounded-[var(--radius-card)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] px-4 py-4">
        <div className="grid grid-cols-2 gap-3">
          <UnitInput
            label={t("자율 한도", "Autopay limit")}
            unit="USDC"
            value={s.auto_approve_usdc}
            onChange={(v) => onField("auto_approve_usdc", v)}
          />
          <UnitInput
            label={t("자동 잠금", "Auto-lock")}
            unit={t("분", "min")}
            intOnly
            value={s.auto_lock_mins}
            onChange={(v) => onField("auto_lock_mins", v)}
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
          onToggle={() => onToggle("lock_on_blur")}
        />
        <ToggleRow
          title={t("자율 결제 알림", "Autopay notifications")}
          desc={t(
            "비번 없이 자동 승인된 결제를 macOS 알림으로 알려줘요.",
            "A macOS notification tells you about payments approved without your password.",
          )}
          checked={s.notify_auto}
          onToggle={() => onToggle("notify_auto")}
        />
        {s.notify_auto && (
          <ToggleRow
            title={t("알림에 금액 숨기기", "Hide amounts in notifications")}
            desc={t(
              "잠금 화면·화면 공유에 금액이 보이지 않게 「자율 결제」로만 알려줘요.",
              "Notifications say just “Autopay,” so amounts don't show on the lock screen or a shared screen.",
            )}
            checked={s.notify_hide_amount}
            onToggle={() => onToggle("notify_hide_amount")}
          />
        )}
        <ToggleRow
          title={t("신뢰 주소에만 자율 결제", "Autopay to trusted addresses only")}
          desc={t(
            "비번으로 승인한 적 있는 주소에만 자율 결제를 허용해요. 새 주소는 첫 결제만 비번이 필요해요.",
            "Autopay only goes to addresses you've approved with your password before. A new address needs your password once.",
          )}
          checked={s.auto_trusted_only}
          onToggle={() => onToggle("auto_trusted_only")}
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
            onClick={onOpenTrusted}
            disabled={!trusted || trusted.addrs.length === 0}
            className="shrink-0 text-[12px] text-[var(--color-accent)] disabled:text-[var(--color-ink-300)] hover:underline transition-colors"
          >
            {t("주소 보기", "View")}
          </button>
        </div>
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
    <Section
      icon={<Network size={13} className="text-[var(--color-accent)]" />}
      title={t("네트워크", "Network")}
      delay={0.08}
    >
      <p className="text-[13px] leading-relaxed text-[var(--color-ink-500)]">
        {t(
          "잔액·결제가 이뤄지는 블록체인이에요. 메인넷은 실제 자금이 오가고, 테스트넷은 가짜 코인으로 연습해요. 한도·사용액·내역·신뢰 주소는 모두 체인별로 따로 적용돼요.",
          "The blockchain your balance and payments live on. Mainnet moves real funds; the testnet is practice with fake coins. Limits, spending, history, and trusted addresses are all kept per chain.",
        )}
      </p>
      {isLegacyArcChain(currentChainId) && (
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
              onClick={() => onSelectChain(c.id)}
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
            onToggle={() => onToggle("agent_lookup")}
          />
        </RowGroup>
      )}
    </Section>
  );
}

export function RpcSection({
  s,
  chain,
  rpcCustom,
  onSetRpcCustom,
  onField,
}: {
  s: Settings;
  chain: ChainConfig;
  rpcCustom: boolean;
  onSetRpcCustom: (v: boolean) => void;
  onField: (key: keyof Settings, value: string) => void;
}) {
  const presets = rpcPresets(chain);
  return (
    <Section icon={<Globe size={13} className="text-[var(--color-accent)]" />} title={t("RPC 서버", "RPC server")} delay={0.12}>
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
            onSetRpcCustom(true);
          } else {
            onSetRpcCustom(false);
            onField("rpc_url", v);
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
          onChange={(e) => onField("rpc_url", e.target.value)}
          placeholder="https://…"
          spellCheck={false}
          autoCapitalize="off"
          className={cn(inputBase, "mt-2 font-mono text-[12px]")}
        />
      )}
    </Section>
  );
}

export function AppSection({
  autostart,
  dirty,
  onToggleAutostart,
}: {
  autostart: boolean | null;
  dirty: boolean;
  onToggleAutostart: () => void;
}) {
  return (
    <Section icon={<Power size={13} className="text-[var(--color-accent)]" />} title={t("앱", "App")} delay={0.16}>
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
          onToggle={onToggleAutostart}
        />
        <LanguageRow dirty={dirty} />
      </RowGroup>
    </Section>
  );
}
