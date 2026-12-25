import { useEffect, useRef, useState } from "react";
import { t } from "@/lib/i18n";
import { isSealStale, sealAccept, sealInitialize, sealReset, sealRestore } from "@/lib/seal";
import { useSealContext } from "@/screens/wallet/useSeal";
import { recoveryActions, SealAlert, type Recovery } from "./seal/SealAlert";
import { SealPassword } from "./seal/SealPassword";

const commands = { restore: sealRestore, initialize: sealInitialize, accept: sealAccept, reset: sealReset };

export function SealDialogs() {
  const seal = useSealContext();
  const { prompt, check } = seal;
  const [choice, setChoice] = useState<{ action: Recovery; digest: string }>();
  const action = check && choice?.digest === check.digest
    ? recoveryActions(check).find((item) => item.name === choice.action.name)
    : undefined;
  const [message, setMessage] = useState<string>();
  const [busy, setBusy] = useState(false);
  const running = useRef(false);

  useEffect(() => {
    if (choice && !action) {
      setChoice(undefined);
      setMessage(t("검토 중 설정이 바뀌었습니다. 다시 확인하십시오.", "Settings changed during review. Check them again."));
    }
  }, [choice, action]);

  async function confirm(password: string) {
    if (!check?.digest || !action || running.current) return;
    running.current = true;
    setBusy(true);
    try {
      const next = await commands[action.name](password, check.digest);
      seal.recovered(next);
    } catch (e) {
      if (isSealStale(e)) {
        setMessage(t("검토 중 설정이 바뀌었습니다. 다시 확인하십시오.", "Settings changed during review. Check them again."));
        await seal.reload();
      } else {
        setMessage(t("설정을 적용하지 못했습니다. 비밀번호와 설정을 확인하십시오.",
          "Couldn't apply the settings. Check your password and settings."));
      }
    } finally {
      setChoice(undefined);
      setBusy(false);
      running.current = false;
    }
  }

  if (seal.recoveryOpen && check) {
    if (action) {
      return <SealPassword title={action.label} busy={busy} onCancel={() => setChoice(undefined)} onConfirm={confirm} />;
    }
    return (
      <SealAlert check={check} dismiss={seal.dismiss} reload={seal.reload} message={message}
        choose={(action) => {
          if (check.digest && !running.current) setChoice({ action, digest: check.digest });
        }} />
    );
  }
  if (prompt) {
    return <SealPassword key={prompt.id} title={prompt.title} onCancel={() => seal.answer(prompt.id, null)}
      onConfirm={(password) => seal.answer(prompt.id, password)} />;
  }
  return null;
}

export function SealBanner() {
  const seal = useSealContext();
  if (!seal.blocked) return null;
  return (
    <div role="alert" className="mx-auto win:mx-0 flex w-full max-w-md win:max-w-[600px] items-center gap-3 rounded-[var(--radius-card)] bg-danger-tint px-4 py-3 text-sm text-danger">
      <p className="min-w-0 flex-1">{seal.openError
        ? t("복구 창을 열지 못했습니다.", "Couldn't open recovery.")
        : t("설정 보호를 확인할 때까지 결제를 중지했습니다.", "Payments are paused until you review settings.")}</p>
      <button type="button" onClick={seal.show} className="shrink-0 font-medium underline">
        {t("복구 화면 열기", "Open recovery")}
      </button>
    </div>
  );
}
