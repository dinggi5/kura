// 홈 보조 패널의 자동화 현황 — 활성 규칙 수·다음 실행·전체 켜고 끄기, 규칙 목록, 최근 실행 1~2건.

import { useState } from "react";
import { Loader2, Play } from "lucide-react";
import { chainFromId } from "@/lib/chain";
import { cn } from "@/lib/cn";
import { fmtExact, fmtRelTime } from "@/lib/format";
import { t } from "@/lib/i18n";
import { fmtDue, isRunFailure, ruleMeta, runReason, runStatusLabel, type WorkerRule, type WorkerStatusView } from "@/lib/worker";
import { Switch } from "@/components/ui";
import { Empty, Eyebrow, IconButton, Loading } from "@/components/win";
import type { WorkerController } from "@/screens/wallet/useWorker";

const VISIBLE_RULES = 4;
const linkBtn = cn(
  "text-sm font-medium text-ink-500 hover:text-ink-900 transition-colors duration-[var(--duration-fast)]",
  "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ok/40 rounded-md",
  "disabled:opacity-40 disabled:pointer-events-none",
);
const actionBtn = cn(linkBtn, "text-ink-700 underline underline-offset-2");

function summary(s: WorkerStatusView, locked: boolean): string {
  if (s.paused) return t("일시정지됨", "Paused");
  if (locked) return t("긴급 잠금 중 · 실행 멈춤", "Emergency lock on · stopped");
  const count = t(`활성 ${s.active_rules}개`, `${s.active_rules} active`);
  return s.next_due_at === null
    ? count
    : t(`${count} · 다음 실행 ${fmtDue(s.next_due_at)}`, `${count} · next ${fmtDue(s.next_due_at)}`);
}

