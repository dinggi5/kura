// 공용 UI 프리미티브 — 절제된 색면·여백 위계와 3단계 타이포(text-sm · text-md · text-lg) 토큰을 공유한다.

import { useEffect, useRef } from "react";
import { Bot, ChevronRight, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";

// 중첩 모달에서 최상위 모달만 Escape 키를 처리하도록 활성 모달 스택을 유지한다.
const dialogStack: HTMLElement[] = [];

/** 모달 열림 시 초기 포커스·최상위 Escape 닫기·닫힘 후 이전 포커스 복원을 처리한다. */
export function useDialogFocus(onEscape?: () => void) {
  const ref = useRef<HTMLElement>(null);
  const escRef = useRef(onEscape);
  escRef.current = onEscape;

  // autoFocus 입력이 포커스를 가로채기 전(초기 렌더 시점)에 복원 대상 요소를 캡처한다.
  const captured = useRef(false);
  const prevRef = useRef<HTMLElement | null>(null);
  if (!captured.current) {
    captured.current = true;
    prevRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }

  useEffect(() => {
    const el = ref.current;
    if (el) {
      dialogStack.push(el);
      if (!el.contains(document.activeElement)) el.focus();
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || !el) return;
      if (dialogStack[dialogStack.length - 1] !== el || el.closest("[inert]")) return;
      if (escRef.current) {
        e.preventDefault();
        escRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      if (el) {
        const idx = dialogStack.lastIndexOf(el);
        if (idx !== -1) dialogStack.splice(idx, 1);
      }
      const prev = prevRef.current;
      requestAnimationFrame(() => {
        if (prev && prev.isConnected && !prev.closest("[inert]")) prev.focus();
      });
    };
  }, []);

  return ref;
}

// 팝오버는 투명 창이라 셸에서 둥근 모서리 바탕을 칠하고, 큰 창 단독 화면(초기 설정 등)은 여백으로 중앙 배치한다.
export const shell = cn(
  "h-screen w-full overflow-y-auto flex flex-col items-center justify-between",
  "rounded-[var(--radius-window)]",
  "bg-bg text-ink-900",
  "px-6 py-7",
  "win:rounded-none win:px-10",
  "win:pt-[max(3.5rem,calc((100vh_-_640px)/2))] win:pb-[max(2.5rem,calc((100vh_-_640px)/2))]",
);

// 카드가 창보다 길 때 상단이 잘리지 않도록 items-start 와 카드의 my-auto 를 조합한다.
export const modalOverlay = cn(
  "fixed inset-0 z-50 overflow-y-auto flex items-start justify-center p-5",
  "rounded-[var(--radius-window)] bg-scrim backdrop-blur-sm",
  "win:rounded-none",
);

// 정적 색면(테두리·그림자 없음). 순백 바탕 위에서 면 대비로만 위계를 만든다.
export const cardBase = cn(
  "w-full",
  "bg-surface",
  "rounded-[var(--radius-card)]",
);

// 떠 있는 모달 카드(바탕색 판 + hairline + 떠 있는 그림자).
export const modalCard = cn(
  "relative w-full max-w-sm my-auto",
  "bg-bg border border-line rounded-[var(--radius-card)] shadow-[var(--shadow-lift)]",
);

export const enter = {
  initial: { opacity: 0, y: 6 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0, y: -6 },
  transition: { duration: 0.2, ease: [0.25, 0.1, 0.3, 1] as const },
};

export const inputBase = cn(
  "w-full h-11 px-3.5 rounded-[var(--radius-control)]",
  "bg-bg border border-line",
  "text-ink-900 placeholder:text-ink-300",
  "outline-none transition-colors duration-[var(--duration-base)]",
  "focus:border-ok",
);

export const primaryBtn = cn(
  "w-full h-11 inline-flex items-center justify-center gap-2",
  "text-md font-medium tracking-tight",
  "rounded-[var(--radius-control)]",
  "bg-ok text-ok-fg",
  "transition-colors duration-[var(--duration-base)]",
  "hover:not-disabled:bg-ok-hover",
  "disabled:opacity-40 disabled:cursor-not-allowed",
);

export const secondaryBtn = cn(
  "h-10 inline-flex items-center justify-center gap-2",
  "text-md font-medium tracking-tight",
  "rounded-[var(--radius-control)]",
  "bg-surface text-ink-900",
  "transition-colors duration-[var(--duration-base)]",
  "hover:not-disabled:bg-surface-hover",
  "disabled:opacity-45 disabled:cursor-not-allowed",
);

export function FlowIcon({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex justify-center">
      <div className="w-12 h-12 rounded-full flex items-center justify-center bg-ok-tint text-ok">
        {children}
      </div>
    </div>
  );
}

export function FieldHint({ children }: { children: React.ReactNode }) {
  return <p className="mt-1.5 text-sm text-danger">{children}</p>;
}

export function PwInput({
  id,
  value,
  onChange,
  placeholder,
  autoFocus,
  onEnter,
}: {
  id?: string;
  value: string;
  onChange: (v: string) => void;
  placeholder: string;
  autoFocus?: boolean;
  onEnter?: () => void;
}) {
  return (
    <input
      id={id}
      type="password"
      value={value}
      autoFocus={autoFocus}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => e.key === "Enter" && onEnter?.()}
      placeholder={placeholder}
      className={cn(inputBase, "text-md tracking-wide")}
    />
  );
}

