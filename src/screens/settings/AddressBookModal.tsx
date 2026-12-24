// 주소록 — 받는 주소의 이름표와 체인별 신뢰 주소를 한 목록으로 보여 준다.
// 이름은 표시용이고, 자율 결제 허용 여부는 봉인된 신뢰 주소만 따른다.

import { useEffect, useMemo, useRef, useState } from "react";
import { motion } from "framer-motion";
import { BookUser, Plus, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { isAddressLike } from "@/lib/format";
import { saveAddressName, useAddressBook } from "@/lib/addressBook";
import { modalCard, modalOverlay, inputBase, useDialogFocus, FieldHint } from "@/components/ui";
import { t } from "@/lib/i18n";
import type { TrustedSeller } from "@/lib/types";
import { AddressBookRow, type RowMode } from "./AddressBookRow";
import { TrustedSellerRow } from "./TrustedSellerRow";

type Entry = { addr: string; name: string | null; trusted: boolean };
type RefocusTarget =
  | { kind: "addr"; addr: string; index: number }
  | { kind: "seller"; key: string; index: number }
  | "add"
  | null;

const sellerKey = (s: TrustedSeller) => `${s.origin}|${s.pay_to}`;

export function AddressBookModal({
  chainName,
  trustedAddrs,
  trustedSellers,
  error,
  setError,
  onRevoke,
  onRevokeSeller,
  onClose,
}: {
  chainName: string;
  trustedAddrs: string[];
  trustedSellers: TrustedSeller[];
  error: string | null;
  setError: (error: string | null) => void;
  onRevoke: (addr: string) => Promise<void>;
  onRevokeSeller: (origin: string, payTo: string) => Promise<void>;
  onClose: () => void;
}) {
  const { names } = useAddressBook();
  const [active, setActive] = useState<{ addr: string; mode: RowMode } | null>(null);
  const [activeSeller, setActiveSeller] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);
  const [refocus, setRefocus] = useState<RefocusTarget>(null);
  const closeBtnRef = useRef<HTMLButtonElement>(null);
  const addBtnRef = useRef<HTMLButtonElement>(null);
  const actionRefs = useRef(new Map<string, HTMLButtonElement>());
  const sellerActionRefs = useRef(new Map<string, HTMLButtonElement>());
  const entriesRef = useRef<Entry[]>([]);
  const sellersRef = useRef<TrustedSeller[]>([]);
  sellersRef.current = trustedSellers;

  const entries = useMemo<Entry[]>(() => {
    const trusted = new Set(trustedAddrs);
    const all = new Set([...trustedAddrs, ...Object.keys(names)]);
    return [...all]
      .map((addr) => ({ addr, name: names[addr] ?? null, trusted: trusted.has(addr) }))
      .sort((a, b) => (a.name && b.name ? a.name.localeCompare(b.name)
        : a.name ? -1 : b.name ? 1 : a.addr.localeCompare(b.addr)));
  }, [names, trustedAddrs]);
  entriesRef.current = entries;

  function finish(addr: string) {
    setActive(null);
    setRefocus({ kind: "addr", addr, index: entriesRef.current.findIndex((e) => e.addr === addr) });
  }

  function finishSeller(key: string) {
    setActiveSeller(null);
    setRefocus({
      kind: "seller",
      key,
      index: sellersRef.current.findIndex((s) => sellerKey(s) === key),
    });
  }

  function closeAdd() {
    setAdding(false);
    setRefocus("add");
  }

  // 실패하면 편집·확인 상태를 그대로 두어 입력을 잃지 않게 한다.
  async function run(task: () => Promise<void>): Promise<boolean> {
    if (busy) return false;
    setBusy(true);
    setError(null);
    try {
      await task();
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    } finally {
      setBusy(false);
    }
  }

  // 작업이 끝나면 목록이 이미 바뀌어 있으므로 이웃 행을 찾을 순번은 미리 잡아 둔다.
  async function act(addr: string, task: () => Promise<void>) {
    const index = entriesRef.current.findIndex((e) => e.addr === addr);
    if (await run(task)) {
      setActive(null);
      setRefocus({ kind: "addr", addr, index });
    }
  }

  async function actSeller(key: string, task: () => Promise<void>) {
    const index = sellersRef.current.findIndex((s) => sellerKey(s) === key);
    if (await run(task)) {
      setActiveSeller(null);
      setRefocus({ kind: "seller", key, index });
    }
  }

  const dialogRef = useDialogFocus(() => {
    if (active) finish(active.addr);
    else if (activeSeller) finishSeller(activeSeller);
    else if (adding) closeAdd();
    else onClose();
  });
  useEffect(() => {
    setActive(null);
    setActiveSeller(null);
  }, [chainName]);
  useEffect(() => {
    if (!refocus) return;
    const target = refocus;
    const frame = requestAnimationFrame(() => {
      setRefocus(null);
      const list = entriesRef.current;
      const sellers = sellersRef.current;
      let el: HTMLElement | null;
      if (target === "add") {
        el = addBtnRef.current;
      } else if (target.kind === "seller") {
        const at = (i: number) => (i >= 0 && i < sellers.length ? sellerKey(sellers[i]) : "");
        el = sellerActionRefs.current.get(target.key) ??
          sellerActionRefs.current.get(at(target.index) || at(target.index - 1)) ??
          actionRefs.current.get(list[0]?.addr ?? "") ??
          closeBtnRef.current;
      } else {
        el = actionRefs.current.get(target.addr) ??
          actionRefs.current.get(list[target.index]?.addr ?? list[target.index - 1]?.addr ?? "") ??
          closeBtnRef.current;
      }
      if (el && !el.closest("[inert]")) el.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [refocus, entries, trustedSellers]);

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      onClick={onClose}
      className={modalOverlay}
    >
      <motion.section
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={t(`주소록 · ${chainName}`, `Address book · ${chainName}`)}
        initial={{ scale: 0.96, opacity: 0, y: 10 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
        onClick={(e) => e.stopPropagation()}
        className={cn(modalCard, "px-7 py-6 outline-none")}
      >
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-sm font-medium text-ink-900">
            <BookUser size={14} />
            {t(`주소록 · ${chainName}`, `Address book · ${chainName}`)}
          </span>
          <button
            ref={closeBtnRef}
            type="button"
            onClick={onClose}
            aria-label={t("닫기", "Close")}
            className="p-1.5 rounded-full text-ink-500 hover:text-ink-900 hover:bg-surface transition-colors"
          >
            <X size={14} />
          </button>
        </div>
        <p className="mt-3 text-sm leading-relaxed text-ink-500">
          {t(
            "이름은 이 기기에서 알아보기 위한 표시입니다. 방패 표시는 승인 창에서 자율 결제를 허용한 판매자·주소이며, 철회하면 다음 결제 때 다시 비밀번호를 묻습니다.",
            "Names are labels on this device. The shield marks sellers and addresses you explicitly allowed for autopay. Remove allowance and the next payment asks again.",
          )}
        </p>
        {error && <p role="alert" className="mt-2.5 text-sm leading-snug text-danger">{error}</p>}

        {trustedSellers.length > 0 && (
          <div className="mt-4">
            <p className="text-sm font-medium text-ink-500">
              {t("허용 판매자 (x402)", "Allowed sellers (x402)")}
            </p>
            <ul className="mt-1.5 max-h-40 overflow-y-auto flex flex-col gap-1 -mx-2">
              {trustedSellers.map((s) => {
                const key = sellerKey(s);
                return (
                  <TrustedSellerRow
                    key={key}
                    seller={s}
                    chainName={chainName}
                    confirming={activeSeller === key}
                    busy={busy}
                    actionRef={(el) => {
                      if (el) sellerActionRefs.current.set(key, el);
                      else sellerActionRefs.current.delete(key);
                    }}
                    onAskRemove={() => {
                      setAdding(false);
                      setActive(null);
                      setActiveSeller(key);
                    }}
                    onCancel={() => finishSeller(key)}
                    onConfirmRemove={() =>
                      void actSeller(key, () => onRevokeSeller(s.origin, s.pay_to))
                    }
                  />
                );
              })}
            </ul>
          </div>
        )}

        {entries.length === 0 ? (
          trustedSellers.length === 0 && (
            <p className="mt-5 mb-1 text-sm text-ink-500">
              {t("아직 허용 판매자나 주소가 없습니다.", "No allowed sellers or addresses yet.")}
            </p>
          )
        ) : (
          <div className={cn(trustedSellers.length > 0 ? "mt-5" : "mt-4")}>
            {trustedSellers.length > 0 && (
              <p className="text-sm font-medium text-ink-500">{t("주소록", "Address book")}</p>
            )}
            <ul className="mt-1.5 max-h-60 overflow-y-auto flex flex-col gap-1 -mx-2">
              {entries.map((e) => (
                <AddressBookRow
                  key={e.addr}
                  {...e}
                  chainName={chainName}
                  mode={active?.addr === e.addr ? active.mode : "view"}
                  busy={busy}
                  actionRef={(el) => {
                    if (el) actionRefs.current.set(e.addr, el);
                    else actionRefs.current.delete(e.addr);
                  }}
                  onEdit={() => {
                    setAdding(false);
                    setActiveSeller(null);
                    setActive({ addr: e.addr, mode: "edit" });
                  }}
                  onAskRemove={() => {
                    setAdding(false);
                    setActiveSeller(null);
                    setActive({ addr: e.addr, mode: "confirm" });
                  }}
                  onCancel={() => finish(e.addr)}
                  onSaveName={(name) => void act(e.addr, () => saveAddressName(e.addr, name))}
                  onConfirmRemove={() => void act(e.addr, () =>
                    e.trusted ? onRevoke(e.addr) : saveAddressName(e.addr, ""))}
                />
              ))}
            </ul>
          </div>
        )}

        {adding ? (
          <AddForm
            busy={busy}
            onCancel={closeAdd}
            onSave={async (addr, name) => {
              if (await run(() => saveAddressName(addr, name))) {
                setAdding(false);
                setRefocus({ kind: "addr", addr, index: 0 });
              }
            }}
          />
        ) : (
          <button
            ref={addBtnRef}
            type="button"
            onClick={() => {
              setActive(null);
              setActiveSeller(null);
              setAdding(true);
            }}
            className="mt-4 inline-flex items-center gap-1 text-sm font-medium text-ok hover:underline"
          >
            <Plus size={14} />{t("주소 추가", "Add address")}
          </button>
        )}
      </motion.section>
    </motion.div>
  );
}

function AddForm({ busy, onSave, onCancel }: {
  busy: boolean;
  onSave: (addr: string, name: string) => Promise<void>;
  onCancel: () => void;
}) {
  const [addr, setAddr] = useState("");
  const [name, setName] = useState("");
  const [touched, setTouched] = useState(false);
  const addrOk = isAddressLike(addr);
  const ok = addrOk && name.trim().length > 0;
  return (
    <form
      className="mt-4 space-y-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (ok && !busy) void onSave(addr.trim().toLowerCase(), name);
      }}
    >
      <input
        autoFocus
        value={addr}
        onChange={(e) => setAddr(e.target.value)}
        onBlur={() => setTouched(true)}
        placeholder="0x…"
        spellCheck={false}
        aria-label={t("주소", "Address")}
        className={cn(inputBase, "h-9 font-mono text-sm")}
      />
      {touched && addr.length > 0 && !addrOk && (
        <FieldHint>{t("0x로 시작하는 유효한 주소를 입력하십시오.", "Enter a valid address starting with 0x.")}</FieldHint>
      )}
      <input
        value={name}
        maxLength={24}
        onChange={(e) => setName(e.target.value)}
        placeholder={t("이름", "Name")}
        aria-label={t("이름", "Name")}
        className={cn(inputBase, "h-9 text-sm")}
      />
      <div className="flex justify-end gap-3 pt-1">
        <button type="button" onClick={onCancel} className="text-sm text-ink-500 hover:underline">
          {t("취소", "Cancel")}
        </button>
        <button type="submit" disabled={!ok || busy} className="text-sm font-medium text-ok hover:underline disabled:text-ink-300">
          {t("저장", "Save")}
        </button>
      </div>
    </form>
  );
}
