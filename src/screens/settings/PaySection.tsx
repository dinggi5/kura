// 설정 «결제» 묶음 — 결제 한도 · 자율 결제 금액 · 주소록(신뢰 주소 포함).

import { CreditCard } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import type { ChainConfig } from "@/lib/chain";
import type { Settings, SpendView, TrustedAddrs } from "@/lib/types";
import { t } from "@/lib/i18n";
import { LimitGroup, UnitInput } from "./Rows";
import { Row, RowGroup, Section, ToggleRow } from "./Section";
import type { BoolSettingKey } from "./settingsForm";

export function PaySection({
  s,
  chain,
  spend,
  trusted,
  onField,
  onToggle,
  onOpenAddressBook,
}: {
  s: Settings;
  chain: ChainConfig;
  spend: SpendView | null;
  trusted: TrustedAddrs | null;
  onField: (key: keyof Settings, value: string) => void;
  onToggle: (key: BoolSettingKey) => void;
  onOpenAddressBook: () => void;
}) {
  // 신뢰 주소 제한은 자율 결제에만 의미가 있어 금액이 0(꺼짐)이면 흐리게 둔다. 미리 맞춰 둘 수는 있다.
  const autopayOff = !(Number(s.auto_approve_usdc) > 0);
  const { names } = useAddressBook();
  const bookSize = trusted === null ? 0 : new Set([...trusted.addrs, ...Object.keys(names)]).size;
  return (
    <Section
      icon={<CreditCard size={15} className="text-ok" />}
      title={t("결제", "Payments")}
      badge={chain.name}
    >
      <p className="text-sm leading-relaxed text-ink-500">
        {chain.testnet
          ? t("한도를 넘으면 결제를 막아줍니다. (0으로 두면 한도 무제한)", "Payments over a limit are blocked. (0 means no limit.)")
          : t(
              "한도를 넘으면 결제를 막아줍니다. (메인넷은 0으로 둘 수 없습니다)",
              "Payments over a limit are blocked. (0 isn't allowed on mainnet.)",
            )}
      </p>

      <div className="mt-4 space-y-5">
        <LimitGroup
          token="USDC"
          single={s.single_usdc}
          daily={s.daily_usdc}
          onSingle={(v) => onField("single_usdc", v)}
          onDaily={(v) => onField("daily_usdc", v)}
          usedToday={spend?.usdc}
        />
        <LimitGroup
          token="ETH"
          single={s.single_eth}
          daily={s.daily_eth}
          onSingle={(v) => onField("single_eth", v)}
          onDaily={(v) => onField("daily_eth", v)}
          usedToday={spend?.eth}
        />
      </div>

      <p className="mt-7 text-sm leading-relaxed text-ink-500">
        {t(
          "설정 금액 이하의 결제를 자동으로 승인합니다. (0으로 두면 상시 비밀번호)",
          "Payments up to the amount you set are approved automatically. (0 means always ask for the password.)",
        )}
      </p>
      <div className="mt-3 max-w-[calc(50%-6px)]">
        <UnitInput
          label={t("자율 결제 금액", "Autopay amount")}
          unit="USDC"
          value={s.auto_approve_usdc}
          onChange={(v) => onField("auto_approve_usdc", v)}
        />
      </div>

      <div className={cn("transition-opacity duration-[var(--duration-base)]", autopayOff && "opacity-40")}>
        <RowGroup>
          <ToggleRow
            title={t("신뢰 주소에만 자율 결제", "Autopay to trusted addresses only")}
            desc={t(
              "비밀번호로 승인한 적 있는 주소에만 자율 결제를 허용합니다. 새 주소는 첫 결제만 비밀번호가 필요합니다.",
              "Autopay only goes to addresses you've approved with your password before. A new address needs your password once.",
            )}
            checked={s.auto_trusted_only}
            onToggle={() => onToggle("auto_trusted_only")}
          />
        </RowGroup>
      </div>

      <RowGroup>
        <Row
          title={t("주소록", "Address book")}
          desc={
            trusted === null
              ? t("불러오는 중…", "Loading…")
              : bookSize === 0
                ? t("아직 없습니다. 비밀번호로 승인한 주소는 신뢰 주소로 추가됩니다.", "None yet. Addresses you approve with your password are added as trusted.")
                : t(`${bookSize}곳 · 신뢰 ${trusted.addrs.length}곳`, `${bookSize} · ${trusted.addrs.length} trusted`)
          }
        >
          <button
            type="button"
            onClick={onOpenAddressBook}
            disabled={!trusted}
            className="shrink-0 text-sm font-medium text-ok disabled:text-ink-300 hover:underline transition-colors"
          >
            {t("열기", "Open")}
          </button>
        </Row>
      </RowGroup>
    </Section>
  );
}
