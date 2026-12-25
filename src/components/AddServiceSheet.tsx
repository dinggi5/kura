// 사용자 x402 서비스 직접 추가 모달 시트 — 이름·HTTPS 주소·분류·선택 항목(예상 비용·설명·문서)을 로컬에 저장한다.

import { useRef, useState } from "react";
import { motion } from "framer-motion";
import { Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { addCustomService, type ServiceEntry } from "@/lib/catalog";
import { BASE_MAINNET, BASE_SEPOLIA, useChain } from "@/lib/chain";
import { t } from "@/lib/i18n";
import {
  categoryLabel,
  USER_SERVICE_CATEGORIES,
  type UserServiceCategory,
} from "@/lib/services";
import {
  CloseButton,
  inputBase,
  modalCard,
  modalOverlay,
  primaryBtn,
  useDialogFocus,
} from "@/components/ui";

const NETWORK_OPTIONS = [
  { id: BASE_MAINNET.id, label: () => t("Base 메인넷", "Base mainnet") },
  { id: BASE_SEPOLIA.id, label: () => t("Base 테스트넷", "Base Testnet") },
];

export function AddServiceSheet({
  onAdded,
  onClose,
}: {
  onAdded: (entry: ServiceEntry) => void;
  onClose: () => void;
}) {
  const activeChain = useChain();
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [categoryMode, setCategoryMode] = useState<UserServiceCategory | "custom">("data");
  const [customCategory, setCustomCategory] = useState("");
  const [chainId, setChainId] = useState<number>(activeChain.id);
  const [approxUsdc, setApproxUsdc] = useState("");
  const [summary, setSummary] = useState("");
  const [docsUrl, setDocsUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const busyRef = useRef(false);

  const dialogRef = useDialogFocus(() => {
    if (!busyRef.current) onClose();
  });

  const effectiveCategory = categoryMode === "custom" ? customCategory.trim() : categoryMode;
  const canSubmit = !busy && name.trim().length > 0 && url.trim().length > 0 && effectiveCategory.length > 0;

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (busyRef.current || !canSubmit) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      const created = await addCustomService({
        name: name.trim(),
        url: url.trim(),
        category: effectiveCategory,
        chain_id: chainId,
        approx_usdc: approxUsdc.trim(),
        summary: summary.trim(),
        docs_url: docsUrl.trim(),
      });
      onAdded(created);
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      className={modalOverlay}
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) onClose();
      }}
    >
      <motion.section
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={t("x402 서비스 추가", "Add x402 service")}
        initial={{ opacity: 0, y: 12, scale: 0.98 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        exit={{ opacity: 0, y: 8, scale: 0.98 }}
        transition={{ duration: 0.18, ease: [0.2, 0.8, 0.2, 1] }}
        className={cn(modalCard, "max-w-[460px] max-h-[86vh] overflow-y-auto px-6 py-6 outline-none")}
      >
        <div className="flex items-center justify-between gap-3">
          <h2 className="text-lg font-semibold tracking-tight text-ink-900">
            {t("x402 서비스 추가", "Add x402 service")}
          </h2>
          <CloseButton onClose={() => { if (!busy) onClose(); }} />
        </div>

        <form onSubmit={(e) => void submit(e)} className="mt-5 flex flex-col gap-4">
          <label className="flex flex-col gap-1.5">
            <span className="text-sm font-medium text-ink-700">{t("서비스 이름", "Service name")}</span>
            <input
              type="text"
              value={name}
              onChange={(e) => {
                setName(e.target.value);
                if (error) setError(null);
              }}
              maxLength={60}
              autoFocus
              disabled={busy}
              placeholder={t("예: My Weather API", "e.g. My Weather API")}
              className={cn(inputBase, "h-10 text-md")}
            />
          </label>

          <label className="flex flex-col gap-1.5">
            <span className="text-sm font-medium text-ink-700">{t("서비스 주소", "Service URL")}</span>
            <input
              type="url"
              value={url}
              onChange={(e) => {
                setUrl(e.target.value);
                if (error) setError(null);
              }}
              maxLength={512}
              spellCheck={false}
              autoCapitalize="none"
              autoCorrect="off"
              disabled={busy}
              placeholder="https://api.example.com/v1/endpoint"
              className={cn(inputBase, "h-10 font-mono text-sm")}
            />
          </label>

          <div className="flex flex-col gap-1.5">
            <span className="text-sm font-medium text-ink-700">{t("분류", "Category")}</span>
            <div className="flex flex-wrap gap-1.5" role="radiogroup" aria-label={t("분류", "Category")}>
              {USER_SERVICE_CATEGORIES.map((cat) => {
                const active = categoryMode === cat;
                return (
                  <button
                    key={cat}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    disabled={busy}
                    onClick={() => setCategoryMode(cat)}
                    className={cn(
                      "px-3 py-1 rounded-[var(--radius-pill)] text-sm transition-colors duration-[var(--duration-fast)]",
                      active
                        ? "bg-ok text-ok-fg font-semibold"
                        : "bg-surface text-ink-500 hover:text-ink-900 hover:bg-surface-hover",
                    )}
                  >
                    {categoryLabel(cat)}
                  </button>
                );
              })}
              <button
                type="button"
                role="radio"
                aria-checked={categoryMode === "custom"}
                disabled={busy}
                onClick={() => setCategoryMode("custom")}
                className={cn(
                  "px-3 py-1 rounded-[var(--radius-pill)] text-sm transition-colors duration-[var(--duration-fast)]",
                  categoryMode === "custom"
                    ? "bg-ok text-ok-fg font-semibold"
                    : "bg-surface text-ink-500 hover:text-ink-900 hover:bg-surface-hover",
                )}
              >
                {t("직접 입력", "Custom")}
              </button>
            </div>
            {categoryMode === "custom" && (
              <input
                type="text"
                value={customCategory}
                onChange={(e) => {
                  setCustomCategory(e.target.value);
                  if (error) setError(null);
                }}
                maxLength={24}
                disabled={busy}
                aria-label={t("분류 직접 입력", "Custom category")}
                placeholder={t("예: 금융, 번역, 온체인", "e.g. Finance, Translation")}
                className={cn(inputBase, "mt-1 h-10 text-md")}
              />
            )}
          </div>

          <div className="grid grid-cols-1 min-[420px]:grid-cols-2 gap-3">
            <label className="flex flex-col gap-1.5">
              <span className="text-sm font-medium text-ink-700">
                {t("예상 비용 (선택, USDC)", "Est. cost (optional, USDC)")}
              </span>
              <input
                type="text"
                inputMode="decimal"
                value={approxUsdc}
                onChange={(e) => {
                  setApproxUsdc(e.target.value);
                  if (error) setError(null);
                }}
                maxLength={13}
                disabled={busy}
                placeholder="0.005"
                className={cn(inputBase, "h-10 num text-md")}
              />
            </label>

            <div className="flex flex-col gap-1.5">
              <span className="text-sm font-medium text-ink-700">{t("네트워크", "Network")}</span>
              <div className="flex items-center gap-1.5 h-10" role="radiogroup" aria-label={t("네트워크", "Network")}>
                {NETWORK_OPTIONS.map((opt) => {
                  const active = chainId === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      disabled={busy}
                      onClick={() => setChainId(opt.id)}
                      className={cn(
                        "flex-1 h-9 px-2.5 rounded-[var(--radius-pill)] text-sm transition-colors duration-[var(--duration-fast)]",
                        active
                          ? "bg-ok-tint text-ok font-semibold"
                          : "bg-surface text-ink-500 hover:text-ink-900 hover:bg-surface-hover",
                      )}
                    >
                      {opt.label()}
                    </button>
                  );
                })}
              </div>
            </div>
          </div>

          <label className="flex flex-col gap-1.5">
            <span className="text-sm font-medium text-ink-700">{t("한 줄 설명 (선택)", "Description (optional)")}</span>
            <input
              type="text"
              value={summary}
              onChange={(e) => {
                setSummary(e.target.value);
                if (error) setError(null);
              }}
              maxLength={200}
              disabled={busy}
              className={cn(inputBase, "h-10 text-md")}
            />
          </label>

          <label className="flex flex-col gap-1.5">
            <span className="text-sm font-medium text-ink-700">{t("공식 문서 주소 (선택)", "Documentation URL (optional)")}</span>
            <input
              type="url"
              value={docsUrl}
              onChange={(e) => {
                setDocsUrl(e.target.value);
                if (error) setError(null);
              }}
              maxLength={512}
              spellCheck={false}
              autoCapitalize="none"
              autoCorrect="off"
              disabled={busy}
              placeholder="https://docs.example.com"
              className={cn(inputBase, "h-10 font-mono text-sm")}
            />
          </label>

          {error && (
            <p role="alert" className="text-sm leading-relaxed text-danger break-words">
              {error}
            </p>
          )}

          <p className="text-sm leading-relaxed text-ink-500">
            {t(
              "로컬 목록에 저장할 뿐이며, 외부 서버로 요청을 보내거나 자동 신뢰·자동 승인을 주지 않습니다.",
              "Saved locally only. Adding a service sends no network requests and grants no auto-trust or auto-approval.",
            )}
          </p>

          <button type="submit" disabled={!canSubmit} className={cn(primaryBtn, "mt-1")}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : t("추가하기", "Add service")}
          </button>
        </form>
      </motion.section>
    </motion.div>
  );
}
