// 큰 창 온체인 금고 화면 — 홈과 동일한 스위스 황금비 듀얼 레이아웃(61.8% bg-bg 금고 관리 : 38.2% bg-surface 금고 내역).

import { useMemo, useState } from "react";
import { ChevronDown } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { accountName } from "@/lib/format";
import { t } from "@/lib/i18n";
import { VaultFlowDiagram } from "@/lib/helpVault";
import type { Account, HistoryEntry, WalletStatus } from "@/lib/types";
import { HelpHintBox, HelpHintButton } from "@/components/HelpHint";
import { VaultPanel } from "@/components/vault/VaultPanel";
import { HOME_PAD_X } from "@/screens/WindowHome";
import { RecentActivityBlock } from "@/screens/wallet/RecentActivityBlock";
import type { VaultController } from "@/screens/wallet/useVaultController";

const MAIN_W = "w-full max-w-[600px]";

export function VaultScreen({
  vault,
  account,
  accounts,
  accountsVerified,
  walletUsdc,
  locked,
  blocked,
  sending,
  hasTopBanner,
  history,
  historyError,
  onRetryHistory,
  onOpenHistory,
  onAccounts,
  onNetwork,
  onWalletUpdated,
  onSealBlocked,
  onBusyChange,
  onOpenHelp,
}: {
  vault: VaultController;
  account: Account;
  accounts: Account[];
  accountsVerified: boolean;
  walletUsdc: string | undefined;
  locked: boolean;
  blocked: boolean;
  sending: boolean;
  hasTopBanner?: boolean;
  history: HistoryEntry[] | null;
  historyError: string | null;
  onRetryHistory: () => void;
  onOpenHistory: () => void;
  onAccounts: () => void;
  onNetwork: () => void;
  onWalletUpdated: (next: WalletStatus) => void;
  onSealBlocked: () => void;
  onBusyChange: (busy: boolean) => void;
  onOpenHelp?: () => void;
}) {
  const chain = useChain();
  const [hintOpen, setHintOpen] = useState(false);

  // 금고와 관련된 온체인 활동(생성·입금·충전·정책·정지·재개·회수)만 추려 우측 보조 패널에 표시한다.
  const vaultEntries = useMemo(() => {
    if (history === null) return null;
    return history.filter((e) => Boolean(e.vault_action));
  }, [history]);

  return (
    <div
      className={cn(
        "min-w-0 flex-1 bg-bg",
        "grid grid-cols-1 grid-rows-[auto_1fr]",
        "min-[960px]:min-h-0 min-[960px]:grid-cols-[minmax(0,1.618fr)_minmax(320px,1fr)] min-[960px]:grid-rows-[minmax(0,1fr)] min-[960px]:overflow-hidden",
      )}
    >
      <section
        className={cn(
          "min-w-0 flex flex-col pb-10",
          hasTopBanner ? "pt-6" : "pt-[var(--window-top)]",
          "min-[960px]:min-h-0 min-[960px]:overflow-y-auto",
          HOME_PAD_X,
        )}
      >
        <div className={cn("min-w-0 flex flex-col", MAIN_W)}>
          {/* 홈과 동일한 상단 눈썹 기준선 — 계정 · 네트워크 · 화면 제목 */}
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
          </div>

          <div className="mt-4 flex items-center gap-1.5">
            <h1 className="text-lg font-semibold tracking-tight text-ink-900">
              {t("온체인 금고", "On-chain vault")}
            </h1>
            <HelpHintButton
              open={hintOpen}
              onToggle={() => setHintOpen((v) => !v)}
              label={t("온체인 금고 설명 보기", "About on-chain vaults")}
            />
          </div>

          <HelpHintBox open={hintOpen} onClose={() => setHintOpen(false)} onOpenHelp={onOpenHelp} className="mt-3">
            <VaultFlowDiagram compact />
            <p>
              {t(
                "큰 자금을 별도 온체인 금고에 보관하고, 핫월렛은 정해 둔 한도 안에서만 충전합니다. 소유자는 언제든 정지하거나 자금을 회수할 수 있습니다.",
                "Store larger funds in an on-chain vault and pull to your hot wallet only within limits. The owner can pause or withdraw at any time.",
              )}
            </p>
          </HelpHintBox>

          <div className="mt-2">
            <VaultPanel
              variant="page"
              state={vault.state}
              refreshing={vault.refreshing}
              activeAccount={account.index}
              activeAddress={account.address}
              accounts={accounts}
              accountsVerified={accountsVerified}
              walletUsdc={walletUsdc}
              locked={locked}
              blocked={blocked}
              onRefresh={vault.refresh}
              onApplyStatus={vault.applyStatus}
              onActionDone={vault.onActionDone}
              onWalletUpdated={onWalletUpdated}
              onSealBlocked={onSealBlocked}
              onBusyChange={onBusyChange}
            />
          </div>
        </div>
      </section>

      <aside
        className={cn(
          "min-w-0 bg-surface py-8",
          HOME_PAD_X,
          "min-[960px]:min-h-0 min-[960px]:overflow-y-auto min-[960px]:px-7 min-[1100px]:px-8 min-[960px]:pb-10",
          hasTopBanner ? "min-[960px]:pt-6" : "min-[960px]:pt-[var(--window-top)]",
        )}
      >
        <div className={cn("min-w-0", MAIN_W)}>
          <RecentActivityBlock
            title={t("금고 내역", "Vault activity")}
            emptyTitle={t("아직 금고 내역이 없습니다.", "No vault activity yet.")}
            limit={10}
            entries={vaultEntries}
            error={historyError}
            onRetry={onRetryHistory}
            onViewAll={onOpenHistory}
            disabled={sending}
          />
        </div>
      </aside>
    </div>
  );
}
