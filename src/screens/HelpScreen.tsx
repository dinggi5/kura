// 도움말 화면 — 섹션 스택(스크롤형 레퍼런스). 큰 창에서는 카드·구분선 없는 평평한 여백 위계를 적용한다.
// 콘텐츠는 helpContent.tsx 한 곳에서 환영 투어(WelcomeTour)와 공유한다.

import { openUrl } from "@tauri-apps/plugin-opener";
import { motion } from "framer-motion";
import { ExternalLink, HelpCircle } from "lucide-react";
import { cn } from "@/lib/cn";
import { GITHUB_URL, HELP_SECTIONS } from "@/lib/helpContent";
import { cardBase } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";

export function HelpScreen({ onClose }: { onClose: () => void }) {
  return (
    <SubPageShell
      icon={<HelpCircle size={isWindow ? 18 : 13} />}
      title={t("도움말", "Help")}
      onClose={isWindow ? undefined : onClose}
    >
      <div className={cn("w-full flex flex-col", isWindow ? "gap-9 pb-4" : "gap-3.5 pb-4")}>
        {HELP_SECTIONS.map((s, i) => (
          <motion.section
            key={s.id}
            initial={{ opacity: 0, y: 6 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.2, delay: i * 0.03, ease: [0.25, 0.1, 0.3, 1] }}
            className={cn(!isWindow && cn(cardBase, "px-5 py-5"))}
          >
            <div className="flex items-start gap-3.5">
              <div
                className={cn(
                  "shrink-0 w-10 h-10 rounded-full flex items-center justify-center text-ok",
                  isWindow ? "bg-surface" : "bg-ok-tint",
                )}
              >
                {s.icon}
              </div>
              <div className="flex-1 min-w-0 pt-0.5">
                <h2 className="text-md font-semibold tracking-tight text-ink-900">{s.title}</h2>
                <div className="mt-2 text-sm leading-relaxed text-ink-500">{s.body}</div>
              </div>
            </div>
          </motion.section>
        ))}

        <button
          type="button"
          onClick={() => openUrl(GITHUB_URL).catch(() => {})}
          className="mt-2 inline-flex items-center justify-center gap-1.5 text-sm font-medium text-ink-500 hover:text-ok transition-colors"
        >
          <ExternalLink size={13} />
          {t("GitHub에서 전체 문서 보기", "Read the full docs on GitHub")}
        </button>
      </div>
    </SubPageShell>
  );
}
