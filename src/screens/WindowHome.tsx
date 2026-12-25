// 큰 창 홈 — 스위스 단일 수직 축 + 황금비 여백.
// 상단 눈썹(계정 · 네트워크 · AI 연결) → 56px 히어로 USDC 잔액 → 받기·보내기 → 한도·자율·프로젝트 게이지 → 주소·토큰.

import { ChevronDown, Loader2, QrCode, RotateCw, Send } from "lucide-react";
import type { ProjectView } from "@/lib/agentTypes";
import { cn } from "@/lib/cn";
import { explorerAddrUrl, useChain } from "@/lib/chain";
import { fmtFiat, useFiatRate } from "@/lib/fiat";
import { accountName, fmtAmount, fmtExact } from "@/lib/format";
import { limitKind, remainingRatio, remainingUsdc } from "@/lib/historyGroups";
import { t } from "@/lib/i18n";
import type {
  Account,
  AgentStatus,
  Balances,
  PaymentRequest,
  SessionStatus,
  Settings,
  SpendView,
  WalletStatus,
} from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import { prettyClient } from "@/components/ui";
import { Addr, Eyebrow, Gauge, GhostButton, IconButton, Skel, useDelayed } from "@/components/win";
import type { SettingsGroupId } from "@/screens/SettingsScreen";
import { HomeNotices } from "@/screens/wallet/HomeNotices";
import { TokenListSection } from "@/screens/wallet/TokenListSection";

const HOME_W = "w-full max-w-[600px]";
/** 큰 창 홈 좌·우 황금비 여백(1 : 1.618)과 본문 600px 수직 축(배너·알림 띠 공용). */
export const HOME_GOLDEN_GRID = "grid grid-cols-[minmax(2rem,1fr)_minmax(0,600px)_minmax(2rem,1.618fr)]";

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
  sidePanel?: React.ReactNode;
}

