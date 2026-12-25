// 복구 문구 백업 플로우(onboard는 생성 직후 확인 퀴즈 포함, review는 재열람 전용).
// 큰 창 review 모드는 RailPage 2단 틀(왼쪽 228px 보관 원칙 + 오른쪽 본문)로 다른 탭과 축을 통일한다.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Check, Eye, KeyRound, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { cardBase, enter, primaryBtn, shell, FlowIcon, PwInput } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { PageTitle, RailPage } from "@/components/win";
import { holdLangReload, t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { useWindowFocused } from "@/lib/useWindowAway";
import {
  BackupGuide,
  BackupQuiz,
  BackupWordsStep,
  makeChallenges,
  type Challenge,
} from "./backup/BackupParts";

type BackupStep = "password" | "loading" | "intro" | "words" | "verify" | "complete";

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
  const revealSeq = useRef(0);
  const focused = useWindowFocused();

  const clearSecrets = useCallback((resetToPassword: boolean) => {
    revealSeq.current += 1;
    setBusy(false);
    setPw("");
    setWords(null);
    setChallenges(null);
    setRevealed(false);
    if (resetToPassword) {
      setError(null);
      setStep("password");
    }
  }, []);

  useEffect(() => holdLangReload(), []);

  // 다른 앱으로 옮기면 표시 중인 복구 단어를 즉시 가린다.
  useEffect(() => {
    if (!focused) setRevealed(false);
  }, [focused]);

  // 창이 숨겨지면(⌘W 등) 민감한 복구 문구·비밀번호를 메모리에서 즉시 폐기한다.
  useEffect(() => {
    const onVis = () => {
      if (document.hidden && mode === "review") clearSecrets(true);
    };
    document.addEventListener("visibilitychange", onVis);
    return () => document.removeEventListener("visibilitychange", onVis);
  }, [clearSecrets, mode]);

  const n = words?.length ?? 12;

  const reveal = useCallback(async (password: string) => {
    const req = ++revealSeq.current;
    setBusy(true);
    setError(null);
    setPw("");
    try {
      const w = await invoke<string[]>("reveal_mnemonic", { password });
      if (revealSeq.current !== req || (mode === "review" && document.hidden)) return;
      setWords(w);
      setStep("intro");
    } catch (e) {
      if (revealSeq.current !== req) return;
      setError(String(e));
      setStep("password");
    } finally {
      if (revealSeq.current === req) setBusy(false);
    }
  }, [mode]);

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
    clearSecrets(false);
    onComplete();
  }

  function exitClean() {
    clearSecrets(false);
    onExit();
  }

  const wideReview = isWindow && mode === "review";

  const steps = (
    <>
      {step === "password" && (
        <>
          {wideReview ? (
            <PageTitle
              title={t("복구 문구 보기", "Show recovery phrase")}
              sub={t("키를 복호화하려면 비밀번호가 필요합니다.", "Your password is needed to decrypt the key.")}
            />
          ) : (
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
            </>
          )}
          <div className="mt-7">
            <PwInput
              value={pw}
              onChange={setPw}
              placeholder={t("비밀번호", "Password")}
              autoFocus
              onEnter={() => pw && !busy && void reveal(pw)}
            />
          </div>
          {error && <p className="mt-4 text-sm text-danger font-mono break-all">{error}</p>}
          <button type="button" onClick={() => void reveal(pw)} disabled={!pw || busy} className={cn(primaryBtn, "mt-6")}>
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
          {wideReview ? (
            <PageTitle
              title={t("복구 문구 백업", "Back up recovery phrase")}
              sub={t(
                `이 ${n}단어가 자산의 진짜 소유 증명입니다. 비밀번호를 잊어도 이 단어만으로 자산을 되찾을 수 있습니다.`,
                `These ${n} words are the real proof the funds are yours. Even if you forget your password, they bring the funds back.`,
              )}
            />
          ) : (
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
            </>
          )}
          <button type="button" onClick={() => setStep("words")} className={cn(primaryBtn, "mt-7")}>
            <Eye size={15} />
            {t(`${n}단어 보기`, `Show the ${n} words`)}
          </button>
        </>
      )}

      {step === "words" && words && (
        <BackupWordsStep
          words={words}
          n={n}
          revealed={revealed}
          flat={wideReview}
          mode={mode}
          busy={busy}
          error={error}
          onToggleReveal={() => setRevealed((v) => !v)}
          onReveal={() => setRevealed(true)}
          onStartQuiz={() => {
            setChallenges(makeChallenges(words));
            setStep("verify");
          }}
          onFinish={() => void finish()}
        />
      )}

      {step === "verify" && challenges && (
        <BackupQuiz
          challenges={challenges}
          hidden={!focused}
          onPass={() => {
            setStep("complete");
            void finish();
          }}
          onBack={() => setStep("words")}
        />
      )}

      {step === "complete" && (
        <>
          {error && <p role="alert" className="mt-4 text-sm text-danger font-mono break-all">{error}</p>}
          <button type="button" onClick={() => void finish()} disabled={busy} className={cn(primaryBtn, "mt-5")}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : <Check size={15} />}
            {busy ? t("저장 중…", "Saving…") : error ? t("다시 시도", "Retry") : t("완료", "Done")}
          </button>
        </>
      )}
    </>
  );

  // 큰 창 review 모드 — 설정·도움말과 같은 2단 틀(왼쪽 228px 회색 단 = 보관 원칙, 오른쪽 = 단계).
  if (wideReview) {
    return (
      <RailPage
        title={t("복구 문구 백업", "Back up recovery phrase")}
        nav={
          <div className="px-3 pt-2">
            <BackupGuide />
          </div>
        }
        compactNav={
          <div className="rounded-[var(--radius-card)] bg-surface px-4 py-3.5 max-w-[440px]">
            <BackupGuide />
          </div>
        }
      >
        <motion.div {...enter} className="max-w-[440px]">
          {steps}
        </motion.div>
      </RailPage>
    );
  }

  const cardBody = (
    <motion.section {...enter} className={cn(cardBase, "max-w-md px-7 py-8")}>
      {steps}
    </motion.section>
  );

  if (mode === "review") {
    return (
      <SubPageShell
        icon={<KeyRound size={13} />}
        title={t("복구 문구 백업", "Back up recovery phrase")}
        onClose={exitClean}
        closeDisabled={busy && step === "words"}
      >
        {cardBody}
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
          onClick={exitClean}
          disabled={busy && step === "complete"}
          className="text-sm text-ink-500 hover:text-ink-900 transition-colors"
        >
          {t("나중에", "Later")}
        </button>
      </header>
      {cardBody}
      <div />
    </main>
  );
}
