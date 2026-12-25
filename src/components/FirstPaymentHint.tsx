// 연결 직후 첫 결제 안내 — 열려 있는 AI 앱 재시작 안내와 첫 결제 예시 프롬프트 복사.

import { useEffect, useState } from "react";
import { Check, Copy } from "lucide-react";
import { cn } from "@/lib/cn";
import { firstPaymentExample, loadServiceCatalog, type ServiceEntry } from "@/lib/catalog";
import { useChain } from "@/lib/chain";
import { t } from "@/lib/i18n";
import { useCopy } from "@/lib/useCopy";

export function FirstPaymentHint({
  surface = "surface",
  compact = false,
  showRestartNotice = true,
  className,
}: {
  surface?: "surface" | "bg";
  compact?: boolean;
  showRestartNotice?: boolean;
  className?: string;
}) {
  const chain = useChain();
  const [entries, setEntries] = useState<ServiceEntry[]>([]);
  const [copied, copy] = useCopy();

  useEffect(() => {
    let alive = true;
    loadServiceCatalog().then((list) => {
      if (alive) setEntries(list);
    });
    return () => {
      alive = false;
    };
  }, []);

  const example = firstPaymentExample(entries);
  const otherChain = chain.id !== example.chainId;

  const footnote = otherChain
    ? compact
      ? t("설정에서 Base 메인넷으로 바꾼 뒤 시도하십시오.", "Switch to Base mainnet in Settings to try.")
      : t(
          "현재 Base 테스트넷 사용 중입니다. 설정에서 Base 메인넷으로 바꾼 뒤 USDC를 채워 시도하십시오.",
          "You are on Base Testnet. Switch to Base mainnet in Settings and add USDC to try it.",
        )
    : compact
      ? t(
          "예시이며 자동 승인·자동 신뢰 대상이 아닙니다.",
          "Example only — not auto-approved or auto-trusted.",
        )
      : t(
          "예시이며 자동 승인이나 자동 신뢰를 주지 않습니다. AI에게 Kura 서비스 목록을 물어 더 찾아볼 수 있습니다.",
          "Example only — not auto-approved or auto-trusted. Ask your AI to list Kura services for more.",
        );

  return (
    <div
      className={cn(
        "min-w-0 rounded-[var(--radius-control)]",
        compact ? "space-y-2 px-3.5 py-2.5" : "space-y-3 px-4 py-3.5",
        surface === "bg" ? "bg-bg" : "bg-surface",
        className,
      )}
    >
      <p className="text-sm font-medium text-ink-900">
        {t("첫 결제 예시", "First payment example")}
      </p>

      {showRestartNotice && (
        <p className="text-sm leading-snug text-ink-500">
          {t(
            "열려 있는 AI 앱을 다시 시작해야 Kura가 붙습니다.",
            "Restart any open AI app so Kura attaches.",
          )}
        </p>
      )}

      <div
        className={cn(
          "min-w-0 rounded-[var(--radius-control)]",
          compact ? "px-3 py-2" : "px-3 py-2.5",
          surface === "bg" ? "bg-surface" : "bg-bg",
        )}
      >
        <p className="text-sm leading-snug text-ink-900 select-all break-words">
          {example.prompt}
        </p>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-sm text-ink-500 num">
          {example.serviceName} · ~{example.approxUsdc} USDC
        </span>
        <button
          type="button"
          onClick={() => copy(example.prompt)}
          className={cn(
            "inline-flex items-center gap-1.5 px-3 py-1 rounded-[var(--radius-pill)]",
            "text-sm font-medium tracking-tight",
            "transition-colors duration-[var(--duration-base)]",
            copied
              ? "bg-ok-tint text-ok"
              : surface === "bg"
                ? "bg-surface text-ink-900 hover:bg-surface-hover"
                : "bg-bg text-ink-900 hover:bg-surface-hover",
          )}
        >
          {copied ? <Check size={13} aria-hidden /> : <Copy size={13} aria-hidden />}
          {copied ? t("복사했습니다", "Copied") : t("프롬프트 복사", "Copy prompt")}
        </button>
      </div>

      <p className="text-sm leading-snug text-ink-500">{footnote}</p>
    </div>
  );
}
