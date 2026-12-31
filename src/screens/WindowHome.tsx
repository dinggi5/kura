// 큰 창 홈 — 스위스 미니멀 황금비 듀얼 레이아웃(≥ 960px 61.8% bg-bg 메인 축 : 38.2% bg-surface 상시 보조 패널, < 960px 단일 수직 스택).
// 좌측: 눈썹(계정 · 네트워크 · AI 연결) → 56px 히어로 USDC 잔액 → 받기·보내기 → 오늘 한도(·진행 중 프로젝트) → 주소·토큰.

import type { ReactNode } from "react";
import { ChevronDown, Loader2, QrCode, RotateCw, Send } from "lucide-react";
import type { ProjectView } from "@/lib/agentTypes";
import { cn } from "@/lib/cn";
import { explorerAddrUrl, useChain } from "@/lib/chain";
import { fmtFiat, useFiatRate } from "@/lib/fiat";
import { accountName, fmtAmount, fmtExact } from "@/lib/format";
import { remainingRatio, remainingUsdc } from "@/lib/historyGroups";
import { t } from "@/lib/i18n";
import type {
  Account,
  AgentStatus,
  Balances,
  HistoryEntry,
  PaymentRequest,
  SessionStatus,
  Settings,
  SpendView,
  TokenBalance,
  WalletStatus,
} from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import type { VaultLoadState, VaultSheetEntry } from "@/lib/vaultTypes";
import { DailyLimitGauge } from "@/components/DailyLimitGauge";
import { hasVaultSummary, VaultHomeSummary } from "@/components/vault/VaultHomeSummary";
import { prettyClient } from "@/components/ui";
import { Addr, Eyebrow, Gauge, GhostButton, IconButton, Skel, useDelayed } from "@/components/win";
import type { SettingsGroupId } from "@/screens/SettingsScreen";
import { HomeNotices } from "@/screens/wallet/HomeNotices";
import { HomeSidePanel } from "@/screens/wallet/HomeSidePanel";
import { TokenListSection } from "@/screens/wallet/TokenListSection";

const HOME_W = "w-full max-w-[600px]";
/** 큰 창 홈 및 상단 배너 공용 좌·우 여백(다른 큰 창 화면의 40px 좌측 축과 일치). */
export const HOME_PAD_X = "px-6 min-[760px]:px-10";

interface WindowHomeProps {
  account: Account;
  address: string | null;
  migrationPending?: boolean;
  onWalletUpdated: (next: WalletStatus) => void;
  balances: Balances | null;
  balanceError: string | null;
  refreshing: boolean;
  onRefresh: () => void;
  agent: AgentStatus;
  ready: boolean | null;
  pending: PaymentRequest | null;
  session: SessionStatus;
  settings: Settings | null;
  settingsBroken: boolean;
  spend: SpendView | null;
  project: ProjectView | null;
  onEndProject: () => void;
  projectEndBusy: boolean;
  projectEndError: string | null;
  locked: boolean;
  blocked: boolean;
  sending: boolean;
  backedUp: boolean;
  update: UpdateHook;
  onAccounts: () => void;
  onNetwork: () => void;
  onConnect: () => void;
  onBackup: () => void;
  onOpenSettings: (group?: SettingsGroupId) => void;
  onToggleLock: () => void;
  onOpenUnlock: () => void;
  onLockSession: () => void;
  onReceive: () => void;
  onSend: () => void;
  onAddToken: () => void;
  onRequestRemoveToken: (tok: TokenBalance) => void;
  hasTopBanner?: boolean;
  history: HistoryEntry[] | null;
  historyError: string | null;
  onRetryHistory: () => void;
  onOpenHistory: () => void;
  vaultState: VaultLoadState;
  onOpenVault: (entry?: VaultSheetEntry) => void;
  /** 보조 패널 상단의 명령 바·자동화 영역. */
  commandPanel: ReactNode;
}

