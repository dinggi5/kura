// 새 온체인 금고 생성 폼 — 소유자 선택(내 지갑 vs 외부 콜드 지갑), 초기 정책, CREATE2 예측 주소.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { accountName, shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Account } from "@/lib/types";
import {
  extractVaultErrorDetail,
  generateVaultSalt,
  isValidEvmAddress,
  parseVaultErrorCode,
  validatePolicyDraft,
  type PolicyDraft,
} from "@/lib/vaultCore";
import { vaultErrorMessage } from "@/lib/vaultFormat";
import type { VaultAction } from "@/lib/vaultTypes";
import { FieldHint, inputBase, primaryBtn } from "@/components/ui";
import { VaultPolicyFields } from "./VaultPolicyFields";

type OwnerMode = "local" | "external";

export type CreateVaultDraft = {
  ownerMode: OwnerMode;
  localOwner: string;
  externalOwner: string;
  salt: string;
  policy: PolicyDraft;
};

export function VaultCreateForm({
  chainId,
  activeAccount,
  activeAddress,
  accounts,
  accountsVerified,
  initial,
  onSubmit,
}: {
  chainId: number;
  activeAccount: number;
  activeAddress: string;
  accounts: Account[];
  accountsVerified: boolean;
  initial?: CreateVaultDraft;
  onSubmit: (action: Extract<VaultAction, { kind: "create_vault" }>, draft: CreateVaultDraft) => void;
}) {
  // 계정 목록이 미인증이면 백엔드 verified_accounts 와 동일하게 계정 0 만 내부 소유자로 허용한다.
  const selectableAccounts = accountsVerified
    ? accounts
    : accounts.filter((a) => a.index === 0);
  const defaultLocalOwner = selectableAccounts[0]?.address ?? "";

  const [ownerMode, setOwnerMode] = useState<OwnerMode>(() =>
    initial?.ownerMode ?? (defaultLocalOwner ? "local" : "external"),
  );
  const [localOwner, setLocalOwner] = useState(() => initial?.localOwner || defaultLocalOwner);
  const [externalOwner, setExternalOwner] = useState(() => initial?.externalOwner ?? "");
  const [ownerTouched, setOwnerTouched] = useState(false);
  const [salt, setSalt] = useState(() => initial?.salt ?? generateVaultSalt());

  const [draft, setDraft] = useState<PolicyDraft>(() =>
    initial?.policy ?? {
      spender: activeAddress,
      destination: activeAddress,
      perTxLimitUsdc: "50",
      periodLimitUsdc: "200",
      periodDurationSecs: 86_400,
      validUntil: null,
    },
  );
  const [touched, setTouched] = useState<Partial<Record<keyof PolicyDraft, boolean>>>({});

  const owner = (ownerMode === "local" ? localOwner : externalOwner).trim();
  const ownerValid = isValidEvmAddress(owner);

  // 결정론적 CREATE2 예측 주소 조회(세대 격리 + 250ms 디바운스).
  const [predicted, setPredicted] = useState<string | null>(null);
  const [predicting, setPredicting] = useState(false);
  const [predictError, setPredictError] = useState<string | null>(null);
  const predictSeq = useRef(0);

  useEffect(() => {
    const seq = ++predictSeq.current;
    setPredicted(null);
    setPredictError(null);
    if (!ownerValid) {
      setPredicting(false);
      return;
    }
    setPredicting(true);
    const timer = setTimeout(() => {
      invoke<string>("predict_vault_address", {
        owner,
        salt,
        chainId,
        account: activeAccount,
      })
        .then((addr) => {
          if (predictSeq.current !== seq) return;
          setPredicted(addr);
        })
        .catch((e) => {
          if (predictSeq.current !== seq) return;
          const raw = String(e);
          setPredictError(vaultErrorMessage(parseVaultErrorCode(raw), extractVaultErrorDetail(raw)));
        })
        .finally(() => {
          if (predictSeq.current === seq) setPredicting(false);
        });
    }, 250);
    return () => {
      clearTimeout(timer);
      predictSeq.current += 1;
    };
  }, [owner, ownerValid, salt, chainId, activeAccount]);

  const validation = validatePolicyDraft(draft, predicted ?? undefined, Math.floor(Date.now() / 1000));
  const fieldErrors = validation.ok ? {} : validation.errors;

  function touch(field: keyof PolicyDraft) {
    setTouched((prev) => ({ ...prev, [field]: true }));
  }

  function submit() {
    setOwnerTouched(true);
    setTouched({
      spender: true,
      destination: true,
      perTxLimitUsdc: true,
      periodLimitUsdc: true,
      periodDurationSecs: true,
      validUntil: true,
    });
    if (!ownerValid || !validation.ok) return;
    onSubmit(
      {
        kind: "create_vault",
        owner,
        policy: validation.policy,
        salt,
      },
      { ownerMode, localOwner, externalOwner, salt, policy: draft },
    );
  }

  return (
    <div className="mt-4 space-y-5">
      <div>
        <span className="block text-sm font-medium text-ink-700">{t("금고 소유자 (owner)", "Vault owner")}</span>
        <div className="mt-1.5 grid grid-cols-2 gap-1.5 rounded-[var(--radius-control)] bg-surface p-1">
          <button
            type="button"
            disabled={!defaultLocalOwner}
            onClick={() => setOwnerMode("local")}
            className={cn(
              "h-9 rounded-lg text-sm font-medium transition-colors disabled:opacity-40",
              ownerMode === "local" ? "bg-bg text-ink-900" : "text-ink-500 hover:text-ink-900",
            )}
          >
            {t("이 지갑 계정", "This wallet")}
          </button>
          <button
            type="button"
            onClick={() => setOwnerMode("external")}
            className={cn(
              "h-9 rounded-lg text-sm font-medium transition-colors",
              ownerMode === "external" ? "bg-bg text-ink-900" : "text-ink-500 hover:text-ink-900",
            )}
          >
            {t("외부 콜드 지갑", "External wallet")}
          </button>
        </div>

        {ownerMode === "local" ? (
          <div className="mt-2.5 space-y-1.5">
            {selectableAccounts.length > 1 ? (
              <div className="flex flex-wrap gap-1.5">
                {selectableAccounts.map((a) => {
                  const selected = localOwner.toLowerCase() === a.address.toLowerCase();
                  return (
                    <button
                      key={a.index}
                      type="button"
                      onClick={() => setLocalOwner(a.address)}
                      className={cn(
                        "rounded-[var(--radius-pill)] px-3 py-1 text-sm transition-colors",
                        selected ? "bg-ok-tint text-ok font-medium" : "bg-surface text-ink-700 hover:bg-surface-hover",
                      )}
                    >
                      {accountName(a)} · <span className="font-mono">{shortenAddress(a.address)}</span>
                    </button>
                  );
                })}
              </div>
            ) : (
              <p dir="ltr" className="rounded-[var(--radius-control)] bg-surface px-3.5 py-2.5 font-mono text-sm text-ink-700 break-all">
                {localOwner}
              </p>
            )}
            <p className="text-sm leading-relaxed text-ink-500">
              {t(
                "이 지갑의 키가 새면 한도와 관계없이 금고도 비워질 수 있습니다. 큰 금액은 외부 지갑을 소유자로 두십시오.",
                "If this wallet's key leaks, the vault can be emptied regardless of its limits. For larger amounts, use an external wallet as owner.",
              )}
            </p>
            {!accountsVerified && accounts.length > 1 && (
              <p className="text-sm text-ink-500">
                {t(
                  "추가 계정을 소유자로 쓰려면 받기 화면에서 지갑 주소를 먼저 확인하십시오.",
                  "Verify your wallet accounts in Receive first to use additional accounts as owner.",
                )}
              </p>
            )}
          </div>
        ) : (
          <div className="mt-2.5">
            <input
              type="text"
              value={externalOwner}
              onChange={(e) => setExternalOwner(e.target.value)}
              onBlur={() => setOwnerTouched(true)}
              spellCheck={false}
              autoCapitalize="off"
              placeholder="0x…"
              className={cn(inputBase, "font-mono text-sm", ownerTouched && !ownerValid && "border-danger")}
            />
            <p className="mt-1.5 text-sm leading-relaxed text-ink-500">
              {t(
                "외부 지갑을 소유자로 지정하면 정책 수정·일시정지·회수는 그 지갑에서만 서명할 수 있습니다.",
                "With an external owner, policy changes, pausing, and withdrawals require signing from that wallet.",
              )}
            </p>
            {ownerTouched && !ownerValid && (
              <FieldHint>{t("올바른 Base(0x…) 소유자 주소를 입력하십시오.", "Enter a valid Base (0x…) owner address.")}</FieldHint>
            )}
          </div>
        )}
      </div>

      <VaultPolicyFields
        draft={draft}
        onChange={setDraft}
        errors={fieldErrors}
        touched={touched}
        onTouch={touch}
        accounts={accounts}
        accountsVerified={accountsVerified}
      />

      <div className="rounded-[var(--radius-control)] bg-surface px-3.5 py-3 text-sm">
        <div className="flex items-center justify-between gap-2">
          <span className="text-ink-500">{t("생성될 금고 주소", "Predicted vault address")}</span>
          <button
            type="button"
            onClick={() => setSalt(generateVaultSalt())}
            className="inline-flex items-center gap-1 text-sm font-medium text-ink-700 hover:text-ink-900"
          >
            <RefreshCw size={12} />
            {t("새 식별값", "New salt")}
          </button>
        </div>
        <div className="mt-1.5 min-h-[20px]">
          {predicting ? (
            <span className="inline-flex items-center gap-1.5 text-ink-500">
              <Loader2 size={12} className="animate-spin" />
              {t("주소 계산 중…", "Computing address…")}
            </span>
          ) : predicted ? (
            <p dir="ltr" className="font-mono text-sm text-ink-900 break-all select-text">
              {predicted}
            </p>
          ) : predictError ? (
            <p className="text-danger">{predictError}</p>
          ) : (
            <p className="text-ink-500">{t("유효한 소유자 주소를 입력하면 표시됩니다.", "Shown once a valid owner address is entered.")}</p>
          )}
        </div>
      </div>

      <button type="button" onClick={submit} className={primaryBtn}>
        {t("미리보기 확인", "Review preview")}
      </button>
    </div>
  );
}
