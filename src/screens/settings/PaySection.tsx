// 설정 «결제» 묶음 — 큰 창은 스위스 3열 그리드(무테두리 색면 숫자 칸), 팝오버는 기존 컴팩트 레이아웃 유지.

import { useRef, useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight, CreditCard, Plus } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import { chainFromId, type ChainConfig } from "@/lib/chain";
import type { Settings, SpendView, TrustedAddrs } from "@/lib/types";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { TokenIcon } from "@/components/TokenIcon";
import { AddressBookContent } from "./AddressBookContent";
import { LimitGroup, UnitInput } from "./Rows";
import { Row, RowGroup, Section, ToggleRow } from "./Section";
import type { BoolSettingKey } from "./settingsForm";

const SWISS_GRID = "grid grid-cols-1 min-[520px]:grid-cols-[minmax(0,1fr)_128px_128px] items-center gap-x-3 gap-y-2";

const SWISS_NUM_INPUT = cn(
  "h-10 w-full rounded-[var(--radius-control)] bg-surface px-3.5 text-right num text-md font-medium text-ink-900",
  "outline-none hover:bg-surface-hover focus:bg-bg focus:ring-2 focus:ring-ok/40",
  "transition-colors duration-[var(--duration-fast)]",
);

const hasUsed = (raw: string | undefined) => Boolean(raw && Number(raw) > 0);

function SwissLimitRow({
  lead, sub, singleLabel, dailyLabel, single, daily, onSingle, onDaily,
}: {
  lead: ReactNode;
  sub?: string | null;
  singleLabel: string;
  dailyLabel: string;
  single: string;
  daily: string;
  onSingle: (v: string) => void;
  onDaily: (v: string) => void;
}) {
  return (
    <div className={SWISS_GRID}>
      <div className="min-w-0">
        {lead}
        {sub && <p className="mt-0.5 text-sm text-ink-500 num">{sub}</p>}
      </div>
      <div className="grid grid-cols-2 gap-2.5 min-[520px]:contents">
        <label className="block">
          <span className="mb-1 block text-sm text-ink-500 min-[520px]:hidden">
            {t("하루 한도", "Per day")}
          </span>
          <input
            value={daily}
            onChange={(e) => onDaily(e.target.value)}
            inputMode="decimal"
            aria-label={dailyLabel}
            className={SWISS_NUM_INPUT}
          />
        </label>
        <label className="block">
          <span className="mb-1 block text-sm text-ink-500 min-[520px]:hidden">
            {t("1회 한도", "Per payment")}
          </span>
          <input
            value={single}
            onChange={(e) => onSingle(e.target.value)}
            inputMode="decimal"
            aria-label={singleLabel}
            className={SWISS_NUM_INPUT}
          />
        </label>
      </div>
    </div>
  );
}

