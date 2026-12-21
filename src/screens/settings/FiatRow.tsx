// 보조 통화 — 폼 값이 아니라 앱 관리 칸이라 고른 즉시 저장한다.

import { useState } from "react";
import { ChevronDown } from "lucide-react";
import { cn } from "@/lib/cn";
import { chooseFiat, FIATS, type Fiat } from "@/lib/fiat";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { Row } from "./Section";

const OFF = "off";

export function FiatRow({ initial }: { initial: string | null | undefined }) {
  const [value, setValue] = useState<string>(() =>
    FIATS.includes(initial as Fiat) ? (initial as Fiat) : OFF,
  );
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  function pick(next: string) {
    if (next === value || busy) return;
    const prev = value;
    setValue(next);
    setBusy(true);
    setFailed(false);
    chooseFiat(next === OFF ? null : (next as Fiat))
      .catch(() => {
        setValue(prev);
        setFailed(true);
      })
      .finally(() => setBusy(false));
  }

  return (
    <Row
      title={t("보조 통화", "Secondary currency")}
      tone={failed ? "danger" : undefined}
      desc={
        failed
          ? t("저장하지 못해 그대로 두었습니다.", "Couldn't save, so nothing changed.")
          : t(
              "홈 잔액 아래에 대략 금액을 보여 줍니다. 켜면 Coinbase에서 시세만 받아 오며, 주소·잔액은 보내지 않습니다. 테스트넷에서는 받지 않습니다.",
              "Shows a rough amount under your home balance. When on, Kura fetches only the exchange rate from Coinbase — never your address or balance. Not fetched on testnet.",
            )
      }
    >
      <span className="relative shrink-0 inline-flex items-center">
        <select
          value={value}
          disabled={busy}
          onChange={(e) => pick(e.target.value)}
          aria-label={t("보조 통화", "Secondary currency")}
          className={cn(
            "appearance-none h-9 rounded-[var(--radius-pill)] pl-4 pr-9 text-md text-ink-900 outline-none cursor-pointer",
            isWindow ? "bg-bg" : "bg-surface",
            "hover:bg-surface-hover focus:ring-2 focus:ring-ok/40 transition-colors duration-[var(--duration-fast)]",
            "disabled:opacity-40 disabled:cursor-not-allowed",
          )}
        >
          <option value={OFF}>{t("끄기", "Off")}</option>
          {FIATS.map((f) => (
            <option key={f} value={f}>
              {f}
            </option>
          ))}
        </select>
        <ChevronDown size={14} aria-hidden className="pointer-events-none absolute right-3 text-ink-500" />
      </span>
    </Row>
  );
}
