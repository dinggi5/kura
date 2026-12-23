// 사용자 지정 에이전트 키(`custom-<slug>`) 발급 및 MCP 설정 스니펫 안내.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Copy, KeyRound, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { CUSTOM_AGENT_PREFIX, MAX_REGISTERED_AGENTS, type AgentId } from "@/lib/agentTypes";
import { cancelled, customSlugOk, friendlyError, manualEntry, withSealPassword } from "@/lib/agents";
import { useCopy } from "@/lib/useCopy";
import { inputBase, primaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { useSealContext } from "@/screens/wallet/useSeal";
import { ClientCard, CodeBox } from "./ConnectPrimitives";

export function CustomAgentPanel({
  mcpPath,
  tempNoPath,
  existingIds,
  registeredCount,
  onCreated,
}: {
  mcpPath: string;
  tempNoPath: boolean;
  existingIds: AgentId[];
  registeredCount: number;
  onCreated: (id: AgentId) => void;
}) {
  const seal = useSealContext();
  const [slug, setSlug] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [createdId, setCreatedId] = useState<string | null>(null);
  const running = useRef(false);
  const [copied, copy] = useCopy();

  const clean = slug.trim();
  const fullId = `${CUSTOM_AGENT_PREFIX}${clean}`;
  const slugValid = clean.length > 0 && customSlugOk(clean);
  const exists = slugValid && existingIds.includes(fullId);
  const atLimit = !exists && registeredCount >= MAX_REGISTERED_AGENTS;
  const validationError =
    clean.length > 0 && !slugValid
      ? t(
          "영문 소문자, 숫자, 가운데 단일 하이픈(-)만 1~32자로 입력하십시오.",
          "Use 1–32 lowercase letters, numbers, and single hyphens inside.",
        )
      : atLimit
        ? t(`AI 키는 최대 ${MAX_REGISTERED_AGENTS}개까지 등록할 수 있습니다.`, `You can register up to ${MAX_REGISTERED_AGENTS} AI keys.`)
        : null;

  async function createKey() {
    if (!slugValid || atLimit || running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await withSealPassword(seal.ask, t(`${fullId} 키 만들기`, `Create a key for ${fullId}`), (password) =>
        invoke<string>("prepare_agent_key", { id: fullId, password }),
      );
      setCreatedId(fullId);
      setSlug("");
      onCreated(fullId);
    } catch (e) {
      if (e !== cancelled) setError(friendlyError(e, seal.block));
    } finally {
      running.current = false;
      setBusy(false);
    }
  }

  const snippet = createdId ? manualEntry(createdId, mcpPath) : "";

  return (
    <ClientCard icon={<KeyRound size={15} />} title={t("사용자 지정 AI 키 만들기", "Create a custom AI key")}>
      <div className="space-y-3">
        <p>
          {t(
            "Windsurf, Cline, 자체 스크립트 등 다른 MCP 앱도 키를 만들어 붙이면 AI 예산과 프로젝트 예산을 쓸 수 있습니다.",
            "Other MCP apps such as Windsurf, Cline, or your own scripts can use AI and project budgets with a key of their own.",
          )}
        </p>
        <div className="space-y-2">
          <input
            value={slug}
            onChange={(e) => {
              setSlug(e.target.value);
              setError(null);
            }}
            onKeyDown={(e) => e.key === "Enter" && void createKey()}
            spellCheck={false}
            autoCapitalize="off"
            placeholder={t("예: windsurf, research-bot", "e.g. windsurf, research-bot")}
            aria-label={t("사용자 지정 AI 이름", "Custom AI name")}
            className={cn(inputBase, "font-mono text-sm")}
          />
          {clean.length > 0 && (
            <p className="text-sm text-ink-500">
              {t("에이전트 ID: ", "Agent ID: ")}
              <span className="font-mono text-ink-900">{fullId}</span>
              {exists && t(" (이미 등록됨)", " (already registered)")}
            </p>
          )}
          {validationError && <p className="text-sm text-danger">{validationError}</p>}
        </div>
        <button
          type="button"
          onClick={() => void createKey()}
          disabled={busy || !slugValid || atLimit}
          className={cn(primaryBtn, "w-full")}
        >
          {busy ? <Loader2 size={15} className="animate-spin" /> : exists ? t("키 확인·갱신", "Check or refresh key") : t("키 만들기", "Create key")}
        </button>
        {error && <p role="alert" className="text-sm text-danger break-words">{error}</p>}
        {createdId && (
          <div className="space-y-2.5 pt-1">
            <p className="text-sm text-ok font-medium">
              {t(`${createdId} 키를 준비했습니다.`, `Key ready for ${createdId}.`)}
            </p>
            {tempNoPath ? (
              <p className="text-sm text-ink-500">
                {t("Kura를 응용 프로그램 폴더로 옮겨서 열면 설정 항목을 복사할 수 있습니다.", "Move Kura to Applications and open it from there to copy the config entry.")}
              </p>
            ) : (
              <>
                <p className="text-sm text-ink-500">
                  {t("사용 중인 MCP 클라이언트의 mcpServers 안에 이 항목을 넣으십시오.", "Add this entry under mcpServers in your MCP client.")}
                </p>
                <CodeBox text={snippet} />
                <button
                  type="button"
                  onClick={() => copy(snippet)}
                  className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ok transition-colors"
                >
                  {copied ? <Check size={12} /> : <Copy size={12} />}
                  {t("설정 항목 복사", "Copy config entry")}
                </button>
              </>
            )}
          </div>
        )}
      </div>
    </ClientCard>
  );
}
