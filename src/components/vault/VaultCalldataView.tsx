// 외부 콜드 지갑 소유자용 콜데이터 생성·복사 뷰(`build_vault_owner_calldata`).
// 온체인 `.from(owner)` 시뮬레이션을 통과한 ERC-8021 29B 접미사 부착본과 대조용 순수 ABI 를 함께 제공한다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, ChevronDown, ChevronUp, Copy, ExternalLink, Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { explorerAddrUrl, useChain } from "@/lib/chain";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import { useCopy } from "@/lib/useCopy";
import { extractVaultErrorDetail, parseVaultErrorCode } from "@/lib/vaultCore";
import { vaultErrorMessage } from "@/lib/vaultFormat";
import type { VaultCalldata, VaultOwnerAction } from "@/lib/vaultTypes";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { Addr } from "@/components/win";

export function VaultCalldataView({
  vaultAddress,
  chainId,
  action,
  onSealBlocked,
}: {
  vaultAddress: string;
  chainId: number;
  action: VaultOwnerAction;
  onSealBlocked: () => void;
}) {
  const chain = useChain();
  const [data, setData] = useState<VaultCalldata | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [rev, setRev] = useState(0);
  const [showRaw, setShowRaw] = useState(false);
  const [copied, copy, copiedText] = useCopy();
  const seqRef = useRef(0);
  const blockRef = useRef(onSealBlocked);
  blockRef.current = onSealBlocked;

  const actionKey = JSON.stringify(action);

  useEffect(() => {
    const seq = ++seqRef.current;
    setLoading(true);
    setError(null);
    setData(null);
    invoke<VaultCalldata>("build_vault_owner_calldata", {
      action: JSON.parse(actionKey) as VaultOwnerAction,
      vaultAddress,
      chainId,
    })
      .then((res) => {
        if (seqRef.current !== seq) return;
        setData(res);
      })
      .catch((e) => {
        if (seqRef.current !== seq) return;
        if (isSealBlocked(e)) {
          blockRef.current();
          return;
        }
        const raw = String(e);
        setError(vaultErrorMessage(parseVaultErrorCode(raw), extractVaultErrorDetail(raw)));
      })
      .finally(() => {
        if (seqRef.current === seq) setLoading(false);
      });
    return () => {
      seqRef.current += 1;
    };
  }, [actionKey, vaultAddress, chainId, rev]);

  if (loading) {
    return (
      <div className="mt-6 flex items-center justify-center gap-2 py-8 text-sm text-ink-500">
        <Loader2 size={16} className="animate-spin text-ok" />
        {t("소유자 시뮬레이션과 콜데이터를 준비하고 있습니다.", "Simulating as owner and building calldata…")}
      </div>
    );
  }

  if (error || !data) {
    return (
      <div className="mt-5 space-y-4">
        <p role="alert" className="rounded-[var(--radius-control)] bg-danger-tint px-4 py-3 text-sm text-danger break-words">
          {error ?? t("콜데이터를 만들지 못했습니다.", "Couldn't build calldata.")}
        </p>
        <button type="button" onClick={() => setRev((n) => n + 1)} className={cn(secondaryBtn, "w-full h-11")}>
          <RefreshCw size={14} />
          {t("다시 시도", "Retry")}
        </button>
      </div>
    );
  }

  const writeContractUrl = `${explorerAddrUrl(chain, data.to)}#writeContract`;

  return (
    <div className="mt-4 space-y-4">
      <p className="text-sm leading-relaxed text-ink-700">{data.summary}</p>

      <dl className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-2 text-sm">
        <div>
          <dt className="text-ink-500">{t("서명할 소유자 주소 (from)", "Owner address to sign with (from)")}</dt>
          <dd className="mt-0.5">
            <Addr value={data.onchainOwner} explorer={explorerAddrUrl(chain, data.onchainOwner)} />
          </dd>
        </div>
        <div>
          <dt className="text-ink-500">{t("대상 금고 컨트랙트 (to)", "Target vault contract (to)")}</dt>
          <dd className="mt-0.5">
            <Addr value={data.to} explorer={explorerAddrUrl(chain, data.to)} />
          </dd>
        </div>
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("전송 ETH (value)", "ETH value")}</dt>
          <dd className="num text-ink-900">0 ETH</dd>
        </div>
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("함수", "Function")}</dt>
          <dd dir="ltr" className="font-mono text-ink-700 truncate">{data.functionSignature}</dd>
        </div>
      </dl>

      <div>
        <span className="block text-sm font-medium text-ink-700">
          {t("전송용 콜데이터 (ERC-8021 포함)", "Calldata to send (with ERC-8021)")}
        </span>
        <p
          dir="ltr"
          className="mt-1.5 max-h-28 overflow-y-auto rounded-[var(--radius-control)] bg-surface p-3 font-mono text-sm text-ink-900 break-all select-text"
        >
          {data.data}
        </p>
        <button type="button" onClick={() => void copy(data.data)} className={cn(primaryBtn, "mt-2.5")}>
          {copied && copiedText === data.data ? <Check size={15} /> : <Copy size={15} />}
          {copied && copiedText === data.data ? t("복사됨", "Copied") : t("콜데이터 복사", "Copy calldata")}
        </button>
      </div>

      <div>
        <button
          type="button"
          onClick={() => setShowRaw((v) => !v)}
          className="inline-flex items-center gap-1 text-sm text-ink-500 hover:text-ink-900"
        >
          {showRaw ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
          {t("대조용 순수 ABI 보기", "Inspect raw ABI (without suffix)")}
        </button>
        {showRaw && (
          <div className="mt-2 space-y-2">
            <p
              dir="ltr"
              className="max-h-24 overflow-y-auto rounded-[var(--radius-control)] bg-surface p-3 font-mono text-sm text-ink-700 break-all select-text"
            >
              {data.rawCalldata}
            </p>
            <button
              type="button"
              onClick={() => void copy(data.rawCalldata)}
              className="text-sm font-medium text-ink-700 hover:text-ink-900"
            >
              {copied && copiedText === data.rawCalldata ? t("순수 ABI 복사됨", "Raw ABI copied") : t("순수 ABI 복사", "Copy raw ABI")}
            </button>
          </div>
        )}
      </div>

      <button
        type="button"
        onClick={() => openUrl(writeContractUrl).catch(() => {})}
        className={cn(secondaryBtn, "w-full h-11 bg-bg border border-line hover:not-disabled:bg-surface-hover")}
      >
        <ExternalLink size={14} />
        {t(`${chain.explorerName} 컨트랙트 열기`, `Open contract on ${chain.explorerName}`)}
      </button>
    </div>
  );
}
