// 에이전트 키가 없는 연결(Claude 데스크톱 확장·기타 MCP 앱)은 접어 둔다. 이 길로는 AI 예산을 쓸 수 없다.

import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronDown } from "lucide-react";
import { cn } from "@/lib/cn";
import type { ConnectStatus } from "@/lib/types";
import { t } from "@/lib/i18n";
import { ClaudeDesktopCard, OtherClientsCard } from "./ClientCards";

export function OtherApps({ status, mcpPath, tempNoPath }: { status: ConnectStatus | null; mcpPath: string; tempNoPath: boolean }) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  async function connectDesktop() {
    setBusy(true);
    setMsg(null);
    try {
      await invoke("connect_claude_desktop");
      setMsg({
        ok: true,
        text: t("Claude 데스크톱에 설치 창이 떴습니다. 거기서 «설치»를 누르면 끝납니다.",
          "Claude desktop opened its installer. Press Install there and you're done."),
      });
    } catch (e) {
      setMsg({ ok: false, text: String(e) });
    } finally {
      setBusy(false);
    }
  }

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
          <p className="text-sm leading-relaxed text-ink-500">
            {t("여기로 붙인 앱은 키 없는 연결이라 AI 예산과 프로젝트 예산을 쓸 수 없습니다.",
              "Apps connected this way have no key, so AI and project budgets don't apply.")}
          </p>
          <ClaudeDesktopCard status={status} busy={busy} msg={msg} onConnect={() => void connectDesktop()} />
          <OtherClientsCard tempNoPath={tempNoPath} mcpPath={mcpPath} />
        </div>
      )}
    </section>
  );
}
