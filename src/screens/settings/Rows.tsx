// 설정 줄 — 둘~셋 중 고르기 · 자동 잠금 · 언어 · 단위 입력 · 한도 묶음.

import { useState, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { cn } from "@/lib/cn";
import { fmtExact } from "@/lib/format";
import { inputBase } from "@/components/ui";
import { chooseLang, lang, t, type Lang } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { Row } from "./Section";

/** 둘~셋 중 하나 고르기 — 알약 안의 알약. */
export function Segmented({
  options,
  value,
  onPick,
  disabled,
}: {
  options: { value: string; label: string }[];
  value: string | null;
  onPick: (v: string) => void;
  disabled?: boolean;
}) {
  return (
    <div className="shrink-0 flex gap-1 p-1 rounded-[var(--radius-pill)] bg-surface">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          onClick={() => onPick(o.value)}
          aria-pressed={o.value === value}
          disabled={disabled}
          className={cn(
            "h-7 px-3 rounded-[var(--radius-pill)] text-sm tracking-tight",
            "transition-colors duration-[var(--duration-fast)]",
            "disabled:opacity-40 disabled:cursor-not-allowed",
            o.value === value
              ? "bg-bg text-ink-900 font-semibold border border-line/70"
              : "text-ink-500 hover:text-ink-900",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** 자동 잠금 — 목록에서 고른다. 목록 밖의 옛 값은 그 값을 한 칸 더 보여 준다. */
const LOCK_CHOICES: { mins: string; ko: string; en: string }[] = [
  { mins: "10", ko: "10분", en: "10 min" },
  { mins: "30", ko: "30분", en: "30 min" },
  { mins: "60", ko: "1시간", en: "1 hour" },
  { mins: "240", ko: "4시간", en: "4 hours" },
  { mins: "1440", ko: "1일", en: "1 day" },
  { mins: "10080", ko: "7일", en: "7 days" },
  { mins: "0", ko: "잠그지 않음", en: "Never" },
];

export function LockRow({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const v = value.trim();
  const known = LOCK_CHOICES.some((c) => c.mins === v);
  return (
    <Row
      title={t("자동 잠금", "Auto-lock")}
      desc={t(
        "마지막 결제 후 자율 결제를 자동으로 잠급니다.",
        "Automatically locks autopay after your last payment.",
      )}
    >
      <span className="relative shrink-0 inline-flex items-center">
        <select
          value={v}
          onChange={(e) => onChange(e.target.value)}
          aria-label={t("자동 잠금", "Auto-lock")}
          className={cn(
            "appearance-none h-9 rounded-[var(--radius-pill)] pl-4 pr-9 text-md text-ink-900 outline-none cursor-pointer",
            "bg-surface hover:bg-surface-hover focus:ring-2 focus:ring-ok/40 transition-colors duration-[var(--duration-fast)]",
          )}
        >
          {!known && <option value={v}>{t(`${v}분`, `${v} min`)}</option>}
          {LOCK_CHOICES.map((c) => (
            <option key={c.mins} value={c.mins}>
              {t(c.ko, c.en)}
            </option>
          ))}
        </select>
        <ChevronDown size={14} aria-hidden className="pointer-events-none absolute right-3 text-ink-500" />
      </span>
    </Row>
  );
}

/** 언어 — 폼 값이 아니라 앱 관리 칸이라 고른 즉시 저장하고 창을 새 언어로 다시 읽는다. */
export function LanguageRow({ dirty }: { dirty: boolean }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const current = lang();

  function pick(next: Lang) {
    if (next === current || busy || dirty) return;
    setBusy(true);
    setFailed(false);
    chooseLang(next, isWindow ? "settings:app" : undefined).catch(() => {
      setBusy(false);
      setFailed(true);
    });
  }

  return (
    <Row
      title={t("언어", "Language")}
      tone={failed ? "danger" : undefined}
      desc={
        failed
          ? t("언어를 저장하지 못해 그대로 두었습니다.", "Couldn't save the language, so nothing changed.")
          : dirty
            ? t("저장하지 않은 변경이 있습니다. 저장한 뒤 다시 시도하십시오.", "You have unsaved changes. Please save and try again.")
            : undefined
      }
    >
      <Segmented
        options={[
          { value: "ko", label: "한국어" },
          { value: "en", label: "English" },
        ]}
        value={current}
        onPick={(v) => pick(v as Lang)}
        disabled={dirty}
      />
    </Row>
  );
}

/** 단위가 붙는 숫자 입력 — 단위를 칸 안 오른쪽에 고정한다. */
export function UnitInput({
  label,
  unit,
  value,
  onChange,
  onBlur,
  error = false,
  intOnly = false,
}: {
  label: string;
  unit: string;
  value: string;
  onChange: (v: string) => void;
  onBlur?: () => void;
  error?: boolean;
  intOnly?: boolean;
}) {
  return (
    <label className="block">
      <span className="text-sm text-ink-500">{label}</span>
      <span className="relative block mt-1.5">
        <input
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onBlur={onBlur}
          aria-invalid={error || undefined}
          inputMode={intOnly ? "numeric" : "decimal"}
          className={cn(inputBase, "num text-md pr-14", error && "border-danger focus:border-danger")}
        />
        <span
          aria-hidden
          className="pointer-events-none absolute right-3.5 top-1/2 -translate-y-1/2 text-sm text-ink-300"
        >
          {unit}
        </span>
      </span>
    </label>
  );
}

/** 결제당 · 하루 한도 한 쌍과 오늘 쓴 금액. */
export function LimitGroup({
  token,
  single,
  daily,
  onSingle,
  onDaily,
  usedToday,
}: {
  token: string;
  single: string;
  daily: string;
  onSingle: (v: string) => void;
  onDaily: (v: string) => void;
  usedToday: string | undefined;
}) {
  return (
    <div>
      <div className="flex items-baseline justify-between">
        <span className="text-md font-medium tracking-tight text-ink-900">{token}</span>
        <span className="text-sm text-ink-500 num">
          {t(`오늘 ${fmtExact(usedToday)} 사용`, `${fmtExact(usedToday)} used today`)}
        </span>
      </div>
      <div className="mt-2 grid grid-cols-2 gap-3">
        <UnitInput label={t("하루 한도", "Per day")} unit={token} value={daily} onChange={onDaily} />
        <UnitInput label={t("결제당 한도", "Per payment")} unit={token} value={single} onChange={onSingle} />
      </div>
    </div>
  );
}

const SWISS_GRID = "grid grid-cols-1 min-[520px]:grid-cols-[minmax(0,1fr)_128px_128px] items-center gap-x-3 gap-y-2";

const SWISS_NUM_INPUT = cn(
  "h-10 w-full rounded-[var(--radius-control)] bg-surface px-3.5 text-right num text-md font-medium text-ink-900",
  "outline-none hover:bg-surface-hover focus:bg-bg focus:ring-2 focus:ring-ok/40",
  "transition-colors duration-[var(--duration-fast)]",
);

const SWISS_NUM_ERR = "ring-2 ring-danger/50 focus:ring-danger/60";

/** 큰 창 스위스 3열 한도 행(좌 라벨 · 중 하루 한도 · 우 1회 한도). */
export function SwissLimitRow({
  lead,
  sub,
  singleLabel,
  dailyLabel,
  single,
  daily,
  singleError,
  dailyError,
  onSingle,
  onDaily,
  onSingleBlur,
  onDailyBlur,
}: {
  lead: ReactNode;
  sub?: string | null;
  singleLabel: string;
  dailyLabel: string;
  single: string;
  daily: string;
  singleError?: boolean;
  dailyError?: boolean;
  onSingle: (v: string) => void;
  onDaily: (v: string) => void;
  onSingleBlur?: () => void;
  onDailyBlur?: () => void;
}) {
  return (
    <div className={SWISS_GRID}>
      <div className="min-w-0">
        {lead}
        {sub && <p className="mt-0.5 text-sm text-ink-500 num">{sub}</p>}
      </div>
      <div className="grid grid-cols-2 gap-2.5 min-[520px]:contents">
        <label className="block">
          <span className="mb-1 block text-sm text-ink-500 min-[520px]:hidden">
            {t("하루 한도", "Per day")}
          </span>
          <input
            value={daily}
            onChange={(e) => onDaily(e.target.value)}
            onBlur={onDailyBlur}
            aria-invalid={dailyError || undefined}
            inputMode="decimal"
            aria-label={dailyLabel}
            className={cn(SWISS_NUM_INPUT, dailyError && SWISS_NUM_ERR)}
          />
        </label>
        <label className="block">
          <span className="mb-1 block text-sm text-ink-500 min-[520px]:hidden">
            {t("1회 한도", "Per payment")}
          </span>
          <input
            value={single}
            onChange={(e) => onSingle(e.target.value)}
            onBlur={onSingleBlur}
            aria-invalid={singleError || undefined}
            inputMode="decimal"
            aria-label={singleLabel}
            className={cn(SWISS_NUM_INPUT, singleError && SWISS_NUM_ERR)}
          />
        </label>
      </div>
    </div>
  );
}
