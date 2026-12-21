// 시드 백업 플로우(onboard는 생성 직후 확인 퀴즈 포함, review는 재열람 전용).

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { ArrowLeft, Check, Eye, EyeOff, KeyRound, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { cardBase, enter, primaryBtn, shell, FlowIcon, PwInput } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { useWindowFocused } from "@/lib/useWindowAway";

type BackupStep = "password" | "loading" | "intro" | "words" | "verify" | "complete";
type Challenge = { index: number; answer: string; options: string[] };

function shuffle<T>(arr: T[]): T[] {
  const a = [...arr];
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

function makeChallenges(words: string[]): Challenge[] {
  const idxs = shuffle(words.map((_, i) => i)).slice(0, 3).sort((a, b) => a - b);
  return idxs.map((index) => {
    const answer = words[index];
    const decoyPool = shuffle([...new Set(words.filter((w) => w !== answer))]);
    const options = shuffle([answer, ...decoyPool.slice(0, 3)]);
    return { index, answer, options };
  });
}

export function BackupFlow({
  mode,
  initialPassword,
  onComplete,
  onExit,
}: {
  mode: "onboard" | "review";
  initialPassword?: string;
  onComplete: () => void;
  onExit: () => void;
}) {
  const [step, setStep] = useState<BackupStep>(initialPassword ? "loading" : "password");
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [words, setWords] = useState<string[] | null>(null);
  const [revealed, setRevealed] = useState(false);
  const [challenges, setChallenges] = useState<Challenge[] | null>(null);
  // 다른 앱으로 옮기거나 창이 가려지면 단어를 다시 가린다(화면 공유·어깨 너머 노출).
  const focused = useWindowFocused();
  useEffect(() => {
    if (!focused) setRevealed(false);
  }, [focused]);
  // 가져온 지갑은 15~24단어일 수 있으므로 복호화 전까지 기본값 12를 사용한다.
  const n = words?.length ?? 12;

  const reveal = useCallback(async (password: string) => {
    setBusy(true);
    setError(null);
    try {
      const w = await invoke<string[]>("reveal_mnemonic", { password });
      setWords(w);
      setStep("intro");
    } catch (e) {
      setError(String(e));
      setStep("password");
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    if (initialPassword) void reveal(initialPassword);
  }, [initialPassword, reveal]);

  async function finish() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await invoke("mark_backed_up");
    } catch (e) {
      setError(String(e));
      return;
    } finally {
      setBusy(false);
    }
    onComplete();
  }

  // 큰 창 review 모드는 64px 레일 안 평평한 여백 위계로 렌더링하고, 온보드/팝오버는 카드 셸을 쓴다.
  const flatWindowReview = isWindow && mode === "review";

  const body = (
    <motion.section
      {...enter}
      className={cn(
        flatWindowReview
          ? "w-full max-w-md mx-auto py-4"
          : cn(cardBase, "max-w-md px-7 py-8"),
      )}
    >
      {step === "password" && (
        <>
          <FlowIcon>
            <KeyRound size={22} />
          </FlowIcon>
          <h1 className="mt-5 text-center text-lg font-semibold tracking-tight text-ink-900">
            {t("복구 문구 보기", "Show recovery phrase")}
          </h1>
          <p className="mt-2 text-center text-md leading-relaxed text-ink-500">
            {t("키를 복호화하려면 비밀번호가 필요합니다.", "Your password is needed to decrypt the key.")}
          </p>
          <div className="mt-7">
            <PwInput
              value={pw}
              onChange={setPw}
              placeholder={t("비밀번호", "Password")}
              autoFocus
              onEnter={() => pw && reveal(pw)}
            />
          </div>
          {error && <p className="mt-4 text-sm text-danger font-mono break-all">{error}</p>}
          <button type="button" onClick={() => reveal(pw)} disabled={!pw || busy} className={cn(primaryBtn, "mt-6")}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : <Eye size={15} />}
            {t("단어 보기", "Show words")}
          </button>
        </>
      )}

      {step === "loading" && (
        <div className="flex flex-col items-center py-10">
          <Loader2 size={26} className="animate-spin text-ok" />
          <p className="mt-4 text-md text-ink-500">{t("복구 문구를 불러오는 중…", "Loading recovery phrase…")}</p>
          {error && <p className="mt-4 text-sm text-danger font-mono break-all">{error}</p>}
        </div>
      )}

      {step === "intro" && (
        <>
          <FlowIcon>
            <KeyRound size={22} />
          </FlowIcon>
          <h1 className="mt-5 text-center text-lg font-semibold tracking-tight text-ink-900">
            {t("복구 문구 백업", "Back up recovery phrase")}
          </h1>
          <p className="mt-3 text-center text-md leading-relaxed text-ink-500">
            {t(
              <>
                이 {n}단어가 자산의 <b className="font-semibold text-ink-900">진짜 소유 증명</b>
                입니다. 비밀번호를 잊어도 이 단어만 있으면 가져오기나 다른 표준 지갑에서 자산을
                되찾을 수 있습니다.
              </>,
              <>
                These {n} words are{" "}
                <b className="font-semibold text-ink-900">the real proof the funds are yours</b>.
                Even if you forget your password, they bring the funds back — here through Import,
                or in any standard wallet.
              </>,
            )}
          </p>
          <ul className="mt-5 space-y-2 text-sm leading-relaxed text-ink-500">
            <li>{t("• 종이에 적어 안전한 곳에 보관하십시오.", "• Write them on paper and keep it somewhere safe.")}</li>
            <li>{t("• 누구에게도 보여 주지 마십시오. 이 단어가 곧 자산입니다.", "• Never show them to anyone. These words are the funds.")}</li>
            <li>{t("• 스크린샷·캡처는 피하십시오.", "• Avoid screenshots and screen recordings.")}</li>
          </ul>
          <button type="button" onClick={() => setStep("words")} className={cn(primaryBtn, "mt-7")}>
            <Eye size={15} />
            {t(`${n}단어 보기`, `Show the ${n} words`)}
          </button>
        </>
      )}

      {step === "words" && words && (
        <>
          <div className="flex items-center justify-between">
            <p className="text-sm font-medium text-ink-500">
              {t(`복구 문구 (${n}단어)`, `Recovery phrase (${n} words)`)}
            </p>
            <button
              type="button"
              onClick={() => setRevealed((v) => !v)}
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
                    flatWindowReview ? "bg-surface" : "bg-bg border border-line",
                  )}
                >
                  <span className="w-4 text-right num text-sm text-ink-500">{i + 1}</span>
                  <span className="font-mono text-md text-ink-900">{w}</span>
                </div>
              ))}
            </div>
            {!revealed && (
              <button
                type="button"
                onClick={() => setRevealed(true)}
                className="absolute inset-0 flex items-center justify-center text-md text-ink-900"
              >
                <span className="inline-flex items-center gap-2 px-4 py-2 rounded-[var(--radius-pill)] bg-bg border border-line shadow-[var(--shadow-lift)]">
                  <Eye size={14} /> {t("눌러서 보기", "Click to reveal")}
                </span>
              </button>
            )}
          </div>

          <p className="mt-4 text-center text-sm leading-relaxed text-ink-500">
            {t(
              "번호 순서대로 종이에 적으십시오. 복구할 때는 순서까지 맞아야 합니다.",
              "Write them on paper in numbered order — recovery needs the order too.",
            )}
          </p>

          {mode === "onboard" && (
            <button
              type="button"
              onClick={() => {
                setChallenges(makeChallenges(words));
                setStep("verify");
              }}
              className={cn(primaryBtn, "mt-5")}
            >
              {t("다 적었습니다", "I've written them down")}
            </button>
          )}
        </>
      )}

      {step === "verify" && challenges && (
        <BackupQuiz
          challenges={challenges}
          hidden={!focused}
          onPass={() => { setStep("complete"); void finish(); }}
          onBack={() => setStep("words")}
        />
      )}

      {(step === "complete" || (mode === "review" && step === "words")) && (
        <>
          {error && <p role="alert" className="mt-4 text-sm text-danger font-mono break-all">{error}</p>}
          <button type="button" onClick={finish} disabled={busy} className={cn(primaryBtn, "mt-5")}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : <Check size={15} />}
            {busy ? t("저장 중…", "Saving…") : error ? t("다시 시도", "Retry") : t("확인했습니다", "Done")}
          </button>
        </>
      )}
    </motion.section>
  );

  if (mode === "review") {
    return (
      <SubPageShell
        icon={<KeyRound size={isWindow ? 18 : 13} />}
        title={t("복구 문구 백업", "Back up recovery phrase")}
        onClose={isWindow ? undefined : onExit}
        closeDisabled={busy && step === "words"}
      >
        {body}
      </SubPageShell>
    );
  }

  return (
    <main className={shell}>
      <header className="w-full max-w-md flex items-center justify-between text-sm text-ink-500">
        <span className="flex items-center gap-2 font-medium text-ink-900">
          <KeyRound size={13} className="text-ok" />
          {t("복구 문구 백업", "Back up recovery phrase")}
        </span>
        <button
          type="button"
          onClick={onExit}
          disabled={busy && step === "complete"}
          className="text-sm text-ink-500 hover:text-ink-900 transition-colors"
        >
          {t("나중에", "Later")}
        </button>
      </header>
      {body}
      <div />
    </main>
  );
}

function BackupQuiz({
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
            {opt}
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
