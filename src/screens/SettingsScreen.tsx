// 설정 화면 — 앱 · 네트워크 · 결제 · 알림 · 보안 · 정보 묶음.
// 큰 창은 왼쪽 228px 회색 목록(하단 Kura 종료 포함) + 오른쪽 본문, 팝오버는 묶음 카드를 차례로 쌓는다.

import { useEffect, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Check, Loader2, Settings as SettingsIcon } from "lucide-react";
import { cn } from "@/lib/cn";
import { chainFromId } from "@/lib/chain";
import type { Settings, SpendView } from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import type { VaultLoadState } from "@/lib/vaultTypes";
import { cardBase, enter, primaryBtn } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { RailPage, Selectable } from "@/components/win";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { AboutSection } from "@/screens/settings/AboutSection";
import { AppSection, NetworkSection, NotifySection, SecuritySection } from "@/screens/settings/FormSections";
import { PaySection } from "@/screens/settings/PaySection";
import { QuitAppRow } from "@/screens/settings/QuitAppRow";
import { NavCtx } from "@/screens/settings/Section";
import { AddressBookModal } from "@/screens/settings/AddressBookModal";
import { useTrustedAddrs } from "@/screens/settings/useTrustedAddrs";
import { useSettingsForm, type SettingsGroupId } from "@/screens/settings/useSettingsForm";

export type { SettingsGroupId };

