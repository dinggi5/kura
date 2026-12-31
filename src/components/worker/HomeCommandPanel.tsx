// 큰 창 홈 보조 패널 상단 — 명령 바, 실행 결과 한 줄, 자동화 현황을 묶고 해석된 명령을 기존 화면 동작에 잇는다.
// 결제 승인과 비밀번호 확인은 여기서 하지 않는다. 송금은 확인 시트를, 서비스는 워커 1회 실행을 거친다.

import { useEffect, useMemo, useState } from "react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import type { InvalidReason, ResolvedCommand } from "@/lib/commandBar";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isVaultPolicyExpired } from "@/lib/vaultCore";
import type { VaultLoadState } from "@/lib/vaultTypes";
import { isRunFailure, runReason, runStatusLabel, type WorkerRunRecord } from "@/lib/worker";
import { shortcutLabel } from "@/lib/platform";
import type { HomeCommandController } from "@/screens/wallet/useHomeCommand";
import type { VaultController } from "@/screens/wallet/useVaultController";
import type { WalletState } from "@/screens/wallet/useWalletState";
import type { WorkerController } from "@/screens/wallet/useWorker";
import { CommandBar } from "./CommandBar";
import { WorkerStatusBlock } from "./WorkerStatusBlock";

const INVALID_TEXT: Record<InvalidReason, string> = {
  unknown_command: t("없는 명령입니다. / 를 입력하면 목록이 보입니다.", "Unknown command. Type / to see the list."),
  unexpected_args: t("이 명령에 쓸 수 없는 내용이 있습니다.", "This command has extra text it can't use."),
  bad_amount: t("금액을 확인하십시오. 예: /send 5 0x…", "Check the amount. Example: /send 5 0x…"),
  bad_address: t("받는 주소를 확인하십시오.", "Check the recipient address."),
  unknown_contact: t("주소록에 같은 이름이 없습니다.", "No exact match in your address book."),
  ambiguous_contact: t("주소록에 같은 이름이 여럿입니다. 주소를 입력하십시오.", "Several contacts share this name. Enter the address."),
};

type Message = { text: string; bad?: boolean } | { balance: true } | null;

/** 홈 금고 요약의 «충전» 버튼과 같은 조건이다. */
function canTopup(state: VaultLoadState): boolean {
  if (state.kind !== "connected") return false;
  const v = state.vault;
  return v.isSpender && !v.paused && !isVaultPolicyExpired(v.policy, v.blockTimestamp);
}

function runText(r: WorkerRunRecord): string {
  const head = `${r.rule_name} · ${runStatusLabel(r.status)}`;
  const reason = runReason(r);
  return reason ? `${head} · ${reason}` : head;
}

