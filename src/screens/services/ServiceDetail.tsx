// x402 서비스 상세 화면 — 내장 검증 예시 및 사용자 추가 서비스 정보와 AI 실행 예시 프롬프트 복사.

import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Copy, ExternalLink, Trash2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { ServiceEntry } from "@/lib/catalog";
import { chainFromId, useChain } from "@/lib/chain";
import { t } from "@/lib/i18n";
import { categoryLabel, servicePrompt } from "@/lib/services";
import { useCopy } from "@/lib/useCopy";
import { Eyebrow, FactRow, IconButton, PageTitle, Tag } from "@/components/win";

export function ServiceDetail({
  service,
  allowed,
  onRequestRemove,
}: {
  service: ServiceEntry;
  allowed: boolean;
  onRequestRemove?: () => void;
}) {
  const activeChain = useChain();
  const targetChain = chainFromId(service.chain_id);
  const sameChain = activeChain.id === service.chain_id;
  const prompt = servicePrompt(service);
  const [copied, copy, copiedText] = useCopy();

  const promptCopied = copied && copiedText === prompt;
  const urlCopied = copied && copiedText === service.url;

  const showChainTag = targetChain.testnet || !sameChain;
  const eyebrow =
    targetChain.testnet && service.category !== "test"
      ? `${categoryLabel(service.category)} · ${targetChain.name}`
      : categoryLabel(service.category);

  const summary = t(service.summary_ko, service.summary_en).trim();

  return (
    <div>
      <Eyebrow className="mb-1">{eyebrow}</Eyebrow>
      <PageTitle
        title={service.name}
        sub={summary || undefined}
      />

      {(showChainTag || allowed || service.custom) && (
        <div className="mt-3 flex flex-wrap items-center gap-1.5">
          {service.custom && <Tag tone="idle">{t("직접 추가", "Custom")}</Tag>}
          {showChainTag && <Tag tone={sameChain ? "ok" : "idle"}>{targetChain.name}</Tag>}
          {allowed && <Tag tone="ok">{t("자율 결제 허용됨", "Autopay allowed")}</Tag>}
        </div>
      )}

      {!sameChain && (
        <p className="mt-4 text-sm leading-relaxed text-ink-500">
          {targetChain.testnet
            ? t(
                `현재 ${activeChain.name} 사용 중입니다. 설정 → 네트워크에서 ${targetChain.name}로 바꾸면 실제 자금 없이 시도할 수 있습니다.`,
                `You are currently on ${activeChain.name}. Switch to ${targetChain.name} in Settings → Network to try without real funds.`,
              )
            : t(
                `현재 ${activeChain.name} 사용 중입니다. 이 서비스는 ${targetChain.name}에서 동작합니다.`,
                `You are currently on ${activeChain.name}. This service runs on ${targetChain.name}.`,
              )}
        </p>
      )}

      {/* AI에게 바로 붙여넣을 예시 프롬프트 */}
      <div className="mt-6 rounded-[var(--radius-card)] bg-surface p-4">
        <div className="flex items-center justify-between gap-3">
          <Eyebrow>{t("AI 실행 예시 프롬프트", "Example prompt for your AI")}</Eyebrow>
          <button
            type="button"
            onClick={() => copy(prompt)}
            className={cn(
              "shrink-0 inline-flex items-center gap-1.5 h-8 px-3.5 rounded-[var(--radius-pill)]",
              "text-sm font-semibold transition-colors duration-[var(--duration-fast)]",
              promptCopied
                ? "bg-ok-tint text-ok"
                : "bg-ok text-ok-fg hover:bg-ok-hover",
            )}
          >
            {promptCopied ? <Check size={13} aria-hidden /> : <Copy size={13} aria-hidden />}
            {promptCopied ? t("복사됨", "Copied") : t("프롬프트 복사", "Copy prompt")}
          </button>
        </div>
        <p className="mt-3 text-md leading-relaxed text-ink-900 select-all break-words">{prompt}</p>
      </div>

      {/* 스위스 수직 축 사실 목록 */}
      <dl className="mt-7 grid grid-cols-1 gap-2">
        <FactRow name={t("서비스 주소", "Service URL")}>
          <div className="flex items-center gap-2 min-w-0">
            <span className="font-mono text-sm text-ink-900 break-all select-text">{service.url}</span>
            <IconButton label={t("서비스 주소 복사", "Copy service URL")} onClick={() => copy(service.url)} className="w-7 h-7">
              {urlCopied ? <Check size={13} className="text-ok" /> : <Copy size={13} />}
            </IconButton>
          </div>
        </FactRow>

        {service.approx_usdc && (
          <FactRow name={t("예상 비용", "Estimated cost")}>
            <p className="num text-md font-semibold text-ink-900">~{service.approx_usdc} USDC</p>
            {(service.note_ko || service.note_en) && (
              <p className="mt-1 text-sm leading-relaxed text-ink-500">{t(service.note_ko, service.note_en)}</p>
            )}
          </FactRow>
        )}

        {service.docs_url && (
          <FactRow name={t("공식 문서", "Documentation")}>
            <button
              type="button"
              onClick={() => openUrl(service.docs_url).catch(() => {})}
              className="inline-flex items-center gap-1.5 text-sm font-medium text-ok hover:underline break-all text-left"
            >
              <ExternalLink size={13} className="shrink-0" />
              <span>{service.docs_url}</span>
            </button>
          </FactRow>
        )}
      </dl>

      <div className="mt-7 flex flex-wrap items-center justify-between gap-4">
        <p className="text-sm leading-relaxed text-ink-500 max-w-[540px]">
          {service.custom
            ? t(
                "직접 추가한 로컬 서비스입니다. 화면을 열 때 외부 서버로 요청을 보내지 않으며, 자동 신뢰나 자동 승인을 부여하지 않습니다.",
                "Locally added custom service. Opening this screen sends no requests and grants no auto-trust or auto-approval.",
              )
            : t(
                "이 목록은 앱에 내장된 오프라인 검증 예시입니다. 화면을 열 때 외부 서버로 자동 요청을 보내지 않으며, 자동 신뢰나 자동 승인을 부여하지 않습니다.",
                "This catalog is bundled offline. Opening this screen sends no requests to external servers and grants no auto-trust or auto-approval.",
              )}
        </p>
        {service.custom && onRequestRemove && (
          <button
            type="button"
            onClick={onRequestRemove}
            className="shrink-0 inline-flex items-center gap-1.5 h-8 px-3 rounded-[var(--radius-pill)] text-sm font-medium text-danger hover:bg-danger-tint transition-colors duration-[var(--duration-fast)]"
          >
            <Trash2 size={13} aria-hidden />
            {t("목록에서 삭제", "Remove")}
          </button>
        )}
      </div>
    </div>
  );
}