export function CloseButton({ onClose }: { onClose: () => void }) {
  return (
    <button
      type="button"
      onClick={onClose}
      className={cn(
        "absolute top-4 right-4 p-1.5 rounded-full",
        "text-ink-500 hover:text-ink-900 hover:bg-surface-hover",
        "transition-colors duration-[var(--duration-base)]",
      )}
      aria-label={t("닫기", "Close")}
    >
      <X size={14} />
    </button>
  );
}

/** 헤더 우측 아이콘 버튼 (팝오버 상단 잠금·내역·백업·설정·창 열기 공용). */
export function HeaderIconButton({
  onClick,
  label,
  tone = "default",
  children,
}: {
  onClick: () => void;
  label: string;
  tone?: "default" | "danger";
  children: React.ReactNode;
}) {
  const toneClass =
    tone === "danger"
      ? "text-danger hover:bg-danger-tint"
      : "text-ink-500 hover:text-ink-900 hover:bg-surface";
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      title={label}
      className={cn(
        "inline-flex items-center justify-center w-7 h-7 rounded-full",
        "transition-colors duration-[var(--duration-base)]",
        toneClass,
      )}
    >
      {children}
    </button>
  );
}

export function ActionButton({
  icon,
  label,
  disabled,
  onClick,
  active,
}: {
  icon: React.ReactNode;
  label: string;
  disabled?: boolean;
  onClick?: () => void;
  active?: boolean;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className={cn(
        "h-11 inline-flex items-center justify-center gap-2",
        "text-md font-medium tracking-tight",
        "rounded-[var(--radius-control)]",
        active
          ? "bg-ok-tint text-ok"
          : "bg-surface text-ink-900 hover:not-disabled:bg-surface-hover",
        "transition-colors duration-[var(--duration-base)]",
        "disabled:opacity-45 disabled:cursor-not-allowed",
      )}
    >
      {icon}
      {label}
    </button>
  );
}

export function FaucetButton({
  icon,
  label,
  sub,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  sub: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "h-11 inline-flex items-center justify-center gap-2",
        "rounded-[var(--radius-control)]",
        "bg-bg border border-line text-ink-900",
        "transition-colors duration-[var(--duration-base)]",
        "hover:bg-surface-hover",
      )}
    >
      <span className="text-ink-500">{icon}</span>
      <span className="text-md font-medium tracking-tight">{label}</span>
      <span className="text-sm text-ink-500">{sub}</span>
    </button>
  );
}

