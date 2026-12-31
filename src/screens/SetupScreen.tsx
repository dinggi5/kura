// 첫 진입 화면(새 지갑 생성, 복구 문구 가져오기, 평문 지갑 암호화).

import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Loader2, Lock, ShieldCheck, KeyRound, Download } from "lucide-react";
import { cn } from "@/lib/cn";
import type { WalletInfo, WalletStatus } from "@/lib/types";
import { markWelcomePending } from "@/lib/welcome";
import { cardBase, enter, inputBase, primaryBtn, shell, FieldHint, FlowIcon, PwInput } from "@/components/ui";
import { BackupFlow } from "@/screens/BackupFlow";
import { t } from "@/lib/i18n";
import { byOs } from "@/lib/platform";

// BIP-39 표준 단어 수. 실제 체크섬 검증은 백엔드에서 수행한다.
const VALID_WORD_COUNTS = [12, 15, 18, 21, 24];

export function SetupScreen({
  status,
  onDone,
}: {
  status: WalletStatus;
  onDone: (address: string, backedUp: boolean) => void;
}) {
  const isLegacy = status.state === "legacy";
  const [mode, setMode] = useState<"create" | "import">("create");
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [phrase, setPhrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [created, setCreated] = useState<{ address: string; pw: string } | null>(null);

  const isImport = !isLegacy && mode === "import";

  const tooShort = pw.length > 0 && pw.length < 8;
  const mismatch = pw2.length > 0 && pw !== pw2;
  const pwOk = pw.length >= 8 && pw === pw2;

  const wordCount = phrase.trim().split(/\s+/).filter(Boolean).length;
  const phraseOk = VALID_WORD_COUNTS.includes(wordCount);

  const canSubmit = pwOk && !busy;
  const canImport = pwOk && phraseOk && !busy;

  async function submit() {
    if (!canSubmit) return;
    setBusy(true);
    setError(null);
    try {
      const cmd = isLegacy ? "migrate_wallet" : "create_wallet";
      const w = await invoke<WalletInfo>(cmd, { password: pw });
      if (isLegacy) {
        onDone(w.address, false);
      } else {
        // 백업 도중 앱이 종료돼도 다음 실행에 투어가 뜨도록 생성 직후 예약한다.
        markWelcomePending(w.address);
        setCreated({ address: w.address, pw });
      }
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }

  async function submitImport() {
    if (!canImport) return;
    setBusy(true);
    setError(null);
    try {
      const w = await invoke<WalletInfo>("import_wallet", { password: pw, phrase });
      // create 경로는 BackupFlow가 비밀번호를 사용하므로 import 경로에서만 민감 상태를 비운다.
      setPhrase("");
      setPw("");
      setPw2("");
      onDone(w.address, true);
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }

  function switchMode(next: "create" | "import") {
    setMode(next);
    setError(null);
    setPhrase("");
  }

  if (created) {
    return (
      <BackupFlow
        mode="onboard"
        initialPassword={created.pw}
        onComplete={() => onDone(created.address, true)}
        onExit={() => onDone(created.address, false)}
      />
    );
  }

  const title = isImport
    ? t("복구 문구로 가져오기", "Import a recovery phrase")
    : isLegacy
      ? t("지갑을 비밀번호로 보호하기", "Protect your wallet with a password")
      : t("새 지갑 만들기", "Create a new wallet");

  return (
    <main className={shell}>
      <header className="w-full max-w-md flex items-center gap-2 text-sm font-medium text-ink-500">
        <span className="inline-block w-1.5 h-1.5 rounded-full bg-ok" aria-hidden />
        Kura
      </header>

      <motion.section {...enter} className={cn(cardBase, "max-w-md px-7 py-9")}>
        <FlowIcon>{isImport ? <KeyRound size={22} /> : <ShieldCheck size={22} />}</FlowIcon>

        <h1 className="mt-5 text-center text-lg font-semibold tracking-tight text-ink-900">{title}</h1>

        <p className="mt-2 text-center text-md leading-relaxed text-ink-500">
          {isImport ? (
            t(
              <>
                다른 지갑의 복구 문구(12~24단어)를 입력하면
                <br />그 지갑을 Kura로 가져옵니다. 새 비밀번호로 이 기기에 암호화됩니다.
              </>,
              <>
                Enter another wallet's recovery phrase (12–24 words)
                <br />to bring that wallet into Kura. It's encrypted on this {byOs("Mac", "PC")} with a new password.
              </>,
            )
          ) : isLegacy ? (
            t(
              <>
                지금은 키가 잠금 없이 저장돼 있습니다.
                <br />
                비밀번호로 암호화하면 이 비밀번호가 있어야만 보낼 수 있습니다.
              </>,
              <>
                Right now your key is stored unlocked.
                <br />
                Encrypt it with a password and nothing can be sent without that password.
              </>,
            )
          ) : (
            t(
              <>
                결제를 승인할 때마다 입력할 비밀번호를 정하십시오.
                <br />이 비밀번호로 키를 암호화해 저장합니다.
              </>,
              <>
                Choose the password you'll type for every payment.
                <br />Your key is stored encrypted with it.
              </>,
            )
          )}
        </p>

        {isImport && (
          <div className="mt-6">
            <textarea
              value={phrase}
              onChange={(e) => setPhrase(e.target.value)}
              rows={3}
              spellCheck={false}
              autoCapitalize="none"
              autoCorrect="off"
              placeholder={t(
                "복구 문구를 공백으로 구분해 입력하십시오",
                "Type your recovery phrase, words separated by spaces",
              )}
              className={cn(
                inputBase,
                "h-auto py-3 resize-none text-md leading-relaxed font-mono tracking-wide",
              )}
            />
            <div className="mt-1.5 flex items-center justify-between text-sm">
              <span className="text-ink-500">
                {t("주변에 보는 사람이 없는 곳에서 입력하십시오.", "Type this where nobody can see your screen.")}
              </span>
              {wordCount > 0 && (
                <span className={cn("tabular-nums font-medium", phraseOk ? "text-ok" : "text-ink-500")}>
                  {t(`단어 ${wordCount}개`, `${wordCount} words`)}
                </span>
              )}
            </div>
          </div>
        )}

        {!isImport && !isLegacy && (
          <p className="mt-3 text-center text-sm leading-relaxed text-ink-500">
            {t(
              "다음 단계에서 복구 문구 12단어를 백업합니다. 비밀번호를 잊으면 이 복구 문구로만 되찾을 수 있습니다(Kura 가져오기나 다른 BIP-39 표준 지갑).",
              "Next you'll back up your 12-word recovery phrase. If you forget your password, it's the only way back (Import here, or any standard BIP-39 wallet).",
            )}
          </p>
        )}

        <div className="mt-6 space-y-3">
          <PwInput
            value={pw}
            onChange={setPw}
            placeholder={
              isImport
                ? t("새 비밀번호 (8자 이상)", "New password (8 characters or more)")
                : t("비밀번호 (8자 이상)", "Password (8 characters or more)")
            }
            onEnter={() => document.getElementById("pw2")?.focus()}
          />
          {tooShort && <FieldHint>{t("8자 이상으로 정해 주십시오.", "Use at least 8 characters.")}</FieldHint>}
          <PwInput
            id="pw2"
            value={pw2}
            onChange={setPw2}
            placeholder={t("비밀번호 확인", "Confirm password")}
            onEnter={isImport ? submitImport : submit}
          />
          {mismatch && <FieldHint>{t("비밀번호가 서로 다릅니다.", "These don't match.")}</FieldHint>}
        </div>

        {error && <p className="mt-4 text-sm text-danger font-mono break-all">{error}</p>}

        <button
          type="button"
          onClick={isImport ? submitImport : submit}
          disabled={isImport ? !canImport : !canSubmit}
          className={cn(primaryBtn, "mt-6")}
        >
          {busy ? (
            <Loader2 size={15} className="animate-spin" />
          ) : isImport ? (
            <Download size={15} />
          ) : (
            <Lock size={15} />
          )}
          {isImport
            ? t("가져오기", "Import")
            : isLegacy
              ? t("비밀번호로 보호", "Protect with password")
              : t("지갑 만들기", "Create wallet")}
        </button>

        {!isLegacy && (
          <div className="mt-6 text-center">
            {isImport ? (
              <button
                type="button"
                onClick={() => switchMode("create")}
                disabled={busy}
                className="text-sm text-ink-500 hover:text-ink-900 transition-colors disabled:opacity-50"
              >
                {t("← 새 지갑 만들기로 돌아가기", "← Back to creating a new wallet")}
              </button>
            ) : (
              <button
                type="button"
                onClick={() => switchMode("import")}
                disabled={busy}
                className="text-sm text-ink-500 hover:text-ink-900 transition-colors disabled:opacity-50"
              >
                {t("이미 복구 문구가 있습니까?", "Already have a recovery phrase?")}{" "}
                <span className="font-medium text-ok">{t("가져오기", "Import it")}</span>
              </button>
            )}
          </div>
        )}
      </motion.section>

      <div />
    </main>
  );
}