export function HomeCommandPanel({
  command, worker, wallet, vault, blocked, sending, canUnlock, onSend, onOpenUnlock,
}: {
  command: HomeCommandController;
  worker: WorkerController;
  wallet: WalletState;
  vault: VaultController;
  blocked: boolean;
  sending: boolean;
  canUnlock: boolean;
  onSend: () => void;
  onOpenUnlock: () => void;
}) {
  const { locked, balances, balanceError, refreshing } = wallet;
  const chainId = wallet.chain.id;
  const book = useAddressBook();
  const [message, setMessage] = useState<Message>(null);
  const { rules, status, services, notice, runningId } = worker;
  const paused = rules?.paused ?? false;
  const running = runningId !== null || Boolean(status?.run_once_active);
  useEffect(() => {
    if (runningId !== null) setMessage(null);
  }, [runningId]);

  const context = useMemo(
    () => ({
      chainId,
      paused,
      locked,
      rules: rules?.rules ?? [],
      services,
      contacts: Object.entries(book.names).map(([address, name]) => ({ address, name })),
    }),
    [chainId, paused, locked, rules, services, book.names],
  );

  function fail(text: string) {
    setMessage({ text, bad: true });
    return false;
  }

  function execute(cmd: ResolvedCommand): boolean {
    worker.clearNotice();
    setMessage(null);
    const spends = cmd.kind === "run_rule" || cmd.kind === "run_service" || cmd.kind === "send" || cmd.kind === "topup";
    if (spends && locked) return fail(t("긴급 잠금 중입니다. /lock 으로 먼저 해제하십시오.", "Emergency lock is on. Turn it off with /lock first."));
    if (spends && blocked) return fail(t("설정 보호를 먼저 확인하십시오.", "Review settings protection first."));
    switch (cmd.kind) {
      case "empty":
        return false;
      case "run_rule": {
        if (running) return fail(t("다른 규칙을 실행하고 있습니다. 끝난 뒤 다시 시도하십시오.", "Another rule is running. Try again when it finishes."));
        const rule = rules?.rules.find((r) => r.id === cmd.ruleId);
        if (!rule) return fail(t("규칙을 찾지 못했습니다.", "Rule not found."));
        void worker.run(rule);
        return true;
      }
      case "run_service":
        if (running) return fail(t("다른 규칙을 실행하고 있습니다. 끝난 뒤 다시 시도하십시오.", "Another rule is running. Try again when it finishes."));
        command.openSheet({ kind: "rule", serviceId: cmd.serviceId, runAfterSave: true });
        return true;
      case "send":
        command.setPrefill({ token: cmd.token, to: cmd.to, amount: cmd.amount });
        onSend();
        return true;
      case "topup":
        if (!canTopup(vault.state)) {
          return fail(t("이 지갑으로 충전할 수 있는 금고가 없습니다.", "No vault can top up this wallet."));
        }
        vault.openSheet("pull");
        return true;
      case "balance":
        void wallet.refreshBalances();
        vault.refresh();
        setMessage({ balance: true });
        return true;
      case "pause":
        if (worker.busy) return fail(t("앞선 변경을 처리하고 있습니다.", "Still applying the last change."));
        void worker.setPaused(cmd.paused).then((ok) => {
          if (ok) setMessage({ text: cmd.paused ? t("자동화를 일시정지했습니다.", "Automation paused.") : t("자동화를 다시 켰습니다.", "Automation resumed.") });
        });
        return true;
      case "lock":
        if (cmd.locked !== locked) void wallet.toggleLock();
        return true;
      case "needs_target":
        return fail(t("실행할 서비스나 규칙을 고르십시오.", "Pick a service or rule to run."));
      case "ambiguous":
        return fail(t("여러 항목이 맞습니다. 목록에서 고르십시오.", "Several items match. Pick one from the list."));
      case "no_match":
        return fail(t("이 네트워크에 맞는 서비스나 규칙이 없습니다.", "No matching service or rule on this network."));
      case "invalid":
        return fail(INVALID_TEXT[cmd.reason]);
    }
  }

  let line: { text: string; bad: boolean } | null = null;
  if (notice) {
    line = notice.kind === "run"
      ? { text: runText(notice.record), bad: isRunFailure(notice.record.status) }
      : { text: notice.text, bad: true };
  } else if (message && "balance" in message) {
    line = refreshing
      ? { text: t("잔액을 읽는 중입니다.", "Reading balance."), bad: false }
      : balanceError
        ? { text: t("잔액을 읽지 못했습니다.", "Couldn't read balance."), bad: true }
        : { text: `${fmtExact(balances?.usdc)} USDC · ${fmtExact(balances?.eth)} ETH`, bad: false };
  } else if (message) {
    line = { text: message.text, bad: Boolean(message.bad) };
  } else if (runningId !== null) {
    line = { text: t("실행 중입니다. 승인이 필요하면 승인 창이 열립니다.", "Running. An approval window opens if needed."), bad: false };
  }

  return (
    <>
      <div className="min-w-0">
        <CommandBar
          context={context}
          disabled={sending}
          running={running}
          inputRef={command.inputRef}
          shortcut={shortcutLabel("K")}
          onExecute={execute}
          onEdit={() => { setMessage(null); worker.clearNotice(); }}
        />
        <div role="status" aria-live="polite">
          {line && (
            <p className={cn("mt-2.5 px-1 text-sm num break-words", line.bad ? "text-danger" : "text-ink-700")}>
              {line.text}
            </p>
          )}
        </div>
      </div>
      <WorkerStatusBlock
        worker={worker}
        chainId={chainId}
        disabled={sending}
        runDisabled={locked || blocked || running}
        locked={locked}
        canUnlock={canUnlock}
        onOpenUnlock={onOpenUnlock}
        onEditRule={(rule) => command.openSheet({ kind: "rule", rule })}
        onNewRule={() => command.openSheet({ kind: "rule" })}
        onBudget={() => command.openSheet({ kind: "budget" })}
        onRun={(rule) => { setMessage(null); void worker.run(rule); }}
      />
    </>
  );
}