export function WindowHome(props: WindowHomeProps) {
  const {
    account, address, migrationPending, onWalletUpdated, balances, balanceError,
    refreshing, onRefresh, agent, ready, pending, session, settings, settingsBroken,
    spend, project, onEndProject, projectEndBusy, projectEndError, locked, blocked,
    sending, backedUp, update, onAccounts, onNetwork, onConnect, onBackup,
    onOpenSettings, onToggleLock, onOpenUnlock, onLockSession, onReceive, onSend,
    onAddToken, sidePanel,
  } = props;
  const chain = useChain();
  const balanceLoading = address != null && balances == null && !balanceError;
  const balanceLate = useDelayed(balanceLoading, 150);
  const formatted = balanceError ? "—" : fmtAmount(balances?.usdc, 2, 2);
  const amountSize = formatted.length > 12 ? "text-lg break-all" : "text-hero";
  const rate = useFiatRate(balances, settings?.chain_id);
  const fiat = fmtFiat(balanceError ? undefined : balances?.usdc, rate);

  const daily = settings?.daily_usdc?.trim() ?? "";
  const dailyKind = limitKind(settings?.daily_usdc);
  const mainnetUnlimitedBlocked = !chain.testnet && dailyKind === "unlimited";
  const spent = spend?.usdc;
  const hasAuto = Number(session.auto_limit) > 0 && Number(session.auto_daily_limit) > 0;

  const agentLabel = agent.connected
    ? t(`${prettyClient(agent.client)} 사용 중`, `${prettyClient(agent.client)} in use`)
    : ready
      ? t("AI 준비됨", "AI ready")
      : t("AI 연결 필요", "Connect AI");

  return (
    <div
      className={cn(
        "h-full min-h-0 min-w-0 flex-1 overflow-y-auto bg-bg",
        sidePanel
          ? "grid grid-cols-1 min-[960px]:grid-cols-[1fr_320px] min-[960px]:grid-rows-[minmax(100%,auto)]"
          : "flex flex-col",
      )}
    >
      {/* 좌·우 여백은 황금비(1 : 1.618)로, 상·하 기준선은 레일(pt-[60px] · pb-4)에 맞춰 본문 축을 고정한다. */}
      <div
        className={cn(
          "min-w-0",
          sidePanel
            ? "flex flex-col px-8 min-[880px]:px-14"
            : `${HOME_GOLDEN_GRID} grid-rows-[1fr] grow shrink-0`,
        )}
      >
        <section
          className={cn(
            "min-w-0 flex flex-col pt-[60px] pb-4",
            sidePanel ? "grow" : "col-start-2",
          )}
        >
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
              {" · "}
              {t("가스용 ETH ", "ETH for gas ")}
              {fmtAmount(balances?.eth, 5)}
            </>
          )}
        </p>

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

        {/* 한도 · 자율 결제 · 프로젝트 예산 게이지 */}
        <div className={cn("mt-12 grid grid-cols-1 gap-7", HOME_W)}>
          <Gauge
            title={t("오늘 한도", "Today's limit")}
            total={
              mainnetUnlimitedBlocked
                ? ""
                : dailyKind === "set"
                  ? `${fmtExact(daily)} USDC`
                  : dailyKind === "unlimited"
                    ? t("없음", "none")
                    : ""
            }
            value={
              dailyKind === "loading"
                ? "—"
                : dailyKind === "unknown"
                  ? t("한도 못 읽음 · 결제 막힘", "Limit unreadable · blocked")
                  : mainnetUnlimitedBlocked
                    ? t("메인넷 무제한 불가 · 결제 막힘", "Unlimited not allowed on mainnet · blocked")
                    : dailyKind === "unlimited"
                      ? t("한도 없음", "No daily limit")
                      : spent == null
                        ? "—"
                        : t(`${remainingUsdc(daily, spent)} USDC 남음`, `${remainingUsdc(daily, spent)} USDC left`)
            }
            fill={dailyKind === "set" && spent != null ? remainingRatio(daily, spent) : 0}
            warn={dailyKind === "unknown" || mainnetUnlimitedBlocked}
            track={dailyKind === "set" && spent != null}
          />

          {hasAuto && (
            <Gauge
              title={t("자율 결제 오늘 한도", "Autopay daily limit")}
              total={`${fmtExact(session.auto_daily_limit)} USDC`}
              value={
                locked
                  ? t("긴급 잠금 중 · 결제 멈춤", "Emergency lock on · paused")
                  : session.unlocked
                    ? t(
                        `${remainingUsdc(session.auto_daily_limit, session.auto_spent_today)} USDC 남음`,
                        `${remainingUsdc(session.auto_daily_limit, session.auto_spent_today)} USDC left`,
                      )
                    : t(
                        `잠김 · 건당 ${fmtExact(session.auto_limit)} USDC`,
                        `Locked · ${fmtExact(session.auto_limit)} USDC/tx`,
                      )
              }
              fill={!locked && session.unlocked ? remainingRatio(session.auto_daily_limit, session.auto_spent_today) : 0}
              muted={locked || !session.unlocked}
              track={!locked && session.unlocked}
            />
          )}

          <div>
            <Gauge
              title={project ? project.project : t("프로젝트 예산", "Project budget")}
              total={project ? `${fmtExact(project.budget)} USDC` : ""}
              value={
                locked
                  ? t("긴급 잠금 중 · 결제 멈춤", "Emergency lock on · paused")
                  : project
                    ? t(
                        `${remainingUsdc(project.budget, project.spent)} USDC 남음`,
                        `${remainingUsdc(project.budget, project.spent)} USDC left`,
                      )
                    : t("진행 중인 프로젝트 없음", "No project in progress")
              }
              fill={project && !locked ? remainingRatio(project.budget, project.spent) : 0}
              muted={!project || locked}
              track={Boolean(project) && !locked}
              action={
                project && (
                  <button
                    type="button"
                    onClick={onEndProject}
                    disabled={projectEndBusy}
                    className="inline-flex items-center gap-1 text-sm font-medium text-ink-500 hover:text-ink-900 transition-colors disabled:opacity-45"
                  >
                    {projectEndBusy && <Loader2 size={12} className="animate-spin" />}
                    {t("끝내기", "End")}
                  </button>
                )
              }
            />
            {projectEndError && (
              <p role="alert" className="mt-2 text-sm text-danger break-words">{projectEndError}</p>
            )}
          </div>
        </div>

        {/* 받는 주소 + 추가 ERC-20 토큰 — 하단 기준선(pb-4)을 레일 설정 아이콘에 맞추고 위쪽 여백은 황금비로 비운다. */}
        <div className={cn("mt-auto pt-10", HOME_W)}>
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
              onChanged={onRefresh}
            />
          )}
        </div>
        </section>
      </div>

      {sidePanel && (
        <aside className="min-w-0 min-[960px]:h-full min-[960px]:overflow-y-auto bg-surface px-6 py-8">
          {sidePanel}
        </aside>
      )}
    </div>
  );
}
