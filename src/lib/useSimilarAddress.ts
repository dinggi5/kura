import { useEffect, useState } from "react";
import { isAddressLike } from "./format";
import type { SimilarCheck } from "./types";
import { useReviewQuery } from "./useReviewQuery";

export function useSimilarAddress(address: string, chainId: number, account: number, scope = "") {
  const args = isAddressLike(address) ? { address: address.trim(), chainId, account } : null;
  const query = useReviewQuery<SimilarCheck>("check_similar_address", args, scope, 150);
  const similarCheck = query.data;
  const [confirmedKey, setKey] = useState("");
  const key = JSON.stringify([query.key, address, similarCheck?.review_id]);
  useEffect(() => setKey(""), [key]);
  return {
    queryKey: query.key,
    similarCheck,
    loading: query.loading,
    error: query.error,
    failed: !!query.error || (!!similarCheck && !similarCheck.review_id),
    needsAddrConfirm: !!(similarCheck?.matches.length || similarCheck?.unreadable),
    addrConfirmed: !!similarCheck && confirmedKey === key,
    setAddrConfirmed: (checked: boolean) => setKey(checked ? key : ""),
    refresh: query.refresh,
  };
}
