// 설정 «결제» 내부 자율 결제 블록 — 단일 스위치 · 테스트넷 무제한 가드 · 기본 접힘 «별도 소액 상한 두기».

import {
  isGlobalUsdcUnlimited,
  isLegacyHalfAutopay,
  isPositiveUsdc,
  parseUsdc,
  type AutopayErrors,
  type AutopayMode,
} from "@/lib/autopay";
import { cn } from "@/lib/cn";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Settings, SpendView } from "@/lib/types";
import { isWindow } from "@/lib/win";
import { SwissLimitRow, UnitInput } from "./Rows";
import { RowGroup, ToggleRow } from "./Section";
import type { BoolSettingKey } from "./settingsForm";
import type { AutopayTouched } from "./useSettingsForm";

const hasUsed = (raw: string | undefined) => Boolean(raw && Number(raw) > 0);

export function AutopayControls({
  s,
  spend,
  autopay,
  autopayErrors,
  autopayTouched,
  onField,
  onToggle,
  onToggleAutopay,
  onToggleAutopayCustom,
  onTouchAutopay,
}: {
  s: Settings;
  spend: SpendView | null;
  autopay: AutopayMode;
  autopayErrors: AutopayErrors;
  autopayTouched: AutopayTouched;
  onField: (key: keyof Settings, value: string) => void;
  onToggle: (key: BoolSettingKey) => void;
  onToggleAutopay: () => void;
  onToggleAutopayCustom: () => void;
  onTouchAutopay: (which: "single" | "daily") => void;
}) {
  const globalUnlimited = isGlobalUsdcUnlimited(s.single_usdc, s.daily_usdc);
  const globalReady = isPositiveUsdc(s.single_usdc) && isPositiveUsdc(s.daily_usdc);
  // 전역 한도가 0(무제한)이거나 유효하지 않을 때는 자율 결제 활성화를 차단한다(켜진 상태 끄기는 허용).
  const autopaySwitchDisabled = !autopay.enabled && (globalUnlimited || !globalReady);
  const customSwitchDisabled = autopay.custom && (globalUnlimited || !globalReady);

  // 전역 한도 초과·구버전 누락 오류는 즉시 알리고, 빈 값/0 입력 오류는 포커스 이탈·저장 시점에 표시한다.
  const gSingle = parseUsdc(s.single_usdc);
  const gDaily = parseUsdc(s.daily_usdc);
  const aSingle = parseUsdc(s.auto_approve_usdc);
  const aDaily = parseUsdc(s.auto_daily_usdc);
  const singleExceedsGlobal = gSingle !== null && gSingle > 0n && aSingle !== null && aSingle > gSingle;
  const dailyExceedsGlobal = gDaily !== null && gDaily > 0n && aDaily !== null && aDaily > gDaily;
  const legacyHalf = isLegacyHalfAutopay(s.auto_approve_usdc, s.auto_daily_usdc);

  const visibleSingleError =
    autopayErrors.single && (singleExceedsGlobal || autopayTouched.single) ? autopayErrors.single : null;
  const visibleDailyError =
    autopayErrors.daily && (dailyExceedsGlobal || legacyHalf || autopayTouched.daily)
      ? autopayErrors.daily
      : null;

  const autopayDesc =
    !autopay.enabled && globalUnlimited
      ? t(
          "전역 USDC 한도가 무제한(0)일 때는 자율 결제를 켤 수 없습니다.",
          "Autopay is unavailable while global USDC limits are unlimited (0).",
        )
      : !autopay.enabled && !globalReady
        ? t(
            "전역 USDC 한도를 0보다 크게 입력하면 자율 결제를 켤 수 있습니다.",
            "Enter global USDC limits above 0 to enable autopay.",
          )
        : autopay.enabled && autopay.custom
          ? t(
              "별도 소액 상한 이하의 허용된 AI 결제를 비밀번호 없이 승인합니다.",
              "Approves allowed AI payments up to your custom lower cap without a password.",
            )
          : autopay.enabled && globalReady
            ? t(
                `전역 USDC 한도(하루 ${fmtExact(s.daily_usdc)} · 1회 ${fmtExact(s.single_usdc)}) 이하를 비밀번호 없이 승인합니다.`,
                `Approves allowed AI payments within your global USDC limits (${fmtExact(s.daily_usdc)}/day · ${fmtExact(s.single_usdc)}/tx).`,
              )
            : t(
                "켜면 전역 USDC 한도 이하의 허용된 AI 결제를 비밀번호 없이 승인합니다.",
                "When on, approves allowed AI payments within your global USDC limits without a password.",
              );

  const customCapDesc = t(
    "전역 USDC 한도보다 작은 별도 상한을 둘 때만 켭니다.",
    "Turn on only if you want a lower cap than your global USDC limits.",
  );

  const customCapSub = hasUsed(spend?.auto_usdc)
    ? t(`오늘 자율 ${fmtExact(spend?.auto_usdc)} 사용`, `${fmtExact(spend?.auto_usdc)} autopay today`)
    : globalReady
      ? t(
          `최대 하루 ${fmtExact(s.daily_usdc)} · 1회 ${fmtExact(s.single_usdc)} USDC`,
          `Up to ${fmtExact(s.daily_usdc)}/day · ${fmtExact(s.single_usdc)}/tx`,
        )
      : null;

  if (isWindow) {
    return (
      <div className="mt-9">
        <ToggleRow
          title={t("자율 결제", "Autopay")}
          desc={autopayDesc}
          checked={autopay.enabled}
          disabled={autopaySwitchDisabled}
          onToggle={onToggleAutopay}
        />
        {autopayErrors.section && (
          <p role="alert" className="mt-1 text-sm text-danger">
            {autopayErrors.section}
          </p>
        )}

        {autopay.enabled && (
          <div className="mt-1">
            <ToggleRow
              title={t("별도 소액 상한 두기", "Set a lower autopay cap")}
              desc={customCapDesc}
              checked={autopay.custom}
              disabled={customSwitchDisabled}
              onToggle={onToggleAutopayCustom}
            />
            {autopay.custom && (
              <div className="mt-2 pb-2">
                <SwissLimitRow
                  lead={
                    <span className="text-md font-medium text-ink-700">
                      {t("자율 상한 (USDC)", "Autopay cap (USDC)")}
                    </span>
                  }
                  sub={customCapSub}
                  singleLabel={t("자율 결제 1회 상한 (USDC)", "Autopay per-payment cap (USDC)")}
                  dailyLabel={t("자율 결제 하루 상한 (USDC)", "Autopay daily cap (USDC)")}
                  single={s.auto_approve_usdc}
                  daily={s.auto_daily_usdc}
                  singleError={Boolean(visibleSingleError)}
                  dailyError={Boolean(visibleDailyError)}
                  onSingle={(v) => onField("auto_approve_usdc", v)}
                  onDaily={(v) => onField("auto_daily_usdc", v)}
                  onSingleBlur={() => onTouchAutopay("single")}
                  onDailyBlur={() => onTouchAutopay("daily")}
                />
                {visibleDailyError && (
                  <p role="alert" className="mt-2 text-sm text-danger">
                    {visibleDailyError}
                  </p>
                )}
                {visibleSingleError && (
                  <p role="alert" className="mt-1 text-sm text-danger">
                    {visibleSingleError}
                  </p>
                )}
              </div>
            )}
          </div>
        )}

        <div className={cn("mt-1 transition-opacity duration-[var(--duration-base)]", !autopay.enabled && "opacity-40")}>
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
    );
  }

  return (
    <RowGroup>
      <ToggleRow
        title={t("자율 결제", "Autopay")}
        desc={autopayDesc}
        checked={autopay.enabled}
        disabled={autopaySwitchDisabled}
        onToggle={onToggleAutopay}
      />
      {autopayErrors.section && (
        <p role="alert" className="px-3.5 pb-2 text-sm text-danger">
          {autopayErrors.section}
        </p>
      )}
      {autopay.enabled && (
        <>
          <ToggleRow
            title={t("별도 소액 상한 두기", "Set a lower autopay cap")}
            desc={customCapDesc}
            checked={autopay.custom}
            disabled={customSwitchDisabled}
            onToggle={onToggleAutopayCustom}
          />
          {autopay.custom && (
            <div className="px-3.5 pb-3">
              {customCapSub && <p className="mb-2 text-sm text-ink-500 num">{customCapSub}</p>}
              <div className="grid grid-cols-2 gap-3">
                <UnitInput
                  label={t("하루 한도", "Per day")}
                  unit="USDC"
                  value={s.auto_daily_usdc}
                  error={Boolean(visibleDailyError)}
                  onChange={(v) => onField("auto_daily_usdc", v)}
                  onBlur={() => onTouchAutopay("daily")}
                />
                <UnitInput
                  label={t("결제당 한도", "Per payment")}
                  unit="USDC"
                  value={s.auto_approve_usdc}
                  error={Boolean(visibleSingleError)}
                  onChange={(v) => onField("auto_approve_usdc", v)}
                  onBlur={() => onTouchAutopay("single")}
                />
              </div>
              {visibleDailyError && (
                <p role="alert" className="mt-2 text-sm text-danger">
                  {visibleDailyError}
                </p>
              )}
              {visibleSingleError && (
                <p role="alert" className="mt-1 text-sm text-danger">
                  {visibleSingleError}
                </p>
              )}
            </div>
          )}
        </>
      )}
      <div className={cn("transition-opacity duration-[var(--duration-base)]", !autopay.enabled && "opacity-40")}>
        <ToggleRow
          title={t("허용 판매자·주소에만 자율 결제", "Allowed sellers & addresses only")}
          desc={t(
            "승인 창에서 허용한 판매자와 주소에만 자율 결제를 적용합니다.",
            "Applies autopay only to sellers and addresses you allowed in the approval window.",
          )}
          checked={s.auto_trusted_only}
          onToggle={() => onToggle("auto_trusted_only")}
        />
      </div>
    </RowGroup>
  );
}