export function WindowHome(props: WindowHomeProps) {
  const {
    account, address, migrationPending, onWalletUpdated, balances, balanceError,
    refreshing, onRefresh, agent, ready, pending, session, settings, settingsBroken,
    spend, project, onEndProject, projectEndBusy, projectEndError, locked, blocked,
    sending, backedUp, update, onAccounts, onNetwork, onConnect, onBackup,
    onOpenSettings, onToggleLock, onOpenUnlock, onLockSession, onReceive, onSend,
    onAddToken, onRequestRemoveToken, hasTopBanner, history, historyError, onRetryHistory, onOpenHistory,
    vaultState, onOpenVault, commandPanel,
  } = props;
  const chain = useChain();
  const balanceLoading = address != null && balances == null && !balanceError;
  const balanceLate = useDelayed(balanceLoading, 150);
  const formatted = balanceError ? "—" : fmtAmount(balances?.usdc, 2, 2);
  const amountSize = formatted.length > 12 ? "text-lg break-all" : "text-hero";
  const rate = useFiatRate(balances?.usdc, settings?.chain_id);
  const fiat = fmtFiat(balanceError ? undefined : balances?.usdc, rate);

  const spent = spend?.usdc;
  const showVaultLine = hasVaultSummary(vaultState);

  const agentLabel = agent.connected
    ? t(`${prettyClient(agent.client)} 사용 중`, `${prettyClient(agent.client)} in use`)
    : ready
      ? t("AI 준비됨", "AI ready")
      : t("AI 연결 필요", "Connect AI");

  return (
    <div
      className={cn(
        "min-w-0 flex-1 bg-bg",
        "grid grid-cols-1 grid-rows-[auto_1fr]",
        "min-[960px]:min-h-0 min-[960px]:grid-cols-[minmax(0,1.618fr)_minmax(320px,1fr)] min-[960px]:grid-rows-[minmax(0,1fr)] min-[960px]:overflow-hidden",
      )}
    >
      {/* 다른 큰 창 화면과 같은 좌측 여백(40px)에 600px 메인 축을 두고, 상단 기준선(--window-top)을 레일·보조 패널과 맞춘다. */}
      <section
        className={cn(
          "min-w-0 flex flex-col pb-10",
          hasTopBanner ? "pt-6" : "pt-[var(--window-top)]",
          "min-[960px]:min-h-0 min-[960px]:overflow-y-auto",
          HOME_PAD_X,
        )}
      >
        <div className={cn("min-w-0 flex flex-col", HOME_W)}>
        {/* 상단 눈썹 — 계정 · 네트워크 · AI 연결 상태 */}
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-md text-ink-500 min-w-0">
          <button
            type="button"
            onClick={onAccounts}
            disabled={sending}
            aria-haspopup="dialog"
            title={t("계정 전환·이름 변경·추가", "Switch, rename, or add accounts")}
            className={cn(
              "inline-flex items-center gap-1 min-w-0 rounded-[var(--radius-pill)] px-2 py-0.5 -mx-2",
              "text-ink-700 hover:bg-surface hover:text-ink-900",
              "transition-colors duration-[var(--duration-fast)] disabled:opacity-45",
            )}
          >
            <span className="truncate font-medium">{accountName(account)}</span>
            <ChevronDown size={13} className="shrink-0 opacity-60" aria-hidden />
          </button>

          <button
            type="button"
            onClick={onNetwork}
            disabled={sending}
            title={t("네트워크 설정 열기", "Open network settings")}
            className={cn(
              "shrink-0 inline-flex items-center gap-1.5 hover:text-ink-900 transition-colors disabled:opacity-45",
              !chain.testnet && "text-ink-700",
            )}
          >
            <span
              aria-hidden
              className={cn("w-1.5 h-1.5 rounded-full", chain.testnet ? "bg-ink-300" : "bg-ok")}
            />
            <span>{chain.name}</span>
          </button>

          {(agent.connected || ready !== null) && (
            <button
              type="button"
              onClick={onConnect}
              disabled={sending}
              className={cn(
                "shrink-0 inline-flex items-center gap-1.5 hover:underline underline-offset-2 disabled:opacity-45",
                agent.connected ? "text-ok font-medium" : "text-ink-500 hover:text-ink-900",
              )}
            >
              <span
                aria-hidden
                className={cn(
                  "w-1.5 h-1.5 rounded-full",
                  agent.connected ? "bg-ok" : ready ? "bg-ok/70" : "bg-ink-300",
                )}
              />
              <span>{agentLabel}</span>
            </button>
          )}
        </div>

        {/* 56px 히어로 USDC 잔액 */}
        <div className="mt-4 flex flex-wrap items-baseline gap-x-2.5 gap-y-1 min-w-0">
          <span className={cn("balance num leading-none text-ink-900", amountSize)}>
            {balanceLoading ? (
              balanceLate ? <Skel className="inline-block h-11 w-44 align-middle" /> : "\u00a0"
            ) : (
              formatted
            )}
          </span>
          <span className="shrink-0 text-lg font-semibold text-ink-500">USDC</span>
          <IconButton
            label={t("잔액 새로고침", "Refresh balance")}
            onClick={onRefresh}
            disabled={refreshing || !address}
            className="self-center ml-0.5"
          >
            <RotateCw size={14} className={refreshing ? "animate-spin-smooth" : ""} />
          </IconButton>
        </div>

        {fiat && <p className="mt-2 text-lg text-ink-500 num">≈ {fiat}</p>}

        <p className="mt-4 text-md text-ink-500 num">
          {balanceError ? (
            <span className="text-danger break-words">
              {t("잔액을 읽지 못했습니다 — ", "Couldn't read balance — ")}
              {balanceError}
            </span>
          ) : (
            <>
              {spent == null
                ? t("오늘 사용액을 읽지 못했습니다", "Couldn't read today's spend")
                : t(`오늘 ${fmtExact(spent)} USDC 사용`, `Spent ${fmtExact(spent)} USDC today`)}
              {!showVaultLine && (
                <>
                  {" · "}
                  {t("가스 ", "Gas ")}
                  {fmtAmount(balances?.eth, 5)} ETH
                </>
              )}
            </>
          )}
        </p>

        {showVaultLine && (
          <div className="mt-2.5 flex flex-col gap-1 text-md text-ink-500 num">
            <VaultHomeSummary
              inline
              state={vaultState}
              locked={locked}
              blocked={blocked}
              sending={sending}
              onOpen={onOpenVault}
            />
            {!balanceError && (
              <p className="inline-flex items-baseline gap-2">
                <span>{t("가스", "Gas")}</span>
                <span className="font-medium text-ink-700">{fmtAmount(balances?.eth, 5)} ETH</span>
              </p>
            )}
          </div>
        )}

        {/* 활성 알림 띠 + 받기·보내기 핵심 동작(잔액 바로 아래 배치) */}
        <div className={cn("mt-7", HOME_W)}>
          <HomeNotices
            migrationPending={migrationPending}
            onWalletUpdated={onWalletUpdated}
            pending={pending}
            locked={locked}
            session={session}
            backedUp={backedUp}
            settings={settings}
            settingsBroken={settingsBroken}
            update={update}
            onToggleLock={onToggleLock}
            onOpenUnlock={onOpenUnlock}
            onLockSession={onLockSession}
            onBackup={onBackup}
            onOpenSettings={onOpenSettings}
          />

          <div className="flex flex-wrap items-center gap-2.5">
            <GhostButton size="lg" onClick={onReceive} disabled={sending}>
              <QrCode size={16} />
              {t("받기", "Receive")}
            </GhostButton>
            <GhostButton size="lg" onClick={onSend} disabled={blocked || locked || sending}>
              <Send size={16} />
              {t("보내기", "Send")}
            </GhostButton>
          </div>
        </div>

        {/* 오늘 한도(자율 상태 통합) · 진행 중인 프로젝트가 있을 때만 프로젝트 예산 게이지 표시 */}
        <div className={cn("mt-10 grid grid-cols-1 gap-7", HOME_W)}>
          <DailyLimitGauge
            chain={chain}
            settings={settings}
            spend={spend}
            session={session}
            locked={locked}
          />

          {project && (
            <div>
              <Gauge
                title={project.project}
                total={`${fmtExact(project.budget)} USDC`}
                value={
                  locked
                    ? t("긴급 잠금 중 · 결제 멈춤", "Emergency lock on · paused")
                    : t(
                        `${remainingUsdc(project.budget, project.spent)} USDC 남음`,
                        `${remainingUsdc(project.budget, project.spent)} USDC left`,
                      )
                }
                fill={!locked ? remainingRatio(project.budget, project.spent) : 0}
                muted={locked}
                track={!locked}
                action={
                  <button
                    type="button"
                    onClick={onEndProject}
                    disabled={projectEndBusy}
                    className="inline-flex items-center gap-1 text-sm font-medium text-ink-500 hover:text-ink-900 transition-colors disabled:opacity-45"
                  >
                    {projectEndBusy && <Loader2 size={12} className="animate-spin" />}
                    {t("끝내기", "End")}
                  </button>
                }
              />
              {projectEndError && (
                <p role="alert" className="mt-2 text-sm text-danger break-words">{projectEndError}</p>
              )}
            </div>
          )}
        </div>

        {/* 받는 주소 + 추가 ERC-20 토큰 — 4px 격자 자연 수직 리듬으로 이어 붙인다. */}
        <div className={cn("mt-10", HOME_W)}>
          {address ? (
            <div>
              <Eyebrow className="mb-2">{t("받는 주소", "Receiving address")}</Eyebrow>
              <Addr value={address} explorer={explorerAddrUrl(chain, address)} size="md" />
            </div>
          ) : (
            <div className="flex flex-wrap items-center justify-between gap-2 text-sm text-ink-700">
              <p>{t("받기에서 지갑 주소를 먼저 확인하십시오.", "Verify your wallet address in Receive first.")}</p>
              {!sending && (
                <button type="button" onClick={onReceive} className="font-medium text-ink-900 underline underline-offset-2">
                  {t("주소 확인", "Verify")}
                </button>
              )}
            </div>
          )}

          {address && (
            <TokenListSection
              eth={balanceError ? undefined : balances?.eth}
              usdc={balanceError ? undefined : balances?.usdc}
              usdcFiat={fiat}
              tokens={
                balanceError
                  ? (balances?.tokens ?? []).map((tok) => ({ ...tok, balance: null }))
                  : balances?.tokens ?? []
              }
              disabled={refreshing || sending}
              addDisabled={!balances || Boolean(balanceError) || blocked || sending}
              onAdd={onAddToken}
              onRequestRemove={onRequestRemoveToken}
            />
          )}
        </div>
        </div>
      </section>

      {/* 테두리·그림자·구분선 없이 bg-bg ↔ bg-surface 색면 교대로만 경계를 나눈다. */}
      <aside
        className={cn(
          "min-w-0 bg-surface py-8",
          HOME_PAD_X,
          "min-[960px]:min-h-0 min-[960px]:overflow-y-auto min-[960px]:px-7 min-[1100px]:px-8 min-[960px]:pb-10",
          hasTopBanner ? "min-[960px]:pt-6" : "min-[960px]:pt-[var(--window-top)]",
        )}
      >
        <div className={cn("min-w-0", HOME_W)}>
          <HomeSidePanel
            topSlot={commandPanel}
            entries={history}
            historyError={historyError}
            onRetryHistory={onRetryHistory}
            onOpenHistory={onOpenHistory}
            sending={sending}
          />
        </div>
      </aside>
    </div>
  );
}
