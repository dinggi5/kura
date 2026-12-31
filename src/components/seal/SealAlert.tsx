import { chainFromId, CHAINS } from "@/lib/chain";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import { byOs } from "@/lib/platform";
import type { SealCheck, SealItem } from "@/lib/types";
import { modalCard, modalOverlay, primaryBtn, secondaryBtn, useDialogFocus } from "../ui";

const titles = {
  changed: t("보호한 설정이 바뀌었습니다", "Protected settings changed"),
  missing: t("설정 보호 파일이 없습니다", "A settings protection file is missing"),
  invalid: t("설정 보호 기록이 유효하지 않습니다", "The settings record is invalid"),
  unreadable: t("설정 보호 기록을 읽지 못했습니다", "Can't read the settings record"),
  rollback: t("이전 버전의 설정 기록을 감지했습니다", "An older settings record was detected"),
  unanchored: t("현재 설정을 다시 승인하십시오", "Approve your current settings again"),
  write_failed: t("설정 보호 기록을 저장하지 못했습니다", "Couldn't save the settings record"),
  uninitialized: t("설정 보호를 시작하십시오", "Set up settings protection"),
  unverified: t("지갑 확인이 필요합니다", "Verify your wallet"),
  ok: t("설정을 확인하십시오", "Review settings"),
};

const fields: Record<string, string> = {
  single_usdc: t("건당 한도", "Per-payment limit"),
  daily_usdc: t("하루 한도", "Daily limit"),
  single_eth: t("건당 한도", "Per-payment limit"),
  daily_eth: t("하루 한도", "Daily limit"),
  auto_approve_usdc: t("자율 결제 건당 한도", "Autopay per-payment limit"),
  auto_daily_usdc: t("자율 결제 하루 한도", "Autopay daily limit"),
  chain_id: t("네트워크", "Network"),
  auto_lock_mins: t("자동 잠금", "Auto-lock"),
  lock_on_blur: t("자리 비우면 자동 잠금", "Lock when you step away"),
  auto_trusted_only: t("허용된 판매자·주소에만 자율 결제", "Autopay to allowed sellers & addresses only"),
  notify_auto: t("자동 승인 결제 완료 알림", "Auto-approved payment notifications"),
  notify_hide_amount: t("알림에 금액 표시 숨기기", "Hide amounts in notifications"),
  agent_lookup: t("에이전트 신원 조회", "Agent identity lookup"),
  rpc_hash: t("RPC 지문", "RPC fingerprint"),
  rpc_url: t("RPC 주소", "RPC endpoint"),
  agent: t("AI 키", "AI key"),
  mandate: t("AI 예산", "AI budget"),
  agents: t("AI 등록부", "AI registry"),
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
  const trusted = field === "trusted" || field === "trusted_seller";
  if (!diff && after == null) return null;
  const label = field === "trusted_seller"
    ? !diff ? t("허용 판매자", "Allowed seller")
      : after ? t("허용 판매자 추가", "Added allowed seller") : t("허용 판매자 삭제", "Removed allowed seller")
    : field === "trusted"
      ? !diff ? t("신뢰 주소", "Trusted address")
        : after ? t("신뢰 주소 추가", "Added trusted address") : t("신뢰 주소 삭제", "Removed trusted address")
      : fields[field] ?? t("기타 설정", "Other setting");
  return (
    <div className="space-y-1">
      <dt className="text-ink-500">{chain_id && <>{network(chain_id)} · </>}{label}</dt>
      <dd className={cn("num break-all select-text text-ink-900", (trusted || field.startsWith("rpc") || field === "agent" || field === "mandate") && "font-mono")}>
        {diff && !trusted && <><span className="text-ink-700">{display(field, before)}</span> → </>}
        {display(field, trusted ? after ?? before : after)}
      </dd>
    </div>
  );
}

export type Recovery = { name: "restore" | "initialize" | "accept" | "reset"; label: string };

export function recoveryActions(check: SealCheck): Recovery[] {
  if (!check.digest) return [];
  const actions: Recovery[] = [];
  if (check.can_restore) {
    actions.push({ name: "restore", label: t("이전 설정으로 복구", "Restore previous settings") });
  }
  if (check.can_accept) {
    actions.push({
      name: check.state === "uninitialized" ? "initialize" : "accept",
      label: t("현재 설정 사용", "Use current settings"),
    });
  }
  if (check.can_reset) {
    const target = chainFromId(check.reset_chain_id).name;
    actions.push({
      name: "reset",
      label: t(`${target} 기본 설정으로 초기화`, `Reset to ${target} defaults`),
    });
  }
  return actions;
}