export function WorkerStatusBlock({
  worker, chainId, disabled, runDisabled, locked, canUnlock, onOpenUnlock, onEditRule, onNewRule, onBudget, onRun,
}: {
  worker: WorkerController;
  chainId: number;
  disabled: boolean;
  runDisabled: boolean;
  locked: boolean;
  canUnlock: boolean;
  onOpenUnlock: () => void;
  onEditRule: (rule: WorkerRule) => void;
  onNewRule: () => void;
  onBudget: () => void;
  onRun: (rule: WorkerRule) => void;
}) {
  const { rules, status, runs, loadError, runningId, busy } = worker;
  const [all, setAll] = useState(false);
  const [confirmReset, setConfirmReset] = useState(false);
  const heading = t("자동화", "Automation");
  const list = rules?.rules ?? [];
  const broken = rules && !rules.integrity_ok;
  const off = disabled || busy;

  const body = () => {
    if (!rules) {
      return loadError ? (
        <Problem text={loadError} action={t("다시 시도", "Retry")} disabled={off} onAction={() => void worker.reload()} />
      ) : (
        <Loading />
      );
    }
    if (broken) {
      return (
        <div className="space-y-2">
          <p role="alert" className="text-md leading-relaxed text-ink-700 break-words">{rules.integrity_error}</p>
          {confirmReset ? (
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
              <span className="text-sm text-ink-700">{t("저장된 규칙을 모두 비웁니다.", "This clears every saved rule.")}</span>
              <button type="button" disabled={off} className={cn(actionBtn, "text-danger hover:text-danger-hover")}
                onClick={() => { setConfirmReset(false); void worker.resetRules(); }}>
                {t("비우기", "Clear")}
              </button>
              <button type="button" disabled={off} className={actionBtn} onClick={() => setConfirmReset(false)}>
                {t("취소", "Cancel")}
              </button>
            </div>
          ) : (
            <div className="flex items-center gap-4">
              <button type="button" disabled={off} className={actionBtn} onClick={() => void worker.restart()}>
                {t("다시 확인", "Check again")}
              </button>
              <button type="button" disabled={off} className={actionBtn} onClick={() => setConfirmReset(true)}>
                {t("규칙 비우기", "Clear rules")}
              </button>
            </div>
          )}
        </div>
      );
    }
    if (list.length === 0) {
      return (
        <div className="space-y-2">
          <Empty title={t("아직 자동화 규칙이 없습니다.", "No automation rules yet.")} />
          <button type="button" disabled={off} onClick={onNewRule} className={actionBtn}>
            {t("규칙 만들기", "Create a rule")}
          </button>
        </div>
      );
    }
    const shown = all ? list : list.slice(0, VISIBLE_RULES);
    return (
      <>
        {status && (
          <div className="flex items-center justify-between gap-3">
            <p className="min-w-0 text-md text-ink-700 num">{summary(status, locked)}</p>
            <Switch
              checked={!rules.paused}
              disabled={off}
              onToggle={() => void worker.setPaused(!rules.paused)}
              label={t("자동화 켜기", "Automation on")}
            />
          </div>
        )}
        {status && <Attention status={status}
          hasHalted={list.some((r) => r.chain_id === chainId && r.enabled && status.halted_rules.includes(r.id))}
          locked={locked} off={off} canUnlock={canUnlock}
          onOpenUnlock={onOpenUnlock} onBudget={onBudget}
          onRestart={() => void worker.restart()} onRestoreKey={() => void worker.restoreKey()} />}

        <ul className="mt-4 flex flex-col gap-1 -mx-2">
          {shown.map((rule) => {
            const here = rule.chain_id === chainId;
            const halted = here && rule.enabled && status?.halted_rules.includes(rule.id);
            return (
              <li key={rule.id} className="flex items-center gap-1 min-w-0">
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => onEditRule(rule)}
                  aria-label={t(`${rule.name} 규칙 편집`, `Edit rule ${rule.name}`)}
                  className={cn(
                    "min-w-0 flex-1 text-left px-2 py-1.5 rounded-[10px] hover:bg-surface-hover",
                    "transition-colors duration-[var(--duration-fast)] disabled:opacity-45",
                    "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ok/40",
                  )}
                >
                  <span className={cn("block truncate text-md font-medium", rule.enabled && here ? "text-ink-900" : "text-ink-500")}>
                    {rule.name}
                  </span>
                  <span className={cn("mt-0.5 block truncate text-sm num", halted ? "text-danger" : "text-ink-500")}>
                    {halted ? t("멈춤 · 결과 불명이 이어짐", "Stopped · results unknown") : here ? ruleMeta(rule) : `${chainFromId(rule.chain_id).name} · ${ruleMeta(rule)}`}
                  </span>
                </button>
                <IconButton
                  label={t(`${rule.name} 지금 실행`, `Run ${rule.name} now`)}
                  disabled={disabled || runDisabled || !here}
                  onClick={() => onRun(rule)}
                  className="hover:bg-surface-hover"
                >
                  {runningId === rule.id ? <Loader2 size={14} className="animate-spin" /> : <Play size={14} />}
                </IconButton>
              </li>
            );
          })}
        </ul>
        {list.length > VISIBLE_RULES && (
          <button type="button" onClick={() => setAll((v) => !v)} aria-expanded={all} className={cn(linkBtn, "mt-2")}>
            {all ? t("접기", "Show less") : t(`${list.length}개 모두 보기`, `Show all ${list.length}`)}
          </button>
        )}

        {runs.length > 0 && (
          <div className="mt-5">
            <p className="text-sm text-ink-500">{t("최근 실행", "Recent runs")}</p>
            <ul className="mt-2 flex flex-col gap-2">
              {runs.map((r) => (
                <li key={r.run_id} title={runReason(r) || undefined} className="flex items-baseline justify-between gap-3 min-w-0 text-sm">
                  <span className="min-w-0 truncate text-ink-700">{r.rule_name}</span>
                  <span className={cn("shrink-0 num", isRunFailure(r.status) ? "text-danger" : "text-ink-500")}>
                    {[runStatusLabel(r.status), r.paid_usdc && `${fmtExact(r.paid_usdc)} USDC`, fmtRelTime(r.finished_at)]
                      .filter(Boolean).join(" · ")}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        )}
        {loadError && (
          <div className="mt-4">
            <Problem text={loadError} action={t("다시 시도", "Retry")} disabled={off} onAction={() => void worker.reload()} />
          </div>
        )}
      </>
    );
  };

  return (
    <section aria-label={heading} className="min-w-0">
      <div className="flex items-center justify-between gap-2 min-w-0">
        <Eyebrow>{heading}</Eyebrow>
        {rules && !broken && (list.length > 0 || Boolean(status?.mandate || status?.mandate_error)) && (
          <span className="flex items-center gap-4">
            <button type="button" disabled={off || !status} onClick={onBudget} className={linkBtn}>{t("예산", "Budget")}</button>
            {list.length > 0 && (
              <button type="button" disabled={off} onClick={onNewRule} className={linkBtn}>{t("규칙 추가", "Add rule")}</button>
            )}
          </span>
        )}
      </div>
      <div className="mt-4">{body()}</div>
    </section>
  );
}

function Problem({ text, action, disabled, onAction }: {
  text: string; action?: string; disabled?: boolean; onAction?: () => void;
}) {
  return (
    <p role="alert" className="text-sm leading-relaxed text-ink-700 break-words">
      {text}{" "}
      {action && onAction && (
        <button type="button" disabled={disabled} onClick={onAction} className={actionBtn}>{action}</button>
      )}
    </p>
  );
}

/** 예약 실행을 막는 사유 하나만 골라 다음 행동과 함께 보여 준다. */
function Attention({ status: s, hasHalted, locked, off, canUnlock, onOpenUnlock, onBudget, onRestart, onRestoreKey }: {
  status: WorkerStatusView;
  hasHalted: boolean;
  locked: boolean;
  off: boolean;
  canUnlock: boolean;
  onOpenUnlock: () => void;
  onBudget: () => void;
  onRestart: () => void;
  onRestoreKey: () => void;
}) {
  const m = s.mandate;
  const expired = Boolean(m && m.expires_at > 0 && m.expires_at * 1000 <= Date.now());
  const row = (props: Parameters<typeof Problem>[0]) => <div className="mt-2"><Problem {...props} disabled={off} /></div>;
  if (s.paused || locked) return null;
  if (s.state === "failed" || s.state === "binary_missing") {
    return row({
      text: s.last_error
        ? t(`자동화가 멈췄습니다. ${s.last_error}`, `Automation stopped. ${s.last_error}`)
        : t("자동화가 멈췄습니다.", "Automation stopped."),
      action: t("다시 시작", "Restart"),
      onAction: onRestart,
    });
  }
  if (s.active_rules > 0 && s.state === "key_missing") {
    return row({
      text: t("워커 키가 없어 예약 실행을 멈췄습니다.", "Scheduled runs stopped because the worker key is missing."),
      action: t("키 다시 만들기", "Recreate key"),
      onAction: onRestoreKey,
    });
  }
  if (s.mandate_error || m?.stale || expired) {
    return row({
      text: t("워커 예산을 쓸 수 없어 결제를 모두 막고 있습니다.", "The worker budget isn't usable, so every payment is blocked."),
      action: t("예산 다시 정하기", "Set the budget again"),
      onAction: onBudget,
    });
  }
  if (hasHalted) {
    return row({
      text: t(
        "결제 결과를 2번 이어서 확인하지 못한 규칙을 멈췄습니다. 지갑 내역을 확인한 뒤 규칙을 다시 저장하거나 직접 실행해 성공하면 이어집니다.",
        "A rule stopped after two payments in a row with unknown results. Check wallet history, then save the rule again or run it once successfully to resume.",
      ),
    });
  }
  if (s.active_rules > 0 && !s.autopay_ready) {
    return row({
      text: canUnlock
        ? t("자율 결제가 잠겨 있어 예약 실행의 결제는 보류됩니다.", "Autopay is locked, so scheduled payments are on hold.")
        : t("자율 결제가 꺼져 있거나 준비되지 않아 예약 실행의 결제는 보류됩니다.", "Autopay is off or not ready, so scheduled payments are on hold."),
      ...(canUnlock ? { action: t("잠금 해제", "Unlock"), onAction: onOpenUnlock } : {}),
    });
  }
  return null;
}
