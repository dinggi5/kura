// 현재 체인의 허용 판매자·신뢰 주소 목록을 읽고 다중 창·거래 내역·봉인 변경을 동기화하는 공용 훅.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useSync } from "./sync";
import type { TrustedAddrs } from "./types";

export function useTrusted(chainId: number, sealDigest?: string | null): TrustedAddrs | null {
  const [trusted, setTrusted] = useState<TrustedAddrs | null>(null);
  const seqRef = useRef(0);

  const load = useCallback(() => {
    const seq = ++seqRef.current;
    invoke<TrustedAddrs>("get_trusted_addrs")
      .then((res) => {
        if (seqRef.current === seq) setTrusted(res);
      })
      .catch(() => {
        if (seqRef.current === seq) setTrusted({ chain_id: chainId, addrs: [], sellers: [] });
      });
  }, [chainId]);

  useEffect(() => {
    load();
    return () => {
      seqRef.current += 1;
    };
  }, [load, sealDigest]);

  useSync(load);
  useEffect(() => {
    const off = listen<number>("history-changed", load);
    return () => {
      void off.then((stop) => stop());
    };
  }, [load]);

  return trusted;
}