export function PaySection({
  s, chain, spend, trusted, trustedError, setTrustedError,
  onRevokeTrusted, onRevokeTrustedSeller, onField, onToggle, onOpenAddressBook,
}: {
  s: Settings;
  chain: ChainConfig;
  spend: SpendView | null;
  trusted: TrustedAddrs | null;
  trustedError: string | null;
  setTrustedError: (error: string | null) => void;
  onRevokeTrusted: (addr: string) => Promise<void>;
  onRevokeTrustedSeller: (origin: string, payTo: string) => Promise<void>;
  onField: (key: keyof Settings, value: string) => void;
  onToggle: (key: BoolSettingKey) => void;
  onOpenAddressBook: () => void;
}) {
  const [bookOpen, setBookOpen] = useState(false);
  const [bookAdding, setBookAdding] = useState(false);
  const bookAddBtnRef = useRef<HTMLButtonElement>(null);

  // 허용 판매자·주소 제한은 자율 결제가 켜져 있을 때만 의미가 있어 꺼져 있으면 흐리게 둔다.
  const autoSingleOn = Number(s.auto_approve_usdc) > 0;
  const autoDailyOn = Number(s.auto_daily_usdc) > 0;
  const autopayOff = !(autoSingleOn && autoDailyOn);
  const autopayHint =
    autoDailyOn && !autoSingleOn
      ? t("1회 한도도 0보다 크게 입력하면 자율 결제가 켜집니다.", "Set a per-payment limit above 0 to enable autopay.")
      : autoSingleOn && !autoDailyOn
        ? t("하루 한도도 0보다 크게 입력하면 자율 결제가 켜집니다.", "Set a daily limit above 0 to enable autopay.")
        : null;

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

        {/* 자율 결제 — 같은 3열 수직 축으로 정렬 */}
        <div className="mt-10">
          <div className="flex items-baseline justify-between gap-3">
            <span className="text-md font-semibold tracking-tight text-ink-900">
              {t("자율 결제", "Autopay")}
            </span>
            {hasUsed(spend?.auto_usdc) && (
              <span className="text-sm text-ink-500 num">
                {t(`오늘 자율 ${fmtExact(spend?.auto_usdc)} 사용`, `${fmtExact(spend?.auto_usdc)} autopay today`)}
              </span>
            )}
          </div>
          <p className="mt-1 text-sm leading-relaxed text-ink-500">
            {t(
              "설정 금액 이하를 비밀번호 없이 승인합니다. (0이면 상시 비밀번호)",
              "Approves payments up to these limits without a password. (0 always asks.)",
            )}
          </p>

          <div className="mt-4">
            <SwissLimitRow
              lead={
                <span className="text-md font-medium text-ink-700">
                  {t("USDC 한도", "USDC limit")}
                </span>
              }
              singleLabel={t("자율 결제 1회 한도 (USDC)", "Autopay per-payment limit (USDC)")}
              dailyLabel={t("자율 결제 하루 한도 (USDC)", "Autopay daily limit (USDC)")}
              single={s.auto_approve_usdc}
              daily={s.auto_daily_usdc}
              onSingle={(v) => onField("auto_approve_usdc", v)}
              onDaily={(v) => onField("auto_daily_usdc", v)}
            />
          </div>

          {autopayHint && <p className="mt-2 text-sm text-ink-500">{autopayHint}</p>}

          <div className={cn("mt-3 transition-opacity duration-[var(--duration-base)]", autopayOff && "opacity-40")}>
            <ToggleRow
              title={t("허용 판매자·주소에만 자율 결제", "Allowed sellers & addresses only")}
              desc={t(
                "승인 창에서 허용한 판매자와 주소에만 적용합니다.",
                "Applies only to sellers and addresses you allowed in the approval window.",
              )}
              checked={s.auto_trusted_only}
              onToggle={() => onToggle("auto_trusted_only")}
            />
          </div>
        </div>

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

      <div className="mt-7 flex items-baseline justify-between gap-2">
        <span className="text-md font-medium tracking-tight text-ink-900">
          {t("자율 결제", "Autopay")}
        </span>
        <span className="text-sm text-ink-500 num">
          {t(`오늘 자율 ${fmtExact(spend?.auto_usdc)} 사용`, `${fmtExact(spend?.auto_usdc)} autopay today`)}
        </span>
      </div>
      <p className="mt-1.5 text-md leading-relaxed text-ink-500">
        {t(
          "설정 금액 이하를 자동으로 승인합니다. (0이면 상시 비밀번호)",
          "Approves payments up to the set limits automatically. (0 always asks for your password.)",
        )}
      </p>
      <div className="mt-4 grid grid-cols-2 gap-3">
        <UnitInput
          label={t("하루 한도", "Per day")}
          unit="USDC"
          value={s.auto_daily_usdc}
          onChange={(v) => onField("auto_daily_usdc", v)}
        />
        <UnitInput
          label={t("결제당 한도", "Per payment")}
          unit="USDC"
          value={s.auto_approve_usdc}
          onChange={(v) => onField("auto_approve_usdc", v)}
        />
      </div>
      {autopayHint && <p className="mt-2 text-sm text-ink-500">{autopayHint}</p>}

      <div className={cn("transition-opacity duration-[var(--duration-base)]", autopayOff && "opacity-40")}>
        <RowGroup>
          <ToggleRow
            title={t("허용 판매자·주소에만 자율 결제", "Allowed sellers & addresses only")}
            desc={t(
              "승인 창에서 허용한 판매자와 주소에만 자율 결제를 적용합니다.",
              "Applies autopay only to sellers and addresses you allowed in the approval window.",
            )}
            checked={s.auto_trusted_only}
            onToggle={() => onToggle("auto_trusted_only")}
          />
        </RowGroup>
      </div>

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
