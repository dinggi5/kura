// 설정 «결제» 묶음 — 전역 한도(USDC · ETH) + 자율 결제 스위치 + 주소록.
// 큰 창은 스위스 3열 그리드(무테두리 색면 숫자 칸), 팝오버는 컴팩트 카드 레이아웃 유지.

import { useRef, useState } from "react";
import { ChevronDown, ChevronRight, CreditCard, Plus } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import type { AutopayErrors, AutopayMode } from "@/lib/autopay";
import { cn } from "@/lib/cn";
import { chainFromId, type ChainConfig } from "@/lib/chain";
import type { Settings, SpendView, TrustedAddrs } from "@/lib/types";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { TokenIcon } from "@/components/TokenIcon";
import { AddressBookContent } from "./AddressBookContent";
import { AutopayControls } from "./AutopayControls";
import { LimitGroup, SwissLimitRow } from "./Rows";
import { Row, RowGroup, Section } from "./Section";
import type { BoolSettingKey } from "./settingsForm";
import type { AutopayTouched } from "./useSettingsForm";

const hasUsed = (raw: string | undefined) => Boolean(raw && Number(raw) > 0);

export function PaySection({
  s,
  chain,
  spend,
  trusted,
  trustedError,
  setTrustedError,
  autopay,
  autopayErrors,
  autopayTouched,
  onRevokeTrusted,
  onRevokeTrustedSeller,
  onField,
  onToggle,
  onToggleAutopay,
  onToggleAutopayCustom,
  onTouchAutopay,
  onOpenAddressBook,
}: {
  s: Settings;
  chain: ChainConfig;
  spend: SpendView | null;
  trusted: TrustedAddrs | null;
  trustedError: string | null;
  setTrustedError: (error: string | null) => void;
  autopay: AutopayMode;
  autopayErrors: AutopayErrors;
  autopayTouched: AutopayTouched;
  onRevokeTrusted: (addr: string) => Promise<void>;
  onRevokeTrustedSeller: (origin: string, payTo: string) => Promise<void>;
  onField: (key: keyof Settings, value: string) => void;
  onToggle: (key: BoolSettingKey) => void;
  onToggleAutopay: () => void;
  onToggleAutopayCustom: () => void;
  onTouchAutopay: (which: "single" | "daily") => void;
  onOpenAddressBook: () => void;
}) {
  const [bookOpen, setBookOpen] = useState(false);
  const [bookAdding, setBookAdding] = useState(false);
  const bookAddBtnRef = useRef<HTMLButtonElement>(null);

  const { names } = useAddressBook();
  const bookSize = trusted === null ? 0 : new Set([...trusted.addrs, ...Object.keys(names)]).size;
  const sellerCount = trusted?.sellers.length ?? 0;
  const totalBookCount = bookSize + sellerCount;

  const addressBookDesc =
    trusted === null
      ? t("불러오는 중…", "Loading…")
      : totalBookCount === 0
        ? t("등록된 주소가 없습니다.", "No saved addresses yet.")
        : t(`${totalBookCount}개 등록됨`, `${totalBookCount} saved`);

  const autopayBlock = (
    <AutopayControls
      s={s}
      spend={spend}
      autopay={autopay}
      autopayErrors={autopayErrors}
      autopayTouched={autopayTouched}
      onField={onField}
      onToggle={onToggle}
      onToggleAutopay={onToggleAutopay}
      onToggleAutopayCustom={onToggleAutopayCustom}
      onTouchAutopay={onTouchAutopay}
    />
  );

  if (isWindow) {
    return (
      <Section
        icon={<CreditCard size={15} className="text-ok" />}
        title={t("결제", "Payments")}
        badge={chain.testnet ? chain.name : undefined}
      >
        <p className="text-md leading-relaxed text-ink-500">
          {chain.testnet
            ? t("한도를 넘으면 결제를 막습니다. (0이면 무제한)", "Payments over a limit are blocked. (0 means no limit.)")
            : t("한도를 넘으면 결제를 막습니다.", "Payments over a limit are blocked.")}
        </p>

        {/* 스위스 3열 한도 표 — 하루 한도(좌) · 1회 한도(우) + 무테두리 연회색 색면 입력 */}
        <div className="mt-7">
          <div className="pb-2.5 min-[520px]:grid min-[520px]:grid-cols-[minmax(0,1fr)_128px_128px] min-[520px]:items-baseline min-[520px]:gap-x-3">
            <span className="text-sm font-semibold text-ink-500">{t("결제 한도", "Limits")}</span>
            <span className="hidden min-[520px]:block pr-3.5 text-right text-sm text-ink-500">
              {t("하루 한도", "Per day")}
            </span>
            <span className="hidden min-[520px]:block pr-3.5 text-right text-sm text-ink-500">
              {t("1회 한도", "Per payment")}
            </span>
          </div>

          <div className="space-y-5 min-[520px]:space-y-3">
            <SwissLimitRow
              lead={
                <span className="inline-flex items-center gap-2.5 text-md font-semibold tracking-tight text-ink-900">
                  <TokenIcon symbol="USDC" official className="w-5 h-5" />
                  USDC
                </span>
              }
              sub={
                hasUsed(spend?.usdc)
                  ? t(`오늘 ${fmtExact(spend?.usdc)} 사용`, `${fmtExact(spend?.usdc)} used today`)
                  : null
              }
              singleLabel={t("USDC 1회 한도", "USDC per-payment limit")}
              dailyLabel={t("USDC 하루 한도", "USDC daily limit")}
              single={s.single_usdc}
              daily={s.daily_usdc}
              onSingle={(v) => onField("single_usdc", v)}
              onDaily={(v) => onField("daily_usdc", v)}
            />
            <SwissLimitRow
              lead={
                <span className="inline-flex items-center gap-2.5 text-md font-semibold tracking-tight text-ink-900">
                  <TokenIcon symbol="ETH" official className="w-5 h-5" />
                  ETH
                </span>
              }
              sub={
                hasUsed(spend?.eth)
                  ? t(`오늘 ${fmtExact(spend?.eth)} 사용`, `${fmtExact(spend?.eth)} used today`)
                  : null
              }
              singleLabel={t("ETH 1회 한도", "ETH per-payment limit")}
              dailyLabel={t("ETH 하루 한도", "ETH daily limit")}
              single={s.single_eth}
              daily={s.daily_eth}
              onSingle={(v) => onField("single_eth", v)}
              onDaily={(v) => onField("daily_eth", v)}
            />
          </div>
        </div>

        {autopayBlock}

        {/* 주소록 — 큰 창에서는 별도 모달 대신 인라인 접기/펼치기 */}
        <div className="mt-8">
          <div className="flex items-center justify-between gap-2">
            <button
              type="button"
              onClick={() => {
                setTrustedError(null);
                setBookOpen((o) => {
                  if (o) setBookAdding(false);
                  return !o;
                });
              }}
              aria-expanded={bookOpen}
              className="inline-flex items-center gap-1.5 text-md font-semibold text-ink-700 hover:text-ink-900 transition-colors"
            >
              {bookOpen ? <ChevronDown size={15} aria-hidden /> : <ChevronRight size={15} aria-hidden />}
              <span>{t("주소록", "Address book")}</span>
              {trusted !== null && totalBookCount > 0 && (
                <span className="text-sm font-normal text-ink-500 num">{totalBookCount}</span>
              )}
            </button>
            <button
              ref={bookAddBtnRef}
              type="button"
              disabled={!trusted}
              onClick={() => {
                setTrustedError(null);
                setBookOpen(true);
                setBookAdding(true);
              }}
              className={cn(
                "shrink-0 inline-flex items-center gap-1 h-7 px-2.5 rounded-[var(--radius-pill)]",
                "text-sm font-medium text-ink-500 hover:text-ink-900 hover:bg-surface transition-colors",
                "disabled:opacity-40 disabled:cursor-not-allowed",
              )}
            >
              <Plus size={13} aria-hidden />
              {t("주소 추가", "Add address")}
            </button>
          </div>
          {bookOpen && trusted && (
            <div className="mt-2">
              <AddressBookContent
                inline
                chainName={chainFromId(trusted.chain_id).name}
                trustedAddrs={trusted.addrs}
                trustedSellers={trusted.sellers}
                error={trustedError}
                setError={setTrustedError}
                onRevoke={onRevokeTrusted}
                onRevokeSeller={onRevokeTrustedSeller}
                adding={bookAdding}
                onAddingChange={setBookAdding}
                fallbackFocusRef={bookAddBtnRef}
              />
            </div>
          )}
        </div>
      </Section>
    );
  }

  return (
    <Section
      icon={<CreditCard size={15} className="text-ok" />}
      title={t("결제", "Payments")}
      badge={chain.testnet ? chain.name : undefined}
    >
      <p className="text-md leading-relaxed text-ink-500">
        {chain.testnet
          ? t("한도를 넘으면 결제를 막습니다. (0이면 무제한)", "Payments over a limit are blocked. (0 means no limit.)")
          : t("한도를 넘으면 결제를 막습니다.", "Payments over a limit are blocked.")}
      </p>

      <div className="mt-5 space-y-5">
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

      {autopayBlock}

      <RowGroup>
        <Row title={t("주소록", "Address book")} desc={addressBookDesc}>
          <button
            type="button"
            onClick={onOpenAddressBook}
            disabled={!trusted}
            className="shrink-0 text-sm font-medium text-ok disabled:text-ink-300 hover:underline transition-colors"
          >
            {t("관리", "Manage")}
          </button>
        </Row>
      </RowGroup>
    </Section>
  );
}
