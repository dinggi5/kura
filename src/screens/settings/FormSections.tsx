// 설정 묶음 — 앱 · 네트워크 · 알림 · 보안. 결제는 PaySection, 정보는 AboutSection.

import { Bell, ChevronDown, Network, Power, ShieldCheck } from "lucide-react";
import { isAutopayActive } from "@/lib/autopay";
import { cn } from "@/lib/cn";
import { BASE_MAINNET, BASE_SEPOLIA, isLegacyArcChain, type ChainConfig } from "@/lib/chain";
import { fmtAmount } from "@/lib/format";
import { useHelpHints } from "@/lib/helpHints";
import type { Settings } from "@/lib/types";
import type { VaultLoadState } from "@/lib/vaultTypes";
import { inputBase, secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { FiatRow } from "./FiatRow";
import { LanguageRow, LockRow, Segmented } from "./Rows";
import { Row, RowGroup, Section, ToggleRow } from "./Section";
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
  const [helpHints, setHelpHints] = useHelpHints();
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
        <ToggleRow
          title={t("도움말 표시", "Show help hints")}
          desc={t(
            "온체인 금고·AI 연결 화면에 간단한 설명과 도움말 링크를 표시합니다.",
            "Show brief explanations and help links on Vault and Connect AI screens.",
          )}
          checked={helpHints}
          onToggle={() => setHelpHints(!helpHints)}
        />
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
              "기존 설정이 지원 종료된 Arc 네트워크로 되어 있어 안전을 위해 Base 테스트넷으로 동작 중입니다. 아래에서 Base 네트워크를 골라 저장하십시오. Arc에 남아 있는 자산은 기존 복구 문구로 Arc를 지원하는 신뢰할 수 있는 지갑에서 확인할 수 있으며, 여러 계정을 썼다면 기존 계정 주소가 일치하는지 확인하십시오. 복구 문구를 웹사이트나 AI 대화창에 입력하지 마십시오.",
              "Your saved settings still point to Arc, which is no longer supported, so Kura fell back safely to Base Testnet. Pick a Base network below and save. Any funds left on Arc can be accessed with your existing recovery phrase in a trusted wallet that supports Arc — if you used multiple accounts, verify the derived account address matches. Never enter your recovery phrase on a website or in an AI chat.",
            )}
          </p>
        </div>
      )}
      <RowGroup first>
        <Row
          title={t("Base 네트워크", "Base network")}
          desc={
            chain.testnet
              ? t("실제 자금 없이 연습하는 테스트용 네트워크입니다.", "Test network using no real funds.")
              : t("메인넷은 실제 자금이 오갑니다.", "Mainnet moves real funds.")
          }
        >
          <Segmented
            options={[
              { value: String(BASE_MAINNET.id), label: t("메인넷", "Mainnet") },
              { value: String(BASE_SEPOLIA.id), label: t("테스트넷", "Testnet") },
            ]}
            value={String(s.chain_id)}
            onPick={(v) => onSelectChain(Number(v))}
          />
        </Row>
        {chain.erc8004 && (
          <ToggleRow
            title={t("에이전트 신원 조회 (ERC-8004)", "Agent identity lookup (ERC-8004)")}
            desc={t(
              "상대의 에이전트 번호가 있으면 받는 주소·도메인을 온체인 기록과 대조해 승인 창에 표시합니다.",
              "When an agent ID is provided, compares recipient address and domain against on-chain records in the approval window.",
            )}
            checked={s.agent_lookup}
            onToggle={() => onToggle("agent_lookup")}
          />
        )}
      </RowGroup>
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
  currentChainId,
  chain,
  rpcCustom,
  onSetRpcCustom,
  onField,
  onToggle,
  vaultState,
  onOpenVault,
}: {
  s: Settings;
  currentChainId: number | undefined;
  chain: ChainConfig;
  rpcCustom: boolean;
  onSetRpcCustom: (v: boolean) => void;
  onField: (key: keyof Settings, value: string) => void;
  onToggle: (key: BoolSettingKey) => void;
  vaultState?: VaultLoadState;
  onOpenVault?: () => void;
}) {
  // 잠금은 자율 결제 세션에만 의미가 있어 자율 결제가 꺼져 있으면 흐리게 둔다.
  const autopayOff = !isAutopayActive(s.auto_approve_usdc, s.auto_daily_usdc);
  const presets = rpcPresets(chain);
  const chainUnsaved = currentChainId !== undefined && s.chain_id !== currentChainId;
  const vaultDesc = chainUnsaved
    ? t("네트워크 변경을 먼저 저장하십시오.", "Save the network change first.")
    : !vaultState || vaultState.kind === "idle" || vaultState.kind === "loading"
      ? t("큰 자금을 비수탁 온체인 금고에 분리 보관합니다.", "Separate larger funds in a non-custodial on-chain vault.")
      : vaultState.kind === "unavailable"
        ? t("이 네트워크에서는 아직 준비 중입니다.", "Not available on this network yet.")
        : vaultState.kind === "disconnected"
          ? t("새 금고를 만들거나 기존 금고를 연결합니다.", "Create a new vault or connect an existing one.")
          : vaultState.kind === "pending_deploy"
            ? vaultState.pending.failed
              ? t("금고 배포 실패 · 확인 필요", "Vault deployment failed")
              : t("금고 배포 확인 중", "Confirming vault deployment")
            : vaultState.kind === "error"
              ? t("금고 상태 확인 필요", "Vault needs attention")
              : t(
                  `연결됨 · ${fmtAmount(vaultState.vault.balanceUsdc, 2, 2)} USDC${vaultState.vault.paused ? " · 정지됨" : ""}`,
                  `Connected · ${fmtAmount(vaultState.vault.balanceUsdc, 2, 2)} USDC${vaultState.vault.paused ? " · Paused" : ""}`,
                );
  const vaultActionLabel =
    vaultState?.kind === "connected" || vaultState?.kind === "pending_deploy" || vaultState?.kind === "error"
      ? t("관리", "Manage")
      : vaultState?.kind === "unavailable"
        ? t("보기", "View")
        : t("설정", "Set up");
  return (
    <Section icon={<ShieldCheck size={15} className="text-ok" />} title={t("보안", "Security")}>
      {onOpenVault && (
        <RowGroup first>
          <Row
            title={t("온체인 금고", "On-chain vault")}
            desc={vaultDesc}
            tone={vaultState?.kind === "error" || (vaultState?.kind === "pending_deploy" && vaultState.pending.failed) ? "danger" : undefined}
          >
            <button
              type="button"
              disabled={chainUnsaved}
              onClick={onOpenVault}
              className={cn(secondaryBtn, "h-9 px-3.5 text-sm shrink-0")}
            >
              {vaultActionLabel}
            </button>
          </Row>
        </RowGroup>
      )}
      <div className={cn("transition-opacity duration-[var(--duration-base)]", autopayOff && "opacity-40")}>
        <RowGroup first={!onOpenVault}>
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
      <p className="mt-1.5 text-md leading-relaxed text-ink-500">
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
