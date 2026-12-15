// 메인 화면 상단 배너 — 시드 백업 경고 + 긴급 잠금 안내 + 업데이트 알림 + 큰 창의 승인 안내.

import { motion } from "framer-motion";
import { AlertTriangle, ShieldAlert, X, ArrowUpCircle, Wallet } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { cn } from "@/lib/cn";
import { enter } from "@/components/ui";
import { t } from "@/lib/i18n";

export function BackupNag({ onBackup }: { onBackup: () => void }) {
  return (
    <motion.div
      {...enter}
      className={cn(
        "w-full max-w-md flex items-center gap-3 px-4 py-3",
        "rounded-[var(--radius-card)]",
        "bg-amber-50 dark:bg-amber-950/30",
        "border border-amber-200 dark:border-amber-900/50",
      )}
    >
      <AlertTriangle size={16} className="shrink-0 text-amber-600 dark:text-amber-500" />
      <p className="flex-1 min-w-0 text-[12px] leading-snug text-amber-800 dark:text-amber-300">
        {t(
          "시드 12단어를 아직 백업 안 했어요. 비번을 잊으면 복구 못 해요.",
          "You haven't backed up your 12 words yet. If you forget your password, there's no way back in.",
        )}
      </p>
      <button
        type="button"
        onClick={onBackup}
        className={cn(
          "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-[12px] tracking-tight",
          "bg-amber-600 text-white hover:bg-amber-700",
          "transition-colors duration-[var(--duration-base)]",
        )}
      >
        {t("백업하기", "Back up")}
      </button>
    </motion.div>
  );
}

/** 지원이 종료된 Arc 네트워크가 settings.json 에 남아 있어 안전하게 Base Sepolia 로 동작 중. */
export function LegacyArcBanner({ onOpenSettings }: { onOpenSettings: () => void }) {
  return (
    <motion.div
      {...enter}
      className={cn(
        "w-full max-w-md flex items-center gap-3 px-4 py-3",
        "rounded-[var(--radius-card)]",
        "bg-amber-50 dark:bg-amber-950/30",
        "border border-amber-200 dark:border-amber-900/50",
      )}
    >
      <AlertTriangle size={16} className="shrink-0 text-amber-600 dark:text-amber-500" />
      <p className="flex-1 min-w-0 text-[12px] leading-snug text-amber-800 dark:text-amber-300">
        {t(
          "Arc 네트워크 지원이 종료되어 안전을 위해 Base Sepolia(테스트넷)로 동작 중이에요. 설정에서 Base 네트워크를 골라 저장하세요.",
          "Arc network support has ended, so Kura is safely on Base Sepolia (testnet). Pick a Base network in Settings and save.",
        )}
      </p>
      <button
        type="button"
        onClick={onOpenSettings}
        className={cn(
          "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-[12px] tracking-tight",
          "bg-amber-600 text-white hover:bg-amber-700",
          "transition-colors duration-[var(--duration-base)]",
        )}
      >
        {t("설정 열기", "Settings")}
      </button>
    </motion.div>
  );
}

/** 설정 파일을 못 읽어 기본값으로 도는 중.
 *
 *  백엔드는 깨진 settings.json 의 한도·옵션을 보수적 기본값으로 조용히 접는다 — 앱이 안 뜨는
 *  것보단 낫지만 사용자가 고른 값이 아니다. 체인과 RPC 는 다르다: 파일의 그 두 필드만
 *  따로 읽어 화면·송금·MCP 가 같은 값을 쓴다 — 그래서 문구는 「화면에 보이는 대로」 라고만
 *  말한다(chain_id 까지 깨졌으면 연습용 체인·공식 RPC 로 접히고 화면도 그렇게 보인다).
 *  동작은 그대로 두고 그 사실만 알린다. 버튼은 없다 — 설정
 *  화면의 저장도 같은 이유로 막혀 있어서(read_settings_for_update) 안에서 할 수 있는 게 없다. */
export function SettingsBrokenBanner() {
  return (
    <motion.div
      {...enter}
      className={cn(
        "w-full max-w-md flex items-center gap-3 px-4 py-3",
        "rounded-[var(--radius-card)]",
        "bg-amber-50 dark:bg-amber-950/30",
        "border border-amber-200 dark:border-amber-900/50",
      )}
    >
      <AlertTriangle size={16} className="shrink-0 text-amber-600 dark:text-amber-500" />
      <p className="flex-1 min-w-0 text-[12px] leading-snug text-amber-800 dark:text-amber-300">
        {t(
          "설정 파일(~/.jigap/settings.json)을 읽지 못했어요. 한도·옵션은 기본값이고, 체인과 RPC는 지금 화면에 보이는 대로예요. 파일을 고치거나 지우면 돌아와요.",
          "Couldn't read the settings file (~/.jigap/settings.json). Limits and options are at their defaults; the chain and RPC are what the screens show. Fix or delete the file to get the rest back.",
        )}
      </p>
    </motion.div>
  );
}

