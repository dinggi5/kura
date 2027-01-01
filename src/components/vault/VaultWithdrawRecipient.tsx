// 긴급 회수의 받는 주소 — 소유자 주소로 고정하거나 직접 입력하고, 직접 입력하면 송금과 같은 유사 주소 검사를 거친다.

import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { useSimilarAddress } from "@/lib/useSimilarAddress";
import { SimilarAddressAlert } from "@/components/SimilarAddressAlert";
import { FieldHint, inputBase } from "@/components/ui";

export function VaultWithdrawRecipient({
  owner, custom, value, valid, isSelf, touched, similar, onToggle, onChange, onTouch,
}: {
  owner: string;
  custom: boolean;
  value: string;
  valid: boolean;
  isSelf: boolean;
  touched: boolean;
  similar: ReturnType<typeof useSimilarAddress>;
  onToggle: () => void;
  onChange: (value: string) => void;
  onTouch: () => void;
}) {
  const check = similar.similarCheck;
  return (
    <div>
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm font-medium text-ink-700">{t("받는 주소", "Recipient address")}</span>
        <button type="button" onClick={onToggle} className="text-sm text-ink-500 hover:text-ink-900">
          {custom ? t("소유자 주소로 고정", "Use owner address") : t("다른 주소로 변경", "Use another address")}
        </button>
      </div>
      {custom ? (
        <>
          <input
            type="text"
            value={value}
            onChange={(e) => onChange(e.target.value)}
            onBlur={onTouch}
            spellCheck={false}
            autoCapitalize="off"
            placeholder="0x…"
            aria-label={t("받는 주소", "Recipient address")}
            className={cn(inputBase, "mt-1.5 font-mono text-sm", touched && (!valid || isSelf) && "border-danger")}
          />
          {touched && !valid && (
            <FieldHint>{t("올바른 Base(0x…) 주소를 입력하십시오.", "Enter a valid Base (0x…) address.")}</FieldHint>
          )}
          {touched && valid && isSelf && (
            <FieldHint>{t("금고 자신으로는 회수할 수 없습니다.", "Cannot withdraw to the vault itself.")}</FieldHint>
          )}
          {valid && !isSelf && similar.loading && (
            <p className="mt-1.5 text-sm text-ink-500">{t("주소 확인 중…", "Checking address…")}</p>
          )}
          {valid && !isSelf && similar.failed && (
            <FieldHint>
              {t("주소를 확인하지 못했습니다.", "Couldn't check the address.")}{" "}
              <button type="button" className="underline" onClick={similar.refresh}>{t("다시 확인", "Check again")}</button>
            </FieldHint>
          )}
          {valid && !isSelf && check && !similar.failed && (
            <div className="mt-2.5">
              <SimilarAddressAlert
                address={value.trim()}
                matches={check.matches}
                unreadable={check.unreadable}
                confirmed={similar.addrConfirmed}
                onConfirm={similar.setAddrConfirmed}
              />
            </div>
          )}
        </>
      ) : (
        <div className="mt-1.5 flex items-baseline justify-between gap-3 rounded-[var(--radius-control)] bg-surface px-3.5 py-2.5 text-sm">
          <span className="text-ink-500 shrink-0">{t("금고 소유자", "Vault owner")}</span>
          <span dir="ltr" className="font-mono text-ink-900 truncate" title={owner}>
            {shortenAddress(owner)}
          </span>
        </div>
      )}
    </div>
  );
}
