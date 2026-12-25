// 토큰 심볼별 24px 원형 아이콘 — 검증된 기본/공식 계약(`official`)만 브랜드 심볼을 쓰고, 임의 계약은 모노그램으로 구분한다.

import { cn } from "@/lib/cn";

export function TokenIcon({
  symbol,
  official = false,
  className,
}: {
  symbol: string;
  /** 기본 토큰(ETH·USDC) 또는 Base 메인넷 공식 프리셋 계약일 때만 true — 임의 계약의 로고 사칭을 막는다. */
  official?: boolean;
  className?: string;
}) {
  const key = symbol.trim().toUpperCase();
  const base = cn("w-6 h-6 shrink-0 rounded-full overflow-hidden", className);

  if (official && key === "ETH") {
    return (
      <svg viewBox="0 0 24 24" className={base} aria-hidden>
        <circle cx="12" cy="12" r="12" fill="var(--token-eth)" />
        <path d="M12 5.2v5.1l4.3 1.9L12 5.2Z" fill="var(--token-fg)" fillOpacity="0.65" />
        <path d="M12 5.2L7.7 12.2l4.3-1.9V5.2Z" fill="var(--token-fg)" />
        <path d="M12 15.1v3.7l4.3-5.9-4.3 2.2Z" fill="var(--token-fg)" fillOpacity="0.65" />
        <path d="M12 18.8v-3.7l-4.3-2.2 4.3 5.9Z" fill="var(--token-fg)" />
        <path d="M12 14.3l4.3-2.1L12 10.3v4Z" fill="var(--token-fg)" fillOpacity="0.35" />
        <path d="M7.7 12.2l4.3 2.1v-4l-4.3 1.9Z" fill="var(--token-fg)" fillOpacity="0.7" />
      </svg>
    );
  }

  if (official && key === "USDC") {
    return (
      <svg viewBox="0 0 24 24" className={base} aria-hidden>
        <circle cx="12" cy="12" r="12" fill="var(--token-usdc)" />
        <path
          d="M9.1 6.7a6 6 0 0 0 0 10.6M14.9 6.7a6 6 0 0 1 0 10.6"
          fill="none"
          stroke="var(--token-fg)"
          strokeWidth="1.4"
          strokeLinecap="round"
        />
        <path
          d="M12 7.5v9M13.8 10.1c0-.9-.8-1.5-1.8-1.5s-1.8.6-1.8 1.5c0 2.1 3.7 1.3 3.7 3.6 0 1-.8 1.7-1.9 1.7s-1.9-.7-1.9-1.6"
          fill="none"
          stroke="var(--token-fg)"
          strokeWidth="1.45"
          strokeLinecap="round"
        />
      </svg>
    );
  }

  if (official && key === "USDT") {
    return (
      <svg viewBox="0 0 24 24" className={base} aria-hidden>
        <circle cx="12" cy="12" r="12" fill="var(--token-usdt)" />
        <path
          d="M7.2 7.5h9.6v2.1h-3.65v2.05c2.25.12 3.95.62 3.95 1.22 0 .64-1.85 1.15-4.3 1.23v3.4h-1.6v-3.4c-2.45-.08-4.3-.59-4.3-1.23 0-.6 1.7-1.1 3.95-1.22V9.6H7.2V7.5Z"
          fill="var(--token-fg)"
        />
      </svg>
    );
  }

  if (official && key === "EURC") {
    return (
      <svg viewBox="0 0 24 24" className={base} aria-hidden>
        <circle cx="12" cy="12" r="12" fill="var(--token-eurc)" />
        <path
          d="M15.4 8.7a4.3 4.3 0 1 0 0 6.6M7.6 10.9h5.2M7.6 13.1h4.6"
          fill="none"
          stroke="var(--token-fg)"
          strokeWidth="1.6"
          strokeLinecap="round"
        />
      </svg>
    );
  }

  if (official && key === "DAI") {
    return (
      <svg viewBox="0 0 24 24" className={base} aria-hidden>
        <circle cx="12" cy="12" r="12" fill="var(--token-dai)" />
        <path
          d="M9 7.6h3.4a4.4 4.4 0 0 1 0 8.8H9V7.6ZM7.2 10.7h10.1M7.2 13.3h10.1"
          fill="none"
          stroke="var(--token-fg)"
          strokeWidth="1.5"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    );
  }

  const label = key.slice(0, 2) || "?";
  return (
    <span
      aria-hidden
      className={cn(
        base,
        "inline-grid place-items-center text-sm font-semibold bg-surface text-ink-700",
      )}
    >
      {label}
    </span>
  );
}
