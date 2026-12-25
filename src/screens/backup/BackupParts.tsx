// 복구 문구 백업 하위 조각 — 보관 안내(큰 창 왼쪽 단), 단어 표시 그리드, 확인 퀴즈.

import { useState } from "react";
import { ArrowLeft, Check, Eye, EyeOff, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { primaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";

export type Challenge = { index: number; answer: string; options: string[] };

function shuffle<T>(arr: T[]): T[] {
  const a = [...arr];
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

/** 12단어 중 3개를 골라 객관식 확인 문제를 만든다. */
export function makeChallenges(words: string[]): Challenge[] {
  const idxs = shuffle(words.map((_, i) => i)).slice(0, 3).sort((a, b) => a - b);
  return idxs.map((index) => {
    const answer = words[index];
    const decoyPool = shuffle([...new Set(words.filter((w) => w !== answer))]);
    const options = shuffle([answer, ...decoyPool.slice(0, 3)]);
    return { index, answer, options };
  });
}

/** 큰 창 백업 왼쪽 228px 단 — 복구 문구를 지키는 4가지 원칙. */
export function BackupGuide() {
  const items = [
    t("종이에 적기", "Write it on paper"),
    t("스크린샷 저장 금지", "No screenshots"),
    t("클립보드 복사 금지", "No copying to the clipboard"),
    t("안전한 곳에 보관", "Keep it somewhere safe"),
  ];
  return (
    <ol className="flex flex-col gap-3">
      {items.map((h, i) => (
        <li key={h} className="flex items-center gap-3">
          <span className="num w-6 h-6 shrink-0 rounded-full grid place-items-center text-sm bg-line/70 text-ink-700">
            {i + 1}
          </span>
          <p className="min-w-0 text-md text-ink-700">{h}</p>
        </li>
      ))}
    </ol>
  );
}

export function BackupWordsStep({
  words,
  n,
  revealed,
  flat,
  mode,
  busy,
  error,
  onToggleReveal,
  onReveal,
  onStartQuiz,
  onFinish,
}: {
  words: string[];
  n: number;
  revealed: boolean;
  flat: boolean;
  mode: "onboard" | "review";
  busy: boolean;
  error: string | null;
  onToggleReveal: () => void;
  onReveal: () => void;
  onStartQuiz: () => void;
  onFinish: () => void;
}) {
  return (
    <>
      <div className="flex items-center justify-between">
        <p className="text-sm font-medium text-ink-500">
          {t(`복구 문구 (${n}단어)`, `Recovery phrase (${n} words)`)}
        </p>
        <button
          type="button"
          onClick={onToggleReveal}
          className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ink-900 transition-colors"
        >
          {revealed ? <EyeOff size={13} /> : <Eye size={13} />}
          {revealed ? t("가리기", "Hide") : t("보기", "Show")}
        </button>
      </div>

      {/* 클립보드 매니저 저장 및 유니버설 클립보드 전파를 막기 위해 복사·선택을 차단한다. */}
      <div className="relative mt-4">
        <div className={cn("grid grid-cols-2 gap-2 transition-all select-none", !revealed && "blur-sm")}>
          {words.map((w, i) => (
            <div
              key={i}
              className={cn(
                "flex items-center gap-2.5 h-11 px-3 rounded-[var(--radius-control)]",
                flat ? "bg-surface" : "bg-bg border border-line",
              )}
            >
              <span className="w-4 text-right num text-sm text-ink-300">{i + 1}</span>
              {/* 가린 상태에서는 복구 문구 원문을 DOM에 올리지 않는다. */}
              <span className="font-mono text-md text-ink-900">{revealed ? w : "••••••"}</span>
            </div>
          ))}
        </div>
        {!revealed && (
          <button
            type="button"
            onClick={onReveal}
            className="absolute inset-0 flex items-center justify-center text-md text-ink-900"
          >
            <span className="inline-flex items-center gap-2 px-4 py-2 rounded-[var(--radius-pill)] bg-bg border border-line shadow-[var(--shadow-lift)]">
              <Eye size={14} /> {t("눌러서 보기", "Click to reveal")}
            </span>
          </button>
        )}
      </div>

      <p className={cn("mt-4 text-sm leading-relaxed text-ink-500", !flat && "text-center")}>
        {t(
          "번호 순서대로 종이에 적으십시오. 복구할 때는 순서까지 맞아야 합니다.",
          "Write them on paper in numbered order — recovery needs the order too.",
        )}
      </p>

      {mode === "onboard" ? (
        <button type="button" onClick={onStartQuiz} className={cn(primaryBtn, "mt-5")}>
          {t("다 적었습니다", "I've written them down")}
        </button>
      ) : (
        <>
          {error && <p role="alert" className="mt-4 text-sm text-danger font-mono break-all">{error}</p>}
          <button type="button" onClick={onFinish} disabled={busy} className={cn(primaryBtn, "mt-5")}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : <Check size={15} />}
            {busy ? t("저장 중…", "Saving…") : error ? t("다시 시도", "Retry") : t("완료", "Done")}
          </button>
        </>
      )}
    </>
  );
}

export function BackupQuiz({
  challenges,
  hidden,
  onPass,
  onBack,
}: {
  challenges: Challenge[];
  hidden: boolean;
  onPass: () => void;
  onBack: () => void;
}) {
  const [qi, setQi] = useState(0);
  const [wrong, setWrong] = useState(false);
  const c = challenges[qi];

  function pick(opt: string) {
    if (opt === c.answer) {
      setWrong(false);
      if (qi + 1 >= challenges.length) onPass();
      else setQi(qi + 1);
    } else {
      setWrong(true);
    }
  }

  return (
    <div>
      <div className="flex items-center gap-2">
        <button
          type="button"
          onClick={onBack}
          className="text-ink-500 hover:text-ink-900 transition-colors"
          aria-label={t("뒤로", "Back")}
        >
          <ArrowLeft size={16} />
        </button>
        <p className="text-sm font-medium text-ink-500">
          {t(`백업 확인 (${qi + 1}/${challenges.length})`, `Backup check (${qi + 1}/${challenges.length})`)}
        </p>
      </div>

      <p className="mt-6 text-center text-lg font-semibold tracking-tight text-ink-900">
        {t(
          <>
            <span className="num text-ok">{c.index + 1}</span>번째 단어는?
          </>,
          <>
            Which word is <span className="num text-ok">#{c.index + 1}</span>?
          </>,
        )}
      </p>

      {/* 보기도 복구 단어라 창이 포커스를 잃으면 함께 가린다. */}
      <div
        aria-hidden={hidden || undefined}
        className={cn("mt-5 grid grid-cols-2 gap-2.5 select-none transition-all", hidden && "blur-sm")}
      >
        {c.options.map((opt) => (
          <button
            key={opt}
            type="button"
            disabled={hidden}
            onClick={() => pick(opt)}
            className={cn(
              "h-11 rounded-[var(--radius-control)] font-mono text-md",
              "bg-bg border border-line text-ink-900",
              "transition-colors duration-[var(--duration-base)]",
              "hover:border-ok hover:text-ok",
            )}
          >
            {hidden ? "••••••" : opt}
          </button>
        ))}
      </div>

      {wrong && (
        <p className="mt-4 text-center text-sm text-danger">
          {t("틀렸습니다. 적은 단어를 보고 다시 고르십시오.", "Not that one. Check your notes and pick again.")}
        </p>
      )}
    </div>
  );
}
