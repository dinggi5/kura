// 토큰 추가·제거 모달의 열림 상태 — 네트워크가 바뀌거나 지갑을 쓸 수 없게 되면 스스로 닫는다.

import { useCallback, useEffect, useState } from "react";
import type { TokenBalance } from "@/lib/types";
import type { RemoveTokenTarget } from "./HomeActionModal";

export function useTokenModals({ chainId, usable, sendBusy }: {
  chainId: number;
  usable: boolean;
  sendBusy: React.RefObject<boolean>;
}) {
  const [showAddToken, setShowAddToken] = useState(false);
  const [removeToken, setRemoveToken] = useState<RemoveTokenTarget | null>(null);
  const requestRemoveToken = useCallback(
    (tok: TokenBalance) => {
      if (!sendBusy.current) setRemoveToken({ tok, chainId });
    },
    [chainId, sendBusy],
  );
  useEffect(() => { if (!usable) setShowAddToken(false); }, [usable]);
  useEffect(() => {
    if (removeToken && (removeToken.chainId !== chainId || !usable)) setRemoveToken(null);
  }, [chainId, usable, removeToken]);
  return { showAddToken, setShowAddToken, removeToken, setRemoveToken, requestRemoveToken };
}
