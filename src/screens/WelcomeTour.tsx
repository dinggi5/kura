// 첫 실행 환영 투어(지갑 생성 직후 1회). 충전·안전 콘텐츠는 helpContent.tsx 를 공유한다.

import { useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { ArrowLeft, ArrowRight, Check, Sparkles } from "lucide-react";
import { cn } from "@/lib/cn";
import { HELP_SECTIONS, type HelpSection } from "@/lib/helpContent";
import { cardBase, primaryBtn, secondaryBtn, shell, useDialogFocus, FlowIcon } from "@/components/ui";
import { FirstPaymentHint } from "@/components/FirstPaymentHint";
import { ConnectStep } from "@/screens/welcome/ConnectStep";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";

const byId = (id: string): HelpSection => HELP_SECTIONS.find((s) => s.id === id)!;

type Page =
  | { kind: "intro" }
  | { kind: "section"; section: HelpSection }
  | { kind: "connect" }
  | { kind: "outro" };

const PAGES: Page[] = [
  { kind: "intro" },
  { kind: "section", section: byId("fund") },
  { kind: "connect" },
  { kind: "section", section: byId("safety") },
  { kind: "outro" },
];

const slide = {
  enter: (d: number) => ({ opacity: 0, x: d * 20 }),
  center: { opacity: 1, x: 0 },
  exit: (d: number) => ({ opacity: 0, x: d * -20 }),
};

export function WelcomeTour({
  onDone,
  inert,
}: {
  onDone: () => void;
  inert?: boolean;
}) {
  const dialogRef = useDialogFocus();
  const [i, setI] = useState(0);
  const [dir, setDir] = useState(1);
  const [connectSettled, setConnectSettled] = useState(false);
  const page = PAGES[i];
  const deferring = page.kind === "connect" && !connectSettled;
  const last = i === PAGES.length - 1;

  const go = (next: number) => {
    setDir(next > i ? 1 : -1);
    setI(next);
  };

  return (
    <motion.main
      ref={dialogRef}
      tabIndex={-1}
      role="dialog"
      aria-modal={inert ? undefined : "true"}
      aria-label={t("Kura 환영 투어", "Welcome tour")}
      inert={inert ? true : undefined}
      className={cn(shell, "fixed inset-0 z-40 overflow-y-auto gap-4 outline-none")}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
    >
      <header className="w-full max-w-md flex items-center justify-between text-sm text-ink-500">
        <span className="flex items-center gap-2 font-medium text-ink-900">
          <span className="inline-block w-1.5 h-1.5 rounded-full bg-ok" aria-hidden />
          Kura
        </span>
        {!last && (
          <button
            type="button"
            onClick={onDone}
            className="text-sm text-ink-500 hover:text-ink-900 transition-colors"
          >
            {t("건너뛰기", "Skip")}
          </button>
        )}
      </header>

      <div className="w-full max-w-md min-h-[19rem] flex items-center">
        <AnimatePresence mode="wait" custom={dir}>
          <motion.section
            key={i}
            custom={dir}
            variants={slide}
            initial="enter"
            animate="center"
            exit="exit"
            transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
            className={cn(
              cardBase,
              "min-w-0",
              page.kind === "outro"
                ? "px-5 py-5 win:px-7 win:py-7"
                : page.kind === "connect"
                  ? "px-7 py-7"
                  : "px-7 py-9",
            )}
          >
            {page.kind === "intro" && (
              <div className="text-center">
                <FlowIcon>
                  <Sparkles size={22} />
                </FlowIcon>
                <h1 className="mt-5 text-lg font-semibold tracking-tight text-ink-900">
                  {t("Kura에 오신 것을 환영합니다", "Welcome to Kura")}
                </h1>
                <p className="mt-3 text-md leading-relaxed text-ink-500">
                  {t(
                    <>
                      AI가 결제를 <b className="font-semibold text-ink-900">요청</b>하고, 당신이{" "}
                      <b className="font-semibold text-ink-900">비밀번호로 승인</b>하는 지갑입니다.
                      <br />
                      열쇠는 이 컴퓨터를 떠나지 않습니다.
                    </>,
                    <>
                      A wallet where the AI <b className="font-semibold text-ink-900">asks</b> and you{" "}
                      <b className="font-semibold text-ink-900">approve with your password</b>.
                      <br />
                      The key never leaves this computer.
                    </>,
                  )}
                </p>
                <p className="mt-4 text-sm text-ink-500">
                  {t("몇 가지만 짚고 시작하겠습니다.", "A few things before you start.")}
                </p>
              </div>
            )}

            {page.kind === "section" && (
              <div>
                <FlowIcon>{page.section.icon}</FlowIcon>
                <h1 className="mt-5 text-center text-lg font-semibold tracking-tight text-ink-900">
                  {page.section.title}
                </h1>
                <div className="mt-4 text-sm leading-relaxed text-ink-500">{page.section.body}</div>
              </div>
            )}

            {page.kind === "connect" && (
              <div>
                <h1 className="text-center text-lg font-semibold tracking-tight text-ink-900">
                  {t("AI와 연결하시겠습니까?", "Connect your AI?")}
                </h1>
                <div className="mt-4 text-sm leading-relaxed text-ink-500">
                  <ConnectStep onSettled={() => setConnectSettled(true)} />
                </div>
              </div>
            )}

            {page.kind === "outro" && (
              <div className="text-center">
                <FlowIcon>
                  <Check size={22} />
                </FlowIcon>
                <h1 className="mt-3 win:mt-5 text-lg font-semibold tracking-tight text-ink-900">
                  {t("준비되었습니다", "You're set")}
                </h1>
                <p className="mt-2 win:mt-3 text-md leading-relaxed text-ink-500">
                  {t(
                    <>
                      받기로 USDC를 채우면 바로 쓸 수 있습니다.
                      <br />
                      궁금하면 언제든 <b className="font-semibold text-ink-900">도움말</b>을
                      열어 볼 수 있습니다.
                    </>,
                    <>
                      Top up from Receive and you're ready to go.
                      <br />
                      You can open <b className="font-semibold text-ink-900">Help</b> any time.
                    </>,
                  )}
                </p>
                <FirstPaymentHint surface="bg" compact={!isWindow} className="mt-4 win:mt-5 text-left" />
              </div>
            )}
          </motion.section>
        </AnimatePresence>
      </div>

      <div className="w-full max-w-md flex flex-col gap-5">
        <div className="flex justify-center gap-1.5">
          {PAGES.map((_, idx) => (
            <button
              key={idx}
              type="button"
              onClick={() => go(idx)}
              aria-label={t(`${idx + 1}페이지로`, `Go to page ${idx + 1}`)}
              className={cn(
                "h-1.5 rounded-full transition-all duration-[var(--duration-base)]",
                idx === i ? "w-5 bg-ok" : "w-1.5 bg-line hover:bg-ink-300",
              )}
            />
          ))}
        </div>

        <div className="flex items-center gap-3">
          {i > 0 ? (
            <button
              type="button"
              onClick={() => go(i - 1)}
              aria-label={t("이전", "Back")}
              className={cn(
                "shrink-0 inline-flex items-center justify-center w-11 h-11 rounded-[var(--radius-control)]",
                "bg-surface text-ink-500 hover:text-ink-900 hover:bg-surface-hover",
                "transition-colors duration-[var(--duration-base)]",
              )}
            >
              <ArrowLeft size={16} />
            </button>
          ) : (
            <div className="shrink-0 w-11" />
          )}

          <button
            type="button"
            autoFocus
            onClick={() => (last ? onDone() : go(i + 1))}
            className={cn(deferring ? cn(secondaryBtn, "h-11") : primaryBtn, "flex-1")}
          >
            {deferring ? (
              t("나중에", "Later")
            ) : last ? (
              <>
                <Check size={15} /> {t("시작하기", "Get started")}
              </>
            ) : (
              <>
                {t("다음", "Next")} <ArrowRight size={15} />
              </>
            )}
          </button>
        </div>
      </div>
    </motion.main>
  );
}
