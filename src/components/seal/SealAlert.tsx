import { CHAINS } from "@/lib/chain";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import type { SealCheck, SealItem } from "@/lib/types";
import { modalCard, modalOverlay, primaryBtn, secondaryBtn, useDialogFocus } from "../ui";

const titles = {
  changed: t("보호한 설정이 바뀌었어요", "Protected settings changed"),
  missing: t("설정 보호 파일이 없어요", "A settings protection file is missing"),
  invalid: t("설정 보호 기록이 유효하지 않아요", "The settings record is invalid"),
  unreadable: t("설정 보호 기록을 읽지 못했어요", "Can't read the settings record"),
  rollback: t("이전 버전의 설정 기록을 감지했어요", "An older settings record was detected"),
  write_failed: t("설정 보호 기록을 저장하지 못했어요", "Couldn't save the settings record"),
  uninitialized: t("설정 보호를 시작하세요", "Set up settings protection"),
  unverified: t("지갑 확인이 필요해요", "Verify your wallet"),
  ok: t("설정을 확인하세요", "Review settings"),
};

const fields: Record<string, string> = {
  single_usdc: t("건당 한도", "Per payment"),
  daily_usdc: t("하루 한도", "Daily limit"),
  single_eth: t("건당 한도", "Per payment"),
  daily_eth: t("하루 한도", "Daily limit"),
  auto_approve_usdc: t("자율 결제 한도", "Autopay limit"),
  chain_id: t("네트워크", "Network"),
  auto_lock_mins: t("자동 잠금", "Auto-lock"),
  lock_on_blur: t("창을 벗어나면 잠금", "Lock on blur"),
  auto_trusted_only: t("신뢰 주소만 자율 결제", "Autopay to trusted addresses only"),
  notify_auto: t("자율 결제 알림", "Autopay notifications"),
  notify_hide_amount: t("알림에서 금액 숨기기", "Hide notification amounts"),
  agent_lookup: t("에이전트 신원 대조", "Agent identity lookup"),
  rpc_hash: t("RPC 지문", "RPC fingerprint"),
  rpc_url: t("RPC 주소", "RPC endpoint"),
};

function network(id: number) {
  return CHAINS.find((c) => c.id === id)?.name ?? t(`체인 ${id}`, `Chain ${id}`);
}

function display(field: string, value: string | null) {
  if (value == null) return "—";
  if (field.startsWith("rpc")) {
    return /^(0x)?[0-9a-f]{64}$/i.test(value) ? value : t("주소 숨김", "Endpoint hidden");
  }
  if (field === "chain_id") return network(Number(value));
  if (field === "auto_lock_mins") return value === "0" ? t("꺼짐", "Off") : t(`${value}분`, `${value} min`);
  if (value === "true") return t("켜짐", "On");
  if (value === "false") return t("꺼짐", "Off");
  if (field.endsWith("_usdc")) return `${value} USDC`;
  if (field.endsWith("_eth")) return `${value} ETH`;
  return value;
}

function Item({ item, diff }: { item: SealItem; diff: boolean }) {
  const { field, before, after, chain_id } = item;
  const trusted = field === "trusted";
  if (!diff && after == null) return null;
  const label = trusted
    ? !diff ? t("신뢰 주소", "Trusted address")
      : after ? t("신뢰 주소 추가", "Added trusted address") : t("신뢰 주소 삭제", "Removed trusted address")
    : fields[field] ?? t("기타 설정", "Other setting");
  return (
    <div className="space-y-1">
      <dt className="text-ink-500">{chain_id && <>{network(chain_id)} · </>}{label}</dt>
      <dd className={cn("num break-all select-text text-ink-900", (trusted || field.startsWith("rpc")) && "font-mono")}>
        {diff && !trusted && <><span className="text-ink-700">{display(field, before)}</span> → </>}
        {display(field, trusted ? after ?? before : after)}
      </dd>
    </div>
  );
}

export type Recovery = { name: "restore" | "initialize" | "accept" | "reset"; label: string };

export function SealAlert({ check, choose, dismiss, reload, message }: {
  check: SealCheck;
  choose: (action: Recovery) => void;
  dismiss: () => void;
  reload: () => void;
  message?: string;
}) {
  const ref = useDialogFocus(dismiss);
  const diff = check.state === "changed";
  const title = titles[check.state];
  const first: Recovery = diff
    ? { name: "restore", label: t("이전 설정으로 복구", "Restore previous settings") }
    : { name: "reset", label: t("안전한 설정으로 초기화", "Reset to safe settings") };
  const accept: Recovery = {
    name: check.state === "uninitialized" ? "initialize" : "accept",
    label: diff ? t("현재 설정 사용", "Use current settings") : t("현재 설정 검토·적용", "Review and apply current settings"),
  };
  return (
    <div className={modalOverlay}>
      <section ref={ref} role="dialog" aria-modal="true" tabIndex={-1} aria-label={title}
        className={cn(modalCard, "max-w-md space-y-4 p-7 outline-none")}>
        <h2 className="text-lg font-semibold text-ink-900">{title}</h2>
        <p className="text-md text-ink-700">
          {diff
            ? t("앱 밖에서 설정이 바뀌었어요. 변경 내용을 확인할 때까지 자율 결제를 중지했어요.",
              "Settings changed outside the app. Autopay is paused until you review the changes.")
            : t("이전 설정과 비교할 수 없어 자율 결제를 중지했어요. 초기화하면 한도를 기본값으로 바꾸고 신뢰 주소를 모두 지워요.",
              "Autopay is paused because we can't verify previous settings. Resetting restores default limits and clears trusted addresses.")}
        </p>
        {message && <p role="alert" className="text-sm text-danger">{message}</p>}
        {check.items.length > 0 && (
          <div className="rounded-[var(--radius-card)] bg-surface p-4">
            <h3 className="mb-3 text-sm font-semibold">{diff ? t("이전 → 현재", "Previous → Current") : t("현재 설정", "Current settings")}</h3>
            <dl className="space-y-3 text-sm">
              {check.items.map((item, i) => <Item key={i} item={item} diff={diff} />)}
            </dl>
          </div>
        )}
        {diff && check.items.some((i) => i.field.startsWith("rpc")) && (
          <p className="text-sm text-ink-700">{t("이전 RPC 주소가 없으면 공식 RPC로 복구해요.",
            "If the previous RPC endpoint is missing, recovery uses the official endpoint.")}</p>
        )}
        <div className="grid gap-2">
          {check.digest && (!diff || check.can_restore) && (
            <button type="button" className={primaryBtn} onClick={() => choose(first)}>{first.label}</button>
          )}
          {check.digest && check.can_accept && (
            <button type="button" className={secondaryBtn} onClick={() => choose(accept)}>{accept.label}</button>
          )}
          {(!check.digest || (diff && !check.can_restore && !check.can_accept)) && (
            <button type="button" className={secondaryBtn} onClick={reload}>{t("다시 확인", "Check again")}</button>
          )}
          <button type="button" className="h-10 text-md text-ink-700" onClick={dismiss}>
            {t("나중에 확인", "Review later")}
          </button>
        </div>
      </section>
    </div>
  );
}
