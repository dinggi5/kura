// 다른 앱 — 사용자 지정 에이전트 키 만들기(`custom-<slug>`)와 키 없는 일반 MCP 경로 안내.

import { useState } from "react";
import { ChevronDown } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentId } from "@/lib/agentTypes";
import { t } from "@/lib/i18n";
import { OtherClientsCard } from "./ClientCards";
import { CustomAgentPanel } from "./CustomAgentPanel";

export function OtherApps({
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
  const [open, setOpen] = useState(false);

  return (
    <section className="space-y-4">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ink-900 transition-colors"
      >
        {t("다른 앱", "Other apps")}
        <ChevronDown size={13} className={cn("transition-transform duration-[var(--duration-base)]", open && "rotate-180")} />
      </button>
      {open && (
        <div className="space-y-6">
          <CustomAgentPanel
            mcpPath={mcpPath}
            tempNoPath={tempNoPath}
            existingIds={existingIds}
            registeredCount={registeredCount}
            onCreated={onCreated}
          />
          <OtherClientsCard tempNoPath={tempNoPath} mcpPath={mcpPath} />
        </div>
      )}
    </section>
  );
}