export function SettingsScreen({
  current,
  spend,
  update,
  suspended = false,
  initialGroup,
  onGuard,
  onModalOpenChange,
  onSaved,
  onClose,
  vaultState,
  onOpenVault,
}: {
  current: Settings | null;
  spend: SpendView | null;
  update: UpdateHook;
  suspended?: boolean;
  initialGroup?: SettingsGroupId;
  onGuard?: (g: { busy: boolean; dirty: boolean }) => void;
  onModalOpenChange?: (open: boolean) => void;
  onSaved?: () => Promise<Settings | null>;
  onClose: () => void;
  vaultState?: VaultLoadState;
  onOpenVault?: () => void;
}) {
  const [navId, setNavId] = useState<SettingsGroupId>(() => initialGroup ?? "app");
  const [showTrusted, setShowTrusted] = useState(false);
  const [quitOpen, setQuitOpen] = useState(false);

  const form = useSettingsForm({
    current,
    onGuard,
    onSaved,
    onClose,
    onJumpGroup: setNavId,
  });

  const {
    trusted,
    error: trustedError,
    setError: setTrustedError,
    revoke: revokeTrusted,
    revokeSeller: revokeTrustedSeller,
  } = useTrustedAddrs(current?.chain_id, form.closed);

  useEffect(() => {
    if (initialGroup) setNavId(initialGroup);
  }, [initialGroup]);

  useEffect(() => {
    onModalOpenChange?.(showTrusted || quitOpen);
  }, [showTrusted, quitOpen, onModalOpenChange]);
  useEffect(() => () => onModalOpenChange?.(false), [onModalOpenChange]);

  const groups: { id: SettingsGroupId; label: string }[] = [
    { id: "app", label: t("앱", "App") },
    { id: "network", label: t("네트워크", "Network") },
    { id: "pay", label: t("결제", "Payments") },
    { id: "notify", label: t("알림", "Notifications") },
    { id: "security", label: t("보안", "Security") },
    { id: "about", label: t("정보", "About") },
  ];
  const active = groups.find((g) => g.id === navId) ?? groups[0];
  const aboutInWindow = isWindow && navId === "about";

  const saveBar = (
    <>
      {form.error && <p className="text-sm text-danger font-mono break-all win:mb-3">{form.error}</p>}
      <div className="mt-2 flex items-center gap-3">
        <button
          type="button"
          onClick={() => void form.save()}
          disabled={form.busy || (isWindow && !form.dirty)}
          className={cn(primaryBtn, isWindow ? "h-9 w-auto px-5 font-semibold" : "mt-1")}
        >
          {form.busy ? <Loader2 size={15} className="animate-spin" /> : !isWindow && form.saved ? <Check size={15} /> : null}
          {isWindow
            ? t("저장하기", "Save")
            : form.saved
              ? t("저장됨", "Saved")
              : t("저장하고 닫기", "Save and close")}
        </button>
        {isWindow && (
          <AnimatePresence>
            {form.saved && (
              <motion.span
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                transition={{ duration: 0.18 }}
                className="shrink-0 inline-flex items-center gap-1 text-sm text-ink-500"
              >
                <Check size={13} />
                {t("저장됨", "Saved")}
              </motion.span>
            )}
          </AnimatePresence>
        )}
      </div>
    </>
  );

  const body = (
    <>
      {!form.s ? (
        <motion.section {...enter} className={cn(!isWindow && cn(cardBase, "px-6 py-10"), isWindow && "py-12")}>
          <div className="flex flex-col items-center">
            <Loader2 size={24} className="animate-spin text-ok" />
            <p className="mt-3 text-md text-ink-500">{t("설정 불러오는 중…", "Loading settings…")}</p>
          </div>
        </motion.section>
      ) : (
        <fieldset disabled={form.busy} className={cn("flex flex-col border-0 p-0 m-0 min-w-0", !isWindow && "gap-3.5")}>
          <AppSection
            autostart={form.autostart}
            dirty={form.dirty}
            fiat={current?.fiat}
            onToggleAutostart={form.toggleAutostart}
          />
          <NetworkSection
            s={form.s}
            currentChainId={current?.chain_id}
            chain={form.chain}
            onSelectChain={form.selectChain}
            onToggle={form.toggle}
          />
          <PaySection
            s={form.s}
            chain={form.chain}
            spend={form.chain.id === chainFromId(current?.chain_id).id ? spend : null}
            trusted={trusted}
            trustedError={trustedError}
            setTrustedError={setTrustedError}
            autopay={form.autopay}
            autopayErrors={form.autopayErrors}
            autopayTouched={form.autopayTouched}
            onRevokeTrusted={revokeTrusted}
            onRevokeTrustedSeller={revokeTrustedSeller}
            onField={form.field}
            onToggle={form.toggle}
            onToggleAutopay={form.toggleAutopay}
            onToggleAutopayCustom={form.toggleAutopayCustom}
            onTouchAutopay={form.touchAutopay}
            onOpenAddressBook={() => {
              setTrustedError(null);
              setShowTrusted(true);
            }}
          />
          <NotifySection s={form.s} onToggle={form.toggle} />
          <SecuritySection
            s={form.s}
            currentChainId={current?.chain_id}
            chain={form.chain}
            rpcCustom={form.rpcCustom}
            onSetRpcCustom={form.setRpcCustom}
            onField={form.field}
            onToggle={form.toggle}
            vaultState={vaultState}
            onOpenVault={onOpenVault}
          />
          {!aboutInWindow && saveBar}
        </fieldset>
      )}

      {/* 정보 묶음은 설정 로드 실패 시에도 보이도록 폼 분기 밖에 둔다. */}
      <AboutSection update={update} autoCheck={current?.auto_check_update ?? false} />
      {aboutInWindow && form.s && (form.dirty || form.saved || form.error) && (
        <div className="flex flex-col">{saveBar}</div>
      )}
      {!isWindow && (
        <div className={cn(cardBase, "overflow-hidden")}>
          <QuitAppRow
            dirty={form.dirty}
            disabled={form.busy}
            suspended={suspended || showTrusted}
            variant="row"
            onOpenChange={setQuitOpen}
          />
        </div>
      )}
    </>
  );

  return (
    <>
      <div
        className={isWindow ? "flex flex-1 min-h-0 min-w-0" : undefined}
        inert={showTrusted || quitOpen ? true : undefined}
      >
        {isWindow ? (
          <NavCtx.Provider value={active.label}>
            <RailPage
              title={t("설정", "Settings")}
              nav={
                <ul className="flex flex-col gap-0.5" aria-label={t("설정 묶음", "Settings groups")}>
                  {groups.map((g) => (
                    <li key={g.id}>
                      <Selectable on={navId === g.id} onClick={() => setNavId(g.id)} className="px-3 py-2">
                        <span className={cn("text-md", navId === g.id ? "text-ink-900 font-semibold" : "text-ink-700")}>
                          {g.label}
                        </span>
                      </Selectable>
                    </li>
                  ))}
                </ul>
              }
              compactNav={
                <select
                  value={navId}
                  onChange={(e) => setNavId(e.target.value as SettingsGroupId)}
                  aria-label={t("설정 묶음", "Settings groups")}
                  className="h-9 max-w-full rounded-[var(--radius-pill)] px-3.5 text-md bg-surface text-ink-900 outline-none focus:ring-2 focus:ring-ok/40"
                >
                  {groups.map((g) => (
                    <option key={g.id} value={g.id}>
                      {g.label}
                    </option>
                  ))}
                </select>
              }
              navFooter={
                <QuitAppRow
                  dirty={form.dirty}
                  disabled={form.busy}
                  suspended={suspended || showTrusted}
                  variant="nav"
                  onOpenChange={setQuitOpen}
                />
              }
            >
              <div className="flex flex-col max-w-[680px]">{body}</div>
            </RailPage>
          </NavCtx.Provider>
        ) : (
          <SubPageShell
            icon={<SettingsIcon size={13} />}
            title={t("설정", "Settings")}
            onClose={form.close}
            closeDisabled={form.busy}
          >
            <div className="w-full flex flex-col gap-3.5">{body}</div>
          </SubPageShell>
        )}
      </div>

      <AnimatePresence>
        {!isWindow && showTrusted && trusted && (
          <AddressBookModal
            chainName={chainFromId(trusted.chain_id).name}
            trustedAddrs={trusted.addrs}
            trustedSellers={trusted.sellers}
            error={trustedError}
            setError={setTrustedError}
            onRevoke={revokeTrusted}
            onRevokeSeller={revokeTrustedSeller}
            onClose={() => {
              setTrustedError(null);
              setShowTrusted(false);
            }}
          />
        )}
      </AnimatePresence>
    </>
  );
}
