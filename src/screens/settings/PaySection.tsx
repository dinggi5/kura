// 설정 «결제» 묶음 — 결제 한도 · 자율 결제 금액 · 주소록(신뢰 주소 포함).

import { CreditCard } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import type { ChainConfig } from "@/lib/chain";
import type { Settings, SpendView, TrustedAddrs } from "@/lib/types";
import { fmtExact } from "@/lib/format";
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
  // 신뢰 목록 제한은 자율 결제가 켜져 있을 때만 의미가 있어 꺼져 있으면 흐리게 둔다. 미리 맞춰 둘 수는 있다.
  const autopayOff = !(Number(s.auto_approve_usdc) > 0 && Number(s.auto_daily_usdc) > 0);
  const { names } = useAddressBook();
  const bookSize = trusted === null ? 0 : new Set([...trusted.addrs, ...Object.keys(names)]).size;
  const sellerCount = trusted?.sellers.length ?? 0;
  return (
    <Section
      icon={<CreditCard size={15} className="text-ok" />}
      title={t("결제", "Payments")}
      badge={chain.name}
    >
      <p className="text-sm leading-relaxed text-ink-500">
        {chain.testnet
          ? t("한도를 넘는 결제는 막습니다. (0이면 무제한)", "Payments over a limit are blocked. (0 means no limit.)")
          : t(
              "한도를 넘는 결제는 막습니다. (메인넷에서는 0으로 둘 수 없습니다)",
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

      <div className="mt-7 flex items-baseline justify-between gap-2">
        <span className="text-md font-medium tracking-tight text-ink-900">
          {t("자율 결제", "Autopay")}
        </span>
        <span className="text-sm text-ink-500 num">
          {t(`오늘 자율 ${fmtExact(spend?.auto_usdc)} 사용`, `${fmtExact(spend?.auto_usdc)} autopay today`)}
        </span>
      </div>
      <p className="mt-1.5 text-sm leading-relaxed text-ink-500">
        {t(
          "건당·하루 한도를 모두 0보다 크게 정해야 자율 결제가 켜집니다. (0이면 항상 비밀번호를 묻습니다)",
          "Set both per-payment and daily limits above 0 to enable autopay. (0 always asks for your password.)",
        )}
      </p>
      <div className="mt-3 grid grid-cols-2 gap-3">
        <UnitInput
          label={t("건당 한도", "Per-payment limit")}
          unit="USDC"
          value={s.auto_approve_usdc}
          onChange={(v) => onField("auto_approve_usdc", v)}
        />
        <UnitInput
          label={t("하루 한도", "Daily limit")}
          unit="USDC"
          value={s.auto_daily_usdc}
          onChange={(v) => onField("auto_daily_usdc", v)}
        />
      </div>
      {Number(s.auto_approve_usdc) > 0 && !(Number(s.auto_daily_usdc) > 0) && (
        <p className="mt-2 text-sm text-danger">
          {t(
            "자율 결제를 켜려면 하루 한도도 0보다 크게 입력하십시오.",
            "Set a daily limit above 0 to enable autopay.",
          )}
        </p>
      )}

      <div className={cn("transition-opacity duration-[var(--duration-base)]", autopayOff && "opacity-40")}>
        <RowGroup>
          <ToggleRow
            title={t("허용된 판매자·주소에만 자율 결제", "Autopay to allowed sellers & addresses only")}
            desc={t(
              "승인 창에서 명시적으로 허용한 x402 판매자(도메인·수취 주소 쌍)와 주소에만 자율 결제를 허용합니다.",
              "Autopay only goes to x402 sellers (domain + recipient pair) and addresses you explicitly allowed in the approval window.",
            )}
            checked={s.auto_trusted_only}
            onToggle={() => onToggle("auto_trusted_only")}
          />
        </RowGroup>
      </div>

      <RowGroup>
        <Row
          title={t("주소록 · 허용 판매자", "Address book · Allowed sellers")}
          desc={
            trusted === null
              ? t("불러오는 중…", "Loading…")
              : bookSize === 0 && sellerCount === 0
                ? t(
                    "아직 없습니다. 승인 창에서 자율 결제 허용을 선택하면 추가됩니다.",
                    "None yet. Select autopay allowance in the approval window to add one.",
                  )
                : t(
                    `허용 판매자 ${sellerCount}곳 · 주소 ${bookSize}곳 (신뢰 ${trusted.addrs.length}곳)`,
                    `${sellerCount} allowed sellers · ${bookSize} addresses (${trusted.addrs.length} trusted)`,
                  )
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
