// 설정 «결제» 묶음의 신뢰 주소 — 체인별 목록 읽기와 비밀번호를 거친 철회.

import { useEffect, useState, type RefObject } from "react";
import { invoke } from "@tauri-apps/api/core";
import { chainFromId } from "@/lib/chain";
import { t } from "@/lib/i18n";
import type { TrustedAddrs } from "@/lib/types";
import { cancelled, useSealContext } from "@/screens/wallet/useSeal";

export function useTrustedAddrs(currentChainId: number | undefined, closed: RefObject<boolean>) {
  const { protectedEdit, check } = useSealContext();
  const [trusted, setTrusted] = useState<TrustedAddrs | null>(null);
  const [error, setError] = useState<string | null>(null);

  // 신뢰 주소는 체인별 파일이므로 활성 체인 변경 시 재조회한다.
  useEffect(() => {
    let active = true;
    invoke<TrustedAddrs>("get_trusted_addrs")
      .then((res) => {
        if (active) setTrusted(res);
      })
      .catch(() => {
        if (active) setTrusted({ chain_id: chainFromId(currentChainId).id, addrs: [], sellers: [] });
      });
    return () => {
      active = false;
    };
  }, [currentChainId, check?.digest]);

  async function revoke(addr: string) {
    if (!trusted) return;
    setError(null);
    try {
      const chain = chainFromId(trusted.chain_id).name;
      const updated = await protectedEdit<TrustedAddrs>(
        "remove_trusted_addr", { addr, expectedChainId: trusted.chain_id },
        t(`${chain} 신뢰 주소 철회 · ${addr}`, `Remove trusted address on ${chain} · ${addr}`),
        async () => {
          const fresh = await invoke<TrustedAddrs>("get_trusted_addrs");
          if (closed.current || fresh.chain_id !== trusted.chain_id || !fresh.addrs.includes(addr)) {
            throw t("신뢰 주소 목록이 바뀌었습니다. 다시 확인하십시오.", "Trusted addresses changed. Check again.");
          }
        },
      );
      if (!closed.current) setTrusted(updated);
    } catch (e) {
      if (closed.current) return;
      if (e !== cancelled) setError(String(e));
      invoke<TrustedAddrs>("get_trusted_addrs")
        .then((fresh) => {
          if (!closed.current) setTrusted(fresh);
        })
        .catch(() => {});
    }
  }

  async function revokeSeller(origin: string, payTo: string) {
    if (!trusted) return;
    setError(null);
    try {
      const chain = chainFromId(trusted.chain_id).name;
      const updated = await protectedEdit<TrustedAddrs>(
        "remove_trusted_seller",
        { origin, payTo, expectedChainId: trusted.chain_id },
        t(`${chain} 허용 판매자 철회 · ${origin}`, `Remove allowed seller on ${chain} · ${origin}`),
        async () => {
          const fresh = await invoke<TrustedAddrs>("get_trusted_addrs");
          const exists = fresh.sellers.some((s) => s.origin === origin && s.pay_to === payTo);
          if (closed.current || fresh.chain_id !== trusted.chain_id || !exists) {
            throw t("허용 판매자 목록이 바뀌었습니다. 다시 확인하십시오.", "Allowed sellers changed. Check again.");
          }
        },
      );
      if (!closed.current) setTrusted(updated);
    } catch (e) {
      if (closed.current) return;
      if (e !== cancelled) setError(String(e));
      invoke<TrustedAddrs>("get_trusted_addrs")
        .then((fresh) => {
          if (!closed.current) setTrusted(fresh);
        })
        .catch(() => {});
    }
  }

  return { trusted, error, setError, revoke, revokeSeller };
}
