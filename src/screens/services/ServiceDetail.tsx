// 검증된 x402 예시 서비스 상세 화면 — 오프라인 정적 카탈로그 정보와 AI 실행 예시 프롬프트 복사.

import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Copy, ExternalLink } from "lucide-react";
import { cn } from "@/lib/cn";
import type { ServiceEntry } from "@/lib/catalog";
import { chainFromId, useChain } from "@/lib/chain";
import { t } from "@/lib/i18n";
import { categoryLabel, servicePrompt } from "@/lib/services";
import { useCopy } from "@/lib/useCopy";
import { Eyebrow, FactRow, IconButton, PageTitle, Tag } from "@/components/win";

function prettyJson(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

export function ServiceDetail({
  service,
  allowed,
}: {
  service: ServiceEntry;
  allowed: boolean;
}) {
  const activeChain = useChain();
  const targetChain = chainFromId(service.chain_id);
  const sameChain = activeChain.id === service.chain_id;
  const prompt = servicePrompt(service);
  const [copied, copy, copiedText] = useCopy();

  const promptCopied = copied && copiedText === prompt;
  const urlCopied = copied && copiedText === service.url;
  const originCopied = copied && copiedText === service.origin;
  const bodyFormatted = service.sample_body ? prettyJson(service.sample_body) : null;
  const bodyCopied = Boolean(bodyFormatted && copied && copiedText === bodyFormatted);

  return (
    <div>
      <Eyebrow className="mb-1">
        {categoryLabel(service.category)} · {targetChain.name}
      </Eyebrow>
      <PageTitle
        title={service.name}
        sub={t(service.summary_ko, service.summary_en)}
      />

      <div className="mt-3 flex flex-wrap items-center gap-1.5">
        <Tag tone={sameChain ? "ok" : "idle"}>{targetChain.name}</Tag>
        <Tag tone="idle">{service.method}</Tag>
        <Tag tone="idle">
          <span className="num">~{service.approx_usdc} USDC</span>
        </Tag>
        {allowed && <Tag tone="ok">{t("자율 결제 허용됨", "Autopay allowed")}</Tag>}
      </div>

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
        <FactRow name={t("엔드포인트", "Endpoint")}>
          <div className="flex items-center gap-2 min-w-0">
            <span className="shrink-0 text-sm font-mono text-ink-500">{service.method}</span>
            <span className="font-mono text-sm text-ink-900 break-all select-text">{service.url}</span>
            <IconButton label={t("엔드포인트 복사", "Copy endpoint")} onClick={() => copy(service.url)} className="w-7 h-7">
              {urlCopied ? <Check size={13} className="text-ok" /> : <Copy size={13} />}
            </IconButton>
          </div>
        </FactRow>

        <FactRow name={t("판매자 도메인 (origin)", "Seller origin")}>
          <div className="flex items-center gap-2 min-w-0">
            <span className="font-mono text-sm text-ink-900 break-all select-text">{service.origin}</span>
            <IconButton label={t("도메인 복사", "Copy origin")} onClick={() => copy(service.origin)} className="w-7 h-7">
              {originCopied ? <Check size={13} className="text-ok" /> : <Copy size={13} />}
            </IconButton>
          </div>
        </FactRow>

        <FactRow name={t("예상 비용 및 참고", "Estimated cost & notes")}>
          <p className="num text-md font-semibold text-ink-900">~{service.approx_usdc} USDC</p>
          <p className="mt-1 text-sm leading-relaxed text-ink-500">{t(service.note_ko, service.note_en)}</p>
        </FactRow>

        {bodyFormatted && (
          <FactRow name={t("예시 요청 본문 (JSON)", "Sample request body (JSON)")}>
            <div className="mt-1 rounded-[var(--radius-control)] bg-surface px-3.5 py-3 flex items-start justify-between gap-3">
              <pre className="m-0 font-mono text-sm text-ink-700 whitespace-pre-wrap break-all select-text flex-1 min-w-0">
                {bodyFormatted}
              </pre>
              <IconButton label={t("요청 본문 복사", "Copy request body")} onClick={() => copy(bodyFormatted)} className="w-7 h-7">
                {bodyCopied ? <Check size={13} className="text-ok" /> : <Copy size={13} />}
              </IconButton>
            </div>
          </FactRow>
        )}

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
      </dl>

      <p className="mt-7 text-sm leading-relaxed text-ink-500">
        {t(
          "이 목록은 앱에 내장된 오프라인 검증 예시입니다. 화면을 열 때 외부 서버로 자동 요청을 보내지 않으며, 자동 신뢰나 자동 승인을 부여하지 않습니다.",
          "This catalog is bundled offline. Opening this screen sends no requests to external servers and grants no auto-trust or auto-approval.",
        )}
      </p>
    </div>
  );
}
