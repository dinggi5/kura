// 도움말 화면 — 큰 창은 228px 기본 전체 펼침 카테고리 목록 + 선택 주제 1건 2단 구조, 팝오버는 섹션 스택.
// 콘텐츠는 helpContent.tsx 한 곳에서 환영 투어(WelcomeTour)와 공유한다.

import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { motion, useReducedMotion } from "framer-motion";
import { ChevronRight, ExternalLink, HelpCircle } from "lucide-react";
import { cn } from "@/lib/cn";
import { GITHUB_URL, HELP_GROUPS, HELP_SECTIONS, type HelpGroupId } from "@/lib/helpContent";
import { cardBase } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { PageTitle, Selectable, useWidth } from "@/components/win";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";

function groupOf(topicId?: string): HelpGroupId {
  return HELP_SECTIONS.find((s) => s.id === topicId)?.group ?? HELP_GROUPS[0].id;
}

export function HelpScreen({
  onClose,
  initialTopic,
}: {
  onClose: () => void;
  initialTopic?: string;
}) {
  if (!isWindow) {
    return (
      <SubPageShell icon={<HelpCircle size={13} />} title={t("도움말", "Help")} onClose={onClose}>
        <div className="w-full flex flex-col gap-3.5 pb-4">
          {HELP_SECTIONS.map((s, i) => (
            <motion.section
              key={s.id}
              initial={{ opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              transition={{ duration: 0.2, delay: i * 0.03, ease: [0.25, 0.1, 0.3, 1] }}
              className={cn(cardBase, "px-5 py-5")}
            >
              <div className="flex items-start gap-3.5">
                <div className="shrink-0 w-10 h-10 rounded-full flex items-center justify-center bg-ok-tint text-ok">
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

  return <WindowHelp initialTopic={initialTopic} />;
}

function WindowHelp({ initialTopic }: { initialTopic?: string }) {
  const [page, pageW] = useWidth<HTMLDivElement>();
  const wide = pageW >= 690;
  const reducedMotion = useReducedMotion();
  const [id, setId] = useState(() => initialTopic || HELP_SECTIONS[0]?.id);
  const [openGroups, setOpenGroups] = useState<Set<HelpGroupId>>(
    () => new Set(HELP_GROUPS.map((g) => g.id)),
  );

  useEffect(() => {
    if (!initialTopic) return;
    setId(initialTopic);
    const g = groupOf(initialTopic);
    setOpenGroups((prev) => (prev.has(g) ? prev : new Set(prev).add(g)));
  }, [initialTopic]);

  const sec = HELP_SECTIONS.find((s) => s.id === id) ?? HELP_SECTIONS[0];
  const visibleGroupIds = HELP_GROUPS.filter((g) => HELP_SECTIONS.some((s) => s.group === g.id)).map(
    (g) => g.id,
  );
  const allOpen = visibleGroupIds.length > 0 && visibleGroupIds.every((gid) => openGroups.has(gid));

  const toggleAll = () => {
    setOpenGroups(allOpen ? new Set() : new Set(visibleGroupIds));
  };

  const toggleGroup = (gid: HelpGroupId) => {
    setOpenGroups((prev) => {
      const next = new Set(prev);
      if (next.has(gid)) next.delete(gid);
      else next.add(gid);
      return next;
    });
  };

  const selectTopic = (topicId: string) => {
    setId(topicId);
    const g = groupOf(topicId);
    setOpenGroups((prev) => (prev.has(g) ? prev : new Set(prev).add(g)));
  };

  const groupedList = (
    <div className="space-y-1">
      {HELP_GROUPS.map((g) => {
        const items = HELP_SECTIONS.filter((s) => s.group === g.id);
        if (!items.length) return null;
        const isOpen = openGroups.has(g.id);
        const hasActive = items.some((s) => s.id === sec.id);
        const panelId = `help-group-${g.id}`;
        return (
          <div key={g.id}>
            <button
              type="button"
              onClick={() => toggleGroup(g.id)}
              aria-expanded={isOpen}
              aria-controls={panelId}
              className={cn(
                "w-full rounded-[10px] px-3 py-2 flex items-center justify-between gap-2 text-left",
                "transition-colors duration-[var(--duration-fast)] hover:bg-surface-hover",
                hasActive ? "text-ink-900 font-semibold" : "text-ink-700 font-semibold",
              )}
            >
              <span className="text-md leading-snug">{g.title}</span>
              <span className="inline-flex items-center gap-1.5 shrink-0 text-sm font-normal num text-ink-500">
                <span>{items.length}</span>
                <ChevronRight
                  size={14}
                  className={cn(
                    "transition-transform duration-[var(--duration-base)] ease-[var(--ease-standard)]",
                    isOpen && "rotate-90 text-ink-900",
                  )}
                />
              </span>
            </button>
            <div
              id={panelId}
              inert={!isOpen ? true : undefined}
              className={cn(
                "grid transition-[grid-template-rows] duration-[var(--duration-base)] ease-[var(--ease-standard)]",
                isOpen ? "grid-rows-[1fr]" : "grid-rows-[0fr]",
              )}
            >
              <div className="overflow-hidden">
                <ul className="flex flex-col gap-0.5 pt-0.5 pb-2 pl-1.5">
                  {items.map((s) => (
                    <li key={s.id}>
                      <Selectable on={s.id === sec.id} onClick={() => selectTopic(s.id)} className="px-3 py-2">
                        <span
                          className={cn(
                            "block text-md leading-snug",
                            s.id === sec.id ? "text-ink-900 font-semibold" : "text-ink-700",
                          )}
                        >
                          {s.title}
                        </span>
                      </Selectable>
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );

  return (
    <div ref={page} className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {wide && (
        <nav
          aria-label={t("도움말 주제", "Help topics")}
          className="h-full w-[228px] shrink-0 overflow-y-auto bg-surface px-3 pt-[calc(var(--window-top)-4px)] pb-6 flex flex-col"
        >
          <div className="px-3 mb-4 flex items-center justify-between gap-2">
            <span className="text-sm font-semibold text-ink-900">{t("도움말", "Help")}</span>
            <button
              type="button"
              onClick={toggleAll}
              className="shrink-0 rounded text-sm text-ink-500 hover:text-ink-900 hover:underline transition-colors"
            >
              {allOpen ? t("모두 접기", "Collapse all") : t("모두 펼치기", "Expand all")}
            </button>
          </div>
          <div className="flex-1">{groupedList}</div>
          <div className="mt-4 pt-2 shrink-0 px-3">
            <button
              type="button"
              onClick={() => openUrl(GITHUB_URL).catch(() => {})}
              className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ink-900 hover:underline transition-colors"
            >
              <ExternalLink size={12} />
              {t("GitHub 전체 문서", "Full docs on GitHub")}
            </button>
          </div>
        </nav>
      )}
      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-[calc(var(--window-top)-4px)] pb-12">
        {!wide && (
          <select
            value={sec.id}
            onChange={(e) => selectTopic(e.target.value)}
            aria-label={t("주제", "Topic")}
            className="mb-5 h-9 max-w-full rounded-[var(--radius-pill)] px-3.5 text-md bg-surface text-ink-900 outline-none focus:ring-2 focus:ring-ok/40"
          >
            {HELP_GROUPS.map((g) => {
              const items = HELP_SECTIONS.filter((s) => s.group === g.id);
              if (!items.length) return null;
              return (
                <optgroup key={g.id} label={g.title}>
                  {items.map((s) => (
                    <option key={s.id} value={s.id}>
                      {s.title}
                    </option>
                  ))}
                </optgroup>
              );
            })}
          </select>
        )}
        <motion.div
          key={sec.id}
          initial={reducedMotion ? false : { opacity: 0, y: 6 }}
          animate={{ opacity: 1, y: 0 }}
          transition={reducedMotion ? { duration: 0 } : { duration: 0.18, ease: [0.4, 0, 0.2, 1] }}
        >
          <PageTitle title={sec.title} />
          <div className="mt-5 text-md leading-[1.75] max-w-[72ch] text-ink-700">{sec.body}</div>
          {!wide && (
            <button
              type="button"
              onClick={() => openUrl(GITHUB_URL).catch(() => {})}
              className="mt-8 inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ink-900 hover:underline transition-colors"
            >
              <ExternalLink size={12} />
              {t("GitHub 전체 문서", "Full docs on GitHub")}
            </button>
          )}
        </motion.div>
      </section>
    </div>
  );
}
