import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t } from "@/lib/i18n";
import type { WalletStatus } from "@/lib/types";
import { primaryBtn, PwInput } from "./ui";

export function WalletPasswordAction({ label, run }: {
  label: string;
  run: (password: string) => Promise<void>;
}) {
  const [password, setPassword] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const running = useRef(false);

  async function submit() {
    if (!password || running.current) return;
    running.current = true;
    setBusy(true);
    setError("");
    setPassword("");
    try {
      await run(password);
    } catch (e) {
      setError(String(e));
    } finally {
      running.current = false;
      setBusy(false);
    }
  }

  return (
    <fieldset disabled={busy} className="min-w-0 space-y-3">
      <PwInput value={password} onChange={setPassword} onEnter={submit}
        placeholder={t("지갑 비밀번호", "Wallet password")} />
      {error && <p role="alert" className="break-all text-sm text-danger">{error}</p>}
      <button type="button" className={primaryBtn} disabled={busy || !password} onClick={submit}>
        {busy ? t("확인 중…", "Checking…") : label}
      </button>
    </fieldset>
  );
}

export function MigrationNotice({ onComplete }: { onComplete: (status: WalletStatus) => void }) {
  async function finish(password: string) {
    await invoke("migrate_wallet", { password });
    const status = await invoke<WalletStatus>("get_wallet_status");
    if (status.state !== "encrypted" || status.migration_pending !== false) {
      throw t("평문 지갑 파일을 삭제했는지 확인하지 못했습니다.", "Couldn't confirm removal of the unencrypted wallet file.");
    }
    onComplete(status);
  }

  return (
    <section className="mb-4 space-y-3 rounded-[var(--radius-card)] bg-danger-tint p-4 text-sm">
      <p role="alert" className="leading-relaxed text-ink-900">
        {t("암호화하지 않은 복구 문구가 이 기기에 남아 있습니다. 비밀번호를 입력하면 두 지갑의 복구 문구가 같은지 확인한 뒤 평문 파일을 삭제합니다.",
          "An unencrypted recovery phrase remains on this device. Enter your password to check that both wallets have the same phrase and delete the unencrypted file.")}
      </p>
      <WalletPasswordAction label={t("확인하고 평문 파일 삭제", "Verify and delete unencrypted file")} run={finish} />
    </section>
  );
}
