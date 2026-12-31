// 홈 명령 바 — 한 줄 색면 입력과 자동완성. 해석은 `lib/commandBar` 가, 실행은 부모가 맡는다.

import { useId, useMemo, useState, type RefObject } from "react";
import { Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import {
  defaultSuggestion, resolveCommand, suggestCommands,
  type CommandContext, type CommandName, type ResolvedCommand, type Suggestion,
} from "@/lib/commandBar";
import { t } from "@/lib/i18n";

const COMMAND_TEXT: Record<CommandName, string> = {
  run: t("서비스·규칙 실행", "Run a service or rule"),
  send: t("금액과 받는 사람을 채워 보내기", "Send with amount and recipient"),
  topup: t("금고에서 지갑으로 충전", "Top up from your vault"),
  balance: t("잔액 새로고침", "Refresh balance"),
  pause: t("자동화 일시정지·재개", "Pause or resume automation"),
  lock: t("긴급 잠금 켜기·해제", "Emergency lock on or off"),
};

export function CommandBar({
  context, disabled, running, inputRef, shortcut, onExecute, onEdit,
}: {
  context: CommandContext;
  disabled: boolean;
  running: boolean;
  inputRef: RefObject<HTMLInputElement | null>;
  shortcut: string;
  /** 실행했으면 true. 입력을 고쳐야 하면 false 를 돌려줘 적은 내용을 남긴다. */
  onExecute: (command: ResolvedCommand) => boolean;
  onEdit: () => void;
}) {
  const [value, setValue] = useState("");
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<string | null>(null);
  const listId = useId();

  const resolved = useMemo(() => resolveCommand(value, context), [value, context]);
  const list = useMemo(() => suggestCommands(value, context), [value, context]);
  // 목록은 열린 채로도 갱신되므로 위치가 아니라 항목으로 기억한다.
  const pickedAt = list.findIndex((s) => s.key === picked);
  const active = pickedAt >= 0 ? pickedAt : defaultSuggestion(resolved, list);
  const show = open && !disabled && list.length > 0;

  function edit(next: string) {
    setValue(next);
    setPicked(null);
    setOpen(true);
    onEdit();
  }

  function execute(command: ResolvedCommand) {
    if (disabled || running) return;
    if (!onExecute(command)) return;
    setValue("");
    setPicked(null);
    setOpen(false);
  }

  function choose(item: Suggestion) {
    if (item.kind === "target") return execute(item.command);
    edit(item.complete);
    inputRef.current?.focus();
  }

  function onKeyDown(e: React.KeyboardEvent<HTMLInputElement>) {
    // 한글 조합을 끝내는 Enter 는 실행으로 보지 않는다(WebKit 은 keyCode 229 로만 알린다).
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (list.length === 0) return;
      e.preventDefault();
      setOpen(true);
      const step = e.key === "ArrowDown" ? 1 : -1;
      const next = active < 0 ? (step > 0 ? 0 : list.length - 1) : (active + step + list.length) % list.length;
      setPicked(list[next].key);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const item = show && active >= 0 ? list[active] : undefined;
      if (item) choose(item);
      // 무엇을 실행할지 보이지 않는 채로 결제가 시작되지 않게, 닫힌 목록은 먼저 연다.
      else if (!show && (resolved.kind === "run_rule" || resolved.kind === "run_service")) setOpen(true);
      else {
        setOpen(true);
        execute(resolved);
      }
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (show) setOpen(false);
      else if (value) edit("");
      else e.currentTarget.blur();
    }
  }

  return (
    <div className="relative min-w-0">
      <input
        ref={inputRef}
        type="text"
        role="combobox"
        aria-label={t("명령 바", "Command bar")}
        aria-expanded={show}
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={show && active >= 0 ? `${listId}-${active}` : undefined}
        value={value}
        disabled={disabled}
        maxLength={200}
        spellCheck={false}
        autoCapitalize="none"
        autoCorrect="off"
        autoComplete="off"
        placeholder={t("서비스 실행 또는 / 명령", "Run a service or type /")}
        onChange={(e) => edit(e.target.value)}
        // 시트가 닫히며 포커스만 돌아올 때 후보가 결과를 가리지 않도록 포커스로는 열지 않는다.
        onClick={() => setOpen(true)}
        onBlur={() => { setOpen(false); setPicked(null); }}
        onKeyDown={onKeyDown}
        className={cn(
          "w-full h-11 pl-3.5 pr-16 rounded-[var(--radius-control)] bg-bg text-md text-ink-900",
          "placeholder:text-ink-500 outline-none focus:ring-2 focus:ring-ok/40",
          "transition-shadow duration-[var(--duration-fast)] disabled:opacity-45",
        )}
      />
      <span aria-hidden className="pointer-events-none absolute right-3.5 top-0 h-11 flex items-center text-sm text-ink-500">
        {running ? <Loader2 size={14} className="animate-spin" /> : shortcut}
      </span>
      <ul
        id={listId}
        role="listbox"
        aria-label={t("명령 후보", "Suggestions")}
        hidden={!show}
        className="absolute z-20 inset-x-0 top-full mt-2 p-1.5 rounded-[var(--radius-control)] bg-bg shadow-[var(--shadow-lift)]"
      >
        {show && list.map((item, i) => (
          <li
            key={item.key}
            id={`${listId}-${i}`}
            role="option"
            aria-selected={i === active}
            onMouseDown={(e) => e.preventDefault()}
            onMouseMove={() => { if (picked !== item.key) setPicked(item.key); }}
            onClick={() => choose(item)}
            className={cn(
              "flex items-baseline justify-between gap-3 min-w-0 px-3 py-2 rounded-[8px] cursor-pointer",
              i === active && "bg-surface",
            )}
          >
            <span className="min-w-0 truncate text-md text-ink-900">
              {item.kind === "command" ? item.complete.trim() : item.label}
            </span>
            <span className="shrink-0 text-sm text-ink-500">
              {item.kind === "command"
                ? COMMAND_TEXT[item.name]
                : item.command.kind === "run_rule"
                  ? t("규칙 실행", "Run rule")
                  : t("상한 정하고 실행", "Set a limit and run")}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