function resetNotice(check: SealCheck) {
  if (!check.digest || (!check.can_reset && check.state === "unreadable")) {
    return t("보호 기록을 읽지 못해 초기화할 수 없습니다. 파일 접근 권한을 확인한 뒤 다시 확인하십시오.",
      "Can't reset because the protection record couldn't be read. Check file permissions and try again.");
  }
  if (!check.can_reset) {
    return t("설정 파일을 안전하게 초기화할 수 없습니다. 이전 에이전트 설정 파일이 남아 있거나 신뢰 주소 파일이 너무 큰지 확인하십시오.",
      "Can't reset settings safely. Check for a legacy agent settings file or an oversized trusted address file.");
  }
  const target = chainFromId(check.reset_chain_id).name;
  return t(
    `초기화하면 ${target} 네트워크로 설정하고 한도를 기본값으로 되돌리며 이 지갑의 신뢰 주소를 모두 지웁니다.`,
    `Resetting sets the network to ${target}, restores default limits, and clears this wallet's trusted addresses.`,
  );
}

export function SealAlert({ check, choose, dismiss, reload, message }: {
  check: SealCheck;
  choose: (action: Recovery) => void;
  dismiss: () => void;
  reload: () => void;
  message?: string;
}) {
  const ref = useDialogFocus(dismiss);
  const actions = recoveryActions(check);
  const previousOnly = check.can_restore && !check.can_accept && check.items.every((item) => item.after == null);
  const diff = !previousOnly && (check.can_restore || check.items.some((item) => item.before != null));
  const heading = previousOnly ? t("이전 설정", "Previous settings")
    : diff ? t("이전 → 현재", "Previous → Current") : t("현재 설정", "Current settings");
  const title = titles[check.state];
  return (
    <div className={modalOverlay}>
      <section ref={ref} role="dialog" aria-modal="true" tabIndex={-1} aria-label={title}
        className={cn(modalCard, "max-w-md space-y-4 p-7 outline-none")}>
        <h2 className="text-lg font-semibold text-ink-900">{title}</h2>
        <p className="text-md text-ink-700">
          {check.state === "unanchored"
            ? t(`${byOs("이 Mac의 키체인", "Windows 자격 증명 관리자")}에서 마지막 설정 기록을 확인하지 못해 결제를 멈췄습니다. 아래 설정이 직접 정한 값이 맞는지 확인한 뒤 승인하십시오.`,
              `Payments are paused because ${byOs("this Mac's keychain", "Windows Credential Manager")} couldn't confirm your last settings. Check that the settings below are yours, then approve them.`)
            : check.can_restore
            ? t("설정을 확인할 때까지 결제를 중지했습니다. 서명으로 확인한 이전 설정을 복구할 수 있습니다.",
              "Payments are paused. You can restore the previously signed settings.")
            : t("설정 보호를 확인할 때까지 결제를 중지했습니다.", "Payments are paused until you review settings protection.")}
        </p>
        <p className="text-sm text-ink-700">{resetNotice(check)}</p>
        {message && <p role="alert" className="text-sm text-danger">{message}</p>}
        {check.items.length > 0 && (
          <div className="rounded-[var(--radius-card)] bg-surface p-4">
            <h3 className="mb-3 text-sm font-semibold">{heading}</h3>
            <dl className="space-y-3 text-sm">
              {check.items.map((item, i) => (
                <Item key={i} item={previousOnly ? { ...item, after: item.before } : item} diff={diff} />
              ))}
            </dl>
          </div>
        )}
        {check.can_restore && check.items.some((i) => i.field.startsWith("rpc")) && (
          <p className="text-sm text-ink-700">{t("이전 RPC 주소가 없으면 공식 RPC로 복구합니다.",
            "If the previous RPC endpoint is missing, recovery uses the official endpoint.")}</p>
        )}
        <div className="grid gap-2">
          {actions.map((action, index) => (
            <button key={action.name} type="button" className={index === 0 ? primaryBtn : secondaryBtn}
              onClick={() => choose(action)}>{action.label}</button>
          ))}
          {actions.length === 0 && (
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