/** 업데이트 알림.
 *
 *  메뉴바 상주 앱이라 사용자가 설정 화면을 안 열면 새 버전이 나온 걸 영영 모른다 —
 *  그러면 자동 업데이트를 넣은 이유(보안 수정판이 사용자에게 닿는 것)가 그대로 사라진다.
 *  그래서 지갑 화면에도 한 줄 띄운다.
 *
 *  다만 **여기서 바로 설치되지 않는다.** 버튼은 설정의 정보 카드로 보낸다 —
 *  버전과 릴리스 노트를 본 뒤 누르는 게 설치 승인이어야 한다(update.rs 의 정책과 같은 결).
 *  경고가 아니라 안내라서 색도 강조색 계열로, 접을 수 있게 둔다. */
export function UpdateBanner({
  version,
  onOpen,
  onHide,
}: {
  version: string;
  onOpen: () => void;
  onHide: () => void;
}) {
  return (
    <motion.div
      {...enter}
      className={cn(
        "w-full max-w-md flex items-center gap-3 px-4 py-3",
        "rounded-[var(--radius-card)]",
        "bg-[var(--color-ivory-50)] dark:bg-[var(--color-night-800)]",
        "border border-[var(--color-ivory-400)] dark:border-[var(--color-night-700)]",
      )}
    >
      <ArrowUpCircle size={16} className="shrink-0 text-[var(--color-accent)]" />
      <p className="flex-1 min-w-0 text-[12px] leading-snug text-[var(--color-ink-500)]">
        {t(
          <>
            새 버전 <span className="num font-mono">{version}</span> 이 나왔어요.
          </>,
          <>
            Version <span className="num font-mono">{version}</span> is available.
          </>,
        )}
      </p>
      <button
        type="button"
        onClick={onOpen}
        className={cn(
          "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-[12px] tracking-tight",
          "bg-[var(--color-accent)] text-white hover:bg-[var(--color-accent-hover)]",
          "transition-colors duration-[var(--duration-base)]",
        )}
      >
        {t("살펴보기", "See what's new")}
      </button>
      <button
        type="button"
        onClick={onHide}
        aria-label={t("업데이트 알림 접기", "Dismiss update notice")}
        className={cn(
          "shrink-0 h-8 w-8 flex items-center justify-center rounded-[var(--radius-pill)]",
          "text-[var(--color-ink-300)] hover:text-[var(--color-ink-500)]",
          "transition-colors duration-[var(--duration-base)]",
        )}
      >
        <X size={14} />
      </button>
    </motion.div>
  );
}

export function LockBanner({ onUnlock }: { onUnlock: () => void }) {
  return (
    <motion.div
      {...enter}
      className={cn(
        "w-full max-w-md flex items-center gap-3 px-4 py-3",
        "rounded-[var(--radius-card)]",
        "bg-red-50 dark:bg-red-950/30",
        "border border-red-200 dark:border-red-900/50",
      )}
    >
      <ShieldAlert size={16} className="shrink-0 text-red-600 dark:text-red-500" />
      <p className="flex-1 min-w-0 text-[12px] leading-snug text-red-800 dark:text-red-300">
        {t(
          "긴급 잠금이 켜져 있어요. 모든 송금이 차단돼요.",
          "Emergency lock is on. Every payment is blocked.",
        )}
      </p>
      <button
        type="button"
        onClick={onUnlock}
        className={cn(
          "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-[12px] tracking-tight",
          "bg-red-600 text-white hover:bg-red-700",
          "transition-colors duration-[var(--duration-base)]",
        )}
      >
        {t("해제", "Turn off")}
      </button>
    </motion.div>
  );
}

/** 큰 창에서 결제 승인 요청이 기다리는 중.
 *
 *  승인은 메뉴바 팝오버만 한다(src-tauri/src/appwin.rs 머리) — 보통은 요청이 오는 순간 팝오버가 늘 위로
 *  뜨니 이 띠가 할 일이 없다. 있는 이유는 사람이 그 팝오버를 일부러 닫아 둔 경우: 그러면
 *  만료 1분 전까지 다시 안 뜨는데, 사람은 지금 이 큰 창을 보고 있다. 버튼이 팝오버를 다시 띄운다. */
export function ApprovalElsewhereBanner() {
  return (
    <motion.div
      {...enter}
      className={cn(
        "w-full max-w-md flex items-center gap-3 px-4 py-3",
        "rounded-[var(--radius-card)]",
        "bg-[var(--color-ivory-50)] dark:bg-[var(--color-night-800)]",
        "border border-[var(--color-ivory-400)] dark:border-[var(--color-night-700)]",
      )}
    >
      <Wallet size={16} className="shrink-0 text-[var(--color-accent)]" />
      <p className="flex-1 min-w-0 text-[12px] leading-snug text-[var(--color-ink-500)]">
        {t("결제 승인을 기다리는 요청이 있어요.", "A payment is waiting for your approval.")}
      </p>
      <button
        type="button"
        onClick={() => invoke("show_approval").catch(() => {})}
        className={cn(
          "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-[12px] tracking-tight",
          "bg-[var(--color-accent)] text-white hover:bg-[var(--color-accent-hover)]",
          "transition-colors duration-[var(--duration-base)]",
        )}
      >
        {t("승인 창 열기", "Review")}
      </button>
    </motion.div>
  );
}
