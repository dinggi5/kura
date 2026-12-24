// 승인 창 명시적 자율 결제 허용 체크박스(기본 꺼짐) 및 IDN/Punycode 제외 안내.

import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";

export function TrustSellerOption({
  isX402,
  origin,
  to,
  isIdn,
  blockedByProject,
  checked,
  disabled,
  onChange,
}: {
  isX402: boolean;
  origin: string | null;
  to: string;
  isIdn: boolean;
  blockedByProject?: boolean;
  checked: boolean;
  disabled: boolean;
  onChange: (next: boolean) => void;
}) {
  if (isX402 && isIdn) {
    return (
      <p className="rounded-[var(--radius-control)] bg-surface px-3.5 py-2.5 text-sm text-ink-500">
        {t(
          "국제화 도메인(Punycode)은 원클릭 자율 결제 허용에서 제외됩니다.",
          "Internationalized (Punycode) domains cannot be added for one-click autopay.",
        )}
      </p>
    );
  }

  const target = isX402 && origin
    ? `${origin} · ${shortenAddress(to)}`
    : shortenAddress(to);
  const inputDisabled = disabled || Boolean(blockedByProject);

  return (
    <label
      className={cn(
        "flex items-start gap-2.5 rounded-[var(--radius-control)] bg-surface px-3.5 py-3 text-sm select-none",
        inputDisabled ? "cursor-not-allowed opacity-60" : "cursor-pointer",
      )}
    >
      <input
        type="checkbox"
        checked={blockedByProject ? false : checked}
        disabled={inputDisabled}
        onChange={(e) => onChange(e.target.checked)}
        className="mt-0.5 h-4 w-4 shrink-0 rounded accent-ok"
      />
      <span className="min-w-0 space-y-0.5">
        <span className="block text-ink-900 break-words [overflow-wrap:anywhere]">
          {isX402
            ? t(
                <>앞으로 이 판매자(<bdi className="font-mono">{target}</bdi>)에 자율 결제 허용</>,
                <>Allow autopay for this seller (<bdi className="font-mono">{target}</bdi>)</>,
              )
            : t(
                <>앞으로 이 주소(<bdi className="font-mono">{target}</bdi>)에 자율 결제 허용</>,
                <>Allow autopay for this address (<bdi className="font-mono">{target}</bdi>)</>,
              )}
        </span>
        <span className="block text-sm text-ink-500">
          {blockedByProject
            ? t(
                "프로젝트 예산을 열 때는 허용 목록 추가를 함께 고를 수 없습니다.",
                "You can't add to the allowlist while opening a project budget.",
              )
            : t(
                "허용 목록에 추가하면 현재 자율 결제 세션은 보안을 위해 다시 잠깁니다.",
                "Adding to the allowlist locks any active autopay session for security.",
              )}
        </span>
      </span>
    </label>
  );
}
