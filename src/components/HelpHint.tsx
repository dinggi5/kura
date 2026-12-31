// 어려운 기능(온체인 금고 · AI 연결) 제목 옆의 조용한 ? 도움말 버튼과 인라인 요약 카드.
// 설정 → 앱의 «어려운 기능 안내 (?)»가 꺼져 있으면 렌더하지 않는다.

import { ChevronRight, HelpCircle, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { useHelpHints } from "@/lib/helpHints";
import { t } from "@/lib/i18n";

export function HelpHintButton({
  open,
  onToggle,
  label,
}: {
  open: boolean;
  onToggle: () => void;
  label: string;
}) {
  const [enabled] = useHelpHints();
  if (!enabled) return null;

  return (
    <button
      type="button"
      onClick={onToggle}
      aria-expanded={open}
      aria-label={label}
      title={label}
      className={cn(
        "inline-flex items-center justify-center w-6 h-6 rounded-full shrink-0",
        "transition-colors duration-[var(--duration-fast)]",
        open
          ? "bg-ok-tint text-ok"
          : "text-ink-300 hover:text-ink-700 hover:bg-surface",
      )}
    >
      <HelpCircle size={14} />
    </button>
  );
}

export function HelpHintBox({
  open,
  onClose,
  children,
  onOpenHelp,
  className,
}: {
  open: boolean;
  onClose: () => void;
  children: React.ReactNode;
  onOpenHelp?: () => void;
  className?: string;
}) {
  const [enabled] = useHelpHints();
  if (!enabled || !open) return null;

  return (
    <div
      role="region"
      className={cn(
        "relative rounded-[var(--radius-control)] bg-surface px-4 py-3.5 text-sm leading-relaxed text-ink-700",
        className,
      )}
    >
      <button
        type="button"
        onClick={onClose}
        aria-label={t("닫기", "Close")}
        className="absolute top-2.5 right-2.5 p-1 rounded-full text-ink-500 hover:text-ink-900 hover:bg-surface-hover transition-colors"
      >
        <X size={13} />
      </button>
      <div className="pr-6 space-y-2">{children}</div>
      {onOpenHelp && (
        <button
          type="button"
          onClick={onOpenHelp}
          className="mt-2.5 inline-flex items-center gap-0.5 text-sm font-medium text-ok hover:text-ok-hover transition-colors"
        >
          <span>{t("도움말에서 자세히 보기", "Read more in Help")}</span>
          <ChevronRight size={13} aria-hidden />
        </button>
      )}
    </div>
  );
}
