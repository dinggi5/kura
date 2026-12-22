// 메인 화면 상단 배너 — 시드 백업 경고 + 긴급 잠금 안내 + 업데이트 알림 + 큰 창의 승인 안내.

import { motion } from "framer-motion";
import { AlertTriangle, ShieldAlert, X, ArrowUpCircle, Wallet } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { cn } from "@/lib/cn";
import { useDataDirLabel } from "@/lib/dataDir";
import { enter } from "@/components/ui";
import { t } from "@/lib/i18n";

const bannerBase = "w-full flex items-center gap-3 px-4 py-3 rounded-[var(--radius-card)]";
const dangerBanner = cn(bannerBase, "bg-danger-tint");
const okBanner = cn(bannerBase, "bg-ok-tint");

const dangerPillBtn = cn(
  "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
  "bg-danger text-danger-fg hover:bg-danger-hover",
  "transition-colors duration-[var(--duration-base)]",
);

const okPillBtn = cn(
  "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
  "bg-ok text-ok-fg hover:bg-ok-hover",
  "transition-colors duration-[var(--duration-base)]",
);

export function BackupNag({ onBackup }: { onBackup: () => void }) {
  return (
    <motion.div {...enter} className={dangerBanner}>
      <AlertTriangle size={16} className="shrink-0 text-danger" />
      <p className="flex-1 min-w-0 text-sm leading-snug text-ink-900">
        {t(
          "복구 문구 12단어를 아직 백업하지 않았습니다. 비밀번호를 잊으면 되찾을 수 없습니다.",
          "You haven't backed up your 12-word recovery phrase. If you forget your password, there's no way back in.",
        )}
      </p>
      <button type="button" onClick={onBackup} className={dangerPillBtn}>
        {t("백업하기", "Back up")}
      </button>
    </motion.div>
  );
}

/** 지원이 종료된 Arc 네트워크가 settings.json 에 남아 있어 안전하게 Base Sepolia 로 동작 중. */
export function LegacyArcBanner({ onOpenSettings }: { onOpenSettings: () => void }) {
  return (
    <motion.div {...enter} className={dangerBanner}>
      <AlertTriangle size={16} className="shrink-0 text-danger" />
      <p className="flex-1 min-w-0 text-sm leading-snug text-ink-900">
        {t(
          "Arc 네트워크 지원이 종료되어 안전을 위해 Base Sepolia(테스트넷)로 동작 중입니다. 설정에서 Base 네트워크를 골라 저장하십시오.",
          "Arc network support has ended, so Kura is safely on Base Sepolia (testnet). Pick a Base network in Settings and save.",
        )}
      </p>
      <button type="button" onClick={onOpenSettings} className={dangerPillBtn}>
        {t("설정 열기", "Settings")}
      </button>
    </motion.div>
  );
}

/** settings.json 파싱 실패 안내 배너(한도·옵션은 보수적 기본값으로 동작). */
export function SettingsBrokenBanner() {
  const dataDir = useDataDirLabel();
  return (
    <motion.div {...enter} className={dangerBanner}>
      <AlertTriangle size={16} className="shrink-0 text-danger" />
      <p className="flex-1 min-w-0 text-sm leading-snug text-ink-900">
        {t(
          `설정 파일(${dataDir}/settings.json)을 읽지 못했습니다. 한도·옵션은 기본값이고, 체인과 RPC는 지금 화면에 보이는 대로입니다. 파일을 고치거나 지우면 돌아옵니다.`,
          `Couldn't read the settings file (${dataDir}/settings.json). Limits and options are at their defaults; the chain and RPC are what the screens show. Fix or delete the file to get the rest back.`,
        )}
      </p>
    </motion.div>
  );
}

/** 업데이트 알림 배너(릴리스 노트 확인 후 수동 설치하도록 설정의 정보 카드로 이동). */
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
    <motion.div {...enter} className={okBanner}>
      <ArrowUpCircle size={16} className="shrink-0 text-ok" />
      <p className="flex-1 min-w-0 text-sm leading-snug text-ink-900">
        {t(
          <>
            새 버전 <span className="num font-mono">{version}</span> 이 나왔습니다.
          </>,
          <>
            Version <span className="num font-mono">{version}</span> is available.
          </>,
        )}
      </p>
      <button type="button" onClick={onOpen} className={okPillBtn}>
        {t("살펴보기", "See what's new")}
      </button>
      <button
        type="button"
        onClick={onHide}
        aria-label={t("업데이트 알림 접기", "Dismiss update notice")}
        className={cn(
          "shrink-0 h-8 w-8 flex items-center justify-center rounded-[var(--radius-pill)]",
          "text-ink-500 hover:text-ink-900",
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
    <motion.div {...enter} className={dangerBanner}>
      <ShieldAlert size={16} className="shrink-0 text-danger" />
      <p className="flex-1 min-w-0 text-sm leading-snug text-ink-900">
        {t(
          "긴급 잠금이 켜져 있습니다. 모든 결제와 송금을 막습니다.",
          "Emergency lock is on. All payments and transfers are blocked.",
        )}
      </p>
      <button type="button" onClick={onUnlock} className={dangerPillBtn}>
        {t("해제", "Turn off")}
      </button>
    </motion.div>
  );
}

/** 큰 창에서 대기 중인 결제 승인을 팝오버로 유도하는 배너. */
export function ApprovalElsewhereBanner() {
  return (
    <motion.div {...enter} className={okBanner}>
      <Wallet size={16} className="shrink-0 text-ok" />
      <p className="flex-1 min-w-0 text-sm leading-snug text-ink-900">
        {t("결제 승인을 기다리는 요청이 있습니다.", "A payment is waiting for your approval.")}
      </p>
      <button
        type="button"
        onClick={() => invoke("show_approval").catch(() => {})}
        className={okPillBtn}
      >
        {t("승인 창 열기", "Review")}
      </button>
    </motion.div>
  );
}
