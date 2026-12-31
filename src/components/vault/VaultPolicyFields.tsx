// 금고 생성 · 정책 수정 공용 충전 정책 입력 필드(스위스 2열 그리드 한도 + 기간·만료 프리셋).

import { useState } from "react";
import { ChevronDown, ChevronUp } from "lucide-react";
import { cn } from "@/lib/cn";
import { accountName, shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Account } from "@/lib/types";
import {
  composeDurationSecs,
  decomposeDurationSecs,
  type DurationUnit,
  type PolicyDraft,
  type PolicyFieldErrorCode,
} from "@/lib/vaultCore";
import { formatVaultTimestamp, policyFieldMessage } from "@/lib/vaultFormat";
import { FieldHint, inputBase } from "@/components/ui";

const PERIOD_PRESETS = [
  { secs: 3_600, label: () => t("1시간", "1h") },
  { secs: 86_400, label: () => t("1일", "1d") },
  { secs: 604_800, label: () => t("7일", "7d") },
  { secs: 2_592_000, label: () => t("30일", "30d") },
] as const;

type ExpiryMode = "unlimited" | "7d" | "30d" | "90d" | "custom";

function toLocalDateTimeValue(unixSecs: number): string {
  const d = new Date(unixSecs * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function fromLocalDateTimeValue(raw: string): number | null {
  if (!raw) return null;
  const ms = Date.parse(raw);
  if (!Number.isFinite(ms)) return null;
  return Math.floor(ms / 1000);
}

export function VaultPolicyFields({
  draft,
  onChange,
  errors,
  touched,
  onTouch,
  accounts,
  accountsVerified,
  defaultShowAdvanced = false,
}: {
  draft: PolicyDraft;
  onChange: (next: PolicyDraft) => void;
  errors: Partial<Record<keyof PolicyDraft, PolicyFieldErrorCode>>;
  touched: Partial<Record<keyof PolicyDraft, boolean>>;
  onTouch: (field: keyof PolicyDraft) => void;
  accounts: Account[];
  accountsVerified: boolean;
  defaultShowAdvanced?: boolean;
}) {
  const isPresetPeriod = PERIOD_PRESETS.some((p) => p.secs === draft.periodDurationSecs);
  const initialCustom = decomposeDurationSecs(draft.periodDurationSecs > 0 ? draft.periodDurationSecs : 86_400);
  const [customPeriod, setCustomPeriod] = useState(!isPresetPeriod);
  const [customValue, setCustomValue] = useState(() => String(initialCustom.value));
  const [customUnit, setCustomUnit] = useState<DurationUnit>(() => initialCustom.unit);
  const [expiryMode, setExpiryMode] = useState<ExpiryMode>(() =>
    draft.validUntil === null ? "unlimited" : "custom",
  );
  const [customDate, setCustomDate] = useState(() =>
    draft.validUntil ? toLocalDateTimeValue(draft.validUntil) : toLocalDateTimeValue(Math.floor(Date.now() / 1000) + 30 * 86_400),
  );
  const [showAdvanced, setShowAdvanced] = useState(defaultShowAdvanced);

  const errOf = (f: keyof PolicyDraft) => (touched[f] ? policyFieldMessage(errors[f]) : null);

  function pickPeriod(secs: number) {
    setCustomPeriod(false);
    onChange({ ...draft, periodDurationSecs: secs });
    onTouch("periodDurationSecs");
  }

  function pickExpiry(mode: ExpiryMode) {
    setExpiryMode(mode);
    const now = Math.floor(Date.now() / 1000);
    if (mode === "unlimited") {
      onChange({ ...draft, validUntil: null });
    } else if (mode === "7d") {
      onChange({ ...draft, validUntil: now + 7 * 86_400 });
    } else if (mode === "30d") {
      onChange({ ...draft, validUntil: now + 30 * 86_400 });
    } else if (mode === "90d") {
      onChange({ ...draft, validUntil: now + 90 * 86_400 });
    } else {
      const parsed = fromLocalDateTimeValue(customDate);
      onChange({ ...draft, validUntil: parsed ?? 0 });
    }
    onTouch("validUntil");
  }

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-2 gap-3">
        <div className="min-w-0">
          <label className="block text-sm font-medium text-ink-700">
            {t("1회 충전 한도 (USDC)", "Per-pull limit (USDC)")}
          </label>
          <input
            type="text"
            inputMode="decimal"
            value={draft.perTxLimitUsdc}
            onChange={(e) => onChange({ ...draft, perTxLimitUsdc: e.target.value })}
            onBlur={() => onTouch("perTxLimitUsdc")}
            placeholder="50"
            className={cn(inputBase, "mt-1.5 text-md num", errOf("perTxLimitUsdc") && "border-danger")}
          />
          {errOf("perTxLimitUsdc") && <FieldHint>{errOf("perTxLimitUsdc")}</FieldHint>}
        </div>

        <div className="min-w-0">
          <label className="block text-sm font-medium text-ink-700">
            {t("기간 한도 (USDC)", "Period limit (USDC)")}
          </label>
          <input
            type="text"
            inputMode="decimal"
            value={draft.periodLimitUsdc}
            onChange={(e) => onChange({ ...draft, periodLimitUsdc: e.target.value })}
            onBlur={() => onTouch("periodLimitUsdc")}
            placeholder="200"
            className={cn(inputBase, "mt-1.5 text-md num", errOf("periodLimitUsdc") && "border-danger")}
          />
          {errOf("periodLimitUsdc") && <FieldHint>{errOf("periodLimitUsdc")}</FieldHint>}
        </div>
      </div>

      <div>
        <span className="block text-sm font-medium text-ink-700">{t("한도 초기화 기간", "Limit reset period")}</span>
        <div className="mt-1.5 flex flex-wrap gap-1.5">
          {PERIOD_PRESETS.map((p) => {
            const active = !customPeriod && draft.periodDurationSecs === p.secs;
            return (
              <button
                key={p.secs}
                type="button"
                onClick={() => pickPeriod(p.secs)}
                className={cn(
                  "h-8 px-3 rounded-[var(--radius-pill)] text-sm font-medium transition-colors",
                  active ? "bg-ok-tint text-ok" : "bg-surface text-ink-700 hover:bg-surface-hover",
                )}
              >
                {p.label()}
              </button>
            );
          })}
          <button
            type="button"
            onClick={() => {
              setCustomPeriod(true);
              const parts = decomposeDurationSecs(draft.periodDurationSecs > 0 ? draft.periodDurationSecs : 86_400);
              setCustomValue(String(parts.value));
              setCustomUnit(parts.unit);
              onChange({ ...draft, periodDurationSecs: composeDurationSecs(String(parts.value), parts.unit) });
            }}
            className={cn(
              "h-8 px-3 rounded-[var(--radius-pill)] text-sm font-medium transition-colors",
              customPeriod ? "bg-ok-tint text-ok" : "bg-surface text-ink-700 hover:bg-surface-hover",
            )}
          >
            {t("직접 입력", "Custom")}
          </button>
        </div>
        {customPeriod && (
          <div className="mt-2 flex items-center gap-2">
            <input
              type="text"
              inputMode="numeric"
              value={customValue}
              onChange={(e) => {
                const raw = e.target.value;
                setCustomValue(raw);
                onChange({ ...draft, periodDurationSecs: composeDurationSecs(raw, customUnit) });
              }}
              onBlur={() => onTouch("periodDurationSecs")}
              placeholder="24"
              className={cn(inputBase, "h-9 w-24 text-md num")}
            />
            <select
              value={customUnit}
              aria-label={t("기간 단위", "Period unit")}
              onChange={(e) => {
                const unit = e.target.value as DurationUnit;
                setCustomUnit(unit);
                onChange({ ...draft, periodDurationSecs: composeDurationSecs(customValue, unit) });
                onTouch("periodDurationSecs");
              }}
              className={cn(inputBase, "h-9 w-24 px-2.5 text-sm cursor-pointer")}
            >
              <option value="sec">{t("초", "sec")}</option>
              <option value="min">{t("분", "min")}</option>
              <option value="hour">{t("시간", "hour")}</option>
              <option value="day">{t("일", "day")}</option>
            </select>
            <span className="text-sm text-ink-500">{t("최대 365일", "max 365d")}</span>
          </div>
        )}
        {errOf("periodDurationSecs") && <FieldHint>{errOf("periodDurationSecs")}</FieldHint>}
      </div>

      <div>
        <span className="block text-sm font-medium text-ink-700">{t("충전 허용 만료", "Pull permission expiry")}</span>
        <div className="mt-1.5 flex flex-wrap gap-1.5">
          {(
            [
              ["unlimited", t("무기한", "No expiry")],
              ["7d", t("7일", "7d")],
              ["30d", t("30일", "30d")],
              ["90d", t("90일", "90d")],
              ["custom", t("날짜 지정", "Pick date")],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => pickExpiry(id)}
              className={cn(
                "h-8 px-3 rounded-[var(--radius-pill)] text-sm font-medium transition-colors",
                expiryMode === id ? "bg-ok-tint text-ok" : "bg-surface text-ink-700 hover:bg-surface-hover",
              )}
            >
              {label}
            </button>
          ))}
        </div>
        {expiryMode === "custom" && (
          <input
            type="datetime-local"
            value={customDate}
            onChange={(e) => {
              setCustomDate(e.target.value);
              const parsed = fromLocalDateTimeValue(e.target.value);
              onChange({ ...draft, validUntil: parsed ?? 0 });
            }}
            onBlur={() => onTouch("validUntil")}
            className={cn(inputBase, "mt-2 h-10 text-sm num")}
          />
        )}
        {draft.validUntil !== null && draft.validUntil > 0 && expiryMode !== "custom" && (
          <p className="mt-1.5 text-sm text-ink-500 num">
            {t("만료 시각: ", "Expires: ")}
            {formatVaultTimestamp(draft.validUntil)}
          </p>
        )}
        {errOf("validUntil") && <FieldHint>{errOf("validUntil")}</FieldHint>}
      </div>

      <div>
        <button
          type="button"
          onClick={() => setShowAdvanced((v) => !v)}
          className="inline-flex items-center gap-1 text-sm font-medium text-ink-500 hover:text-ink-900 transition-colors"
        >
          {showAdvanced ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
          {t("충전 계정 · 받는 주소 설정", "Spender & destination addresses")}
        </button>

        {showAdvanced && (
          <div className="mt-3 space-y-3 rounded-[var(--radius-control)] bg-surface p-3.5">
            <div>
              <label className="block text-sm font-medium text-ink-700">
                {t("충전 실행 계정 (spender)", "Pull account (spender)")}
              </label>
              <input
                type="text"
                value={draft.spender}
                onChange={(e) => onChange({ ...draft, spender: e.target.value })}
                onBlur={() => onTouch("spender")}
                spellCheck={false}
                autoCapitalize="off"
                placeholder="0x…"
                className={cn(inputBase, "mt-1.5 h-10 font-mono text-sm", errOf("spender") && "border-danger")}
              />
              {accountsVerified && accounts.length > 1 && (
                <div className="mt-1.5 flex flex-wrap gap-1.5">
                  {accounts.map((a) => (
                    <button
                      key={a.index}
                      type="button"
                      onClick={() => {
                        onChange({ ...draft, spender: a.address });
                        onTouch("spender");
                      }}
                      className="rounded-[var(--radius-pill)] bg-bg px-2.5 py-0.5 text-sm text-ink-700 hover:text-ink-900 border border-line"
                    >
                      {accountName(a)} ({shortenAddress(a.address)})
                    </button>
                  ))}
                </div>
              )}
              {errOf("spender") && <FieldHint>{errOf("spender")}</FieldHint>}
            </div>

            <div>
              <label className="block text-sm font-medium text-ink-700">
                {t("충전 받는 주소 (destination)", "Pull destination")}
              </label>
              <input
                type="text"
                value={draft.destination}
                onChange={(e) => onChange({ ...draft, destination: e.target.value })}
                onBlur={() => onTouch("destination")}
                spellCheck={false}
                autoCapitalize="off"
                placeholder="0x…"
                className={cn(inputBase, "mt-1.5 h-10 font-mono text-sm", errOf("destination") && "border-danger")}
              />
              {errOf("destination") && <FieldHint>{errOf("destination")}</FieldHint>}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