/** 클라이언트 이름을 보기 좋게. 모르면 "AI". */
function prettyClient(c: string): string {
  if (!c) return "AI";
  const l = c.toLowerCase();
  if (l.includes("claude")) return "Claude";
  if (l.includes("cursor")) return "Cursor";
  if (l.includes("cline")) return "Cline";
  if (l.includes("windsurf")) return "Windsurf";
  return c;
}

/** AI 연결 배지(쓰는 중 / 준비됨 / 연결 필요). ready 미조회 시 깜빡임 방지를 위해 빈 공간을 유지한다. */
export function AgentBadge({
  connected,
  ready,
  client,
  onClick,
}: {
  connected: boolean;
  ready: boolean | null;
  client: string;
  onClick?: () => void;
}) {
  const name = prettyClient(client);
  if (!connected && ready === null) return <span className="h-[28px]" aria-hidden />;
  const state = connected ? "live" : ready ? "ready" : "needs";
  const title =
    state === "live"
      ? t(
          `${name}가 지금 이 지갑을 쓰고 있어요. 결제를 요청하면 승인 창이 떠요.`,
          `${name} is using this wallet right now. When it asks to pay, an approval window opens.`,
        )
      : state === "ready"
        ? t(
            "연결은 끝나 있어요. Claude를 켜면 알아서 붙고, Kura가 꺼져 있어도 결제를 요청할 때 깨워요.",
            "You're connected. Open Claude and it attaches on its own — it even wakes Kura when it needs to pay.",
          )
        : t(
            "아직 이 앱과 연결된 AI가 없어요. 누르면 한 번에 연결할 수 있어요.",
            "No AI is connected to this app yet. Tap to connect in one step.",
          );
  const className = cn(
    "inline-flex max-w-full min-w-0 items-center gap-1.5 px-3 py-1 rounded-[var(--radius-pill)]",
    "text-sm tracking-tight select-none",
    "transition-colors duration-[var(--duration-base)]",
    state === "live"
      ? "bg-ok-tint text-ok font-medium"
      : "bg-surface text-ink-500",
    onClick && "cursor-pointer hover:bg-ok-tint hover:text-ok",
  );
  const inner = (
    <>
      <Bot size={13} className="shrink-0" />
      {state === "live" ? (
        <>
          <span className="truncate">{t(`${name} 쓰는 중`, `${name} in use`)}</span>
          <span className="relative flex w-1.5 h-1.5 shrink-0" aria-hidden>
            <span className="absolute inline-flex w-full h-full rounded-full bg-ok opacity-60 animate-ping" />
            <span className="relative inline-flex w-1.5 h-1.5 rounded-full bg-ok" />
          </span>
        </>
      ) : state === "ready" ? (
        <>
          <span className="inline-flex w-1.5 h-1.5 shrink-0 rounded-full bg-ok opacity-75" aria-hidden />
          <span className="truncate">
            {t("준비됨 · Claude를 켜면 자동으로 붙어요", "Ready · attaches when you open Claude")}
          </span>
        </>
      ) : (
        <>
          <span className="truncate">{t("AI 연결 필요", "Connect an AI")}</span>
          <ChevronRight size={13} className="shrink-0" aria-hidden />
        </>
      )}
    </>
  );
  return onClick ? (
    <button type="button" onClick={onClick} title={title} className={className}>
      {inner}
    </button>
  ) : (
    <span title={title} className={className}>
      {inner}
    </span>
  );
}

export function Switch({
  checked,
  onToggle,
  label,
}: {
  checked: boolean;
  onToggle: () => void;
  label: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={onToggle}
      className={cn(
        "shrink-0 relative w-10 h-6 rounded-full transition-colors duration-[var(--duration-base)]",
        checked ? "bg-ok" : "bg-line",
      )}
    >
      <span
        className={cn(
          "absolute top-1 w-4 h-4 rounded-full bg-knob transition-all duration-[var(--duration-base)]",
          checked ? "left-5" : "left-1",
        )}
      />
    </button>
  );
}
