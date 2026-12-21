// 보조 통화 — 홈 잔액 아래 «≈ 금액» 표시 전용. 결제·한도·서명은 이 값을 읽지 않는다.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { locale } from "./i18n";
import { notifySync, useSync } from "./sync";

export const FIATS = ["USD", "EUR", "JPY", "KRW", "GBP"] as const;
export type Fiat = (typeof FIATS)[number];

type FiatRate = { currency: Fiat; rate: number };

/**
 * 끄기이거나 테스트넷이면 백엔드가 요청 없이 null 을 돌려준다. `key` 가 바뀔 때 다시 묻는다.
 * 체인이 바뀌면 옛 체인 시세가 새 잔액에 잠깐 붙지 않도록 먼저 비운다.
 */
export function useFiatRate(key: unknown, chainId: number | undefined): FiatRate | null {
  const [rate, setRate] = useState<FiatRate | null>(null);
  const seq = useRef(0);
  const load = useCallback(() => {
    const ticket = ++seq.current;
    invoke<FiatRate | null>("fiat_rate").then(
      (r) => {
        if (ticket === seq.current) setRate(r);
      },
      () => {
        if (ticket === seq.current) setRate(null);
      },
    );
  }, []);
  useEffect(() => {
    seq.current += 1;
    setRate(null);
  }, [chainId]);
  useEffect(load, [load, key, chainId]);
  useSync(load);
  return rate;
}

/** USDC 잔액을 보조 통화로 환산한 대략 금액. 계산할 수 없으면 null. */
export function fmtFiat(usdc: string | undefined, r: FiatRate | null): string | null {
  if (!r || usdc == null) return null;
  const n = Number(usdc) * r.rate;
  if (!Number.isFinite(n)) return null;
  const digits = r.currency === "JPY" || r.currency === "KRW" ? 0 : 2;
  return new Intl.NumberFormat(locale(), {
    style: "currency",
    currency: r.currency,
    currencyDisplay: "narrowSymbol",
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(n);
}

/** 고른 즉시 저장하고 다른 창에도 알린다. */
export async function chooseFiat(code: Fiat | null): Promise<void> {
  await invoke("set_fiat", { code });
  notifySync();
}
