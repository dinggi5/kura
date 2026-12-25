// 주소록 본문(큰 창 설정 인라인 접기/펼치기와 팝오버 모달 공용).
// 이름은 이 기기 표시용이고, 방패 표시는 봉인된 자율 결제 허용 판매자·주소를 뜻한다.

import { useEffect, useMemo, useRef, useState } from "react";
import { Plus } from "lucide-react";
import { cn } from "@/lib/cn";
import { isAddressLike } from "@/lib/format";
import { saveAddressName, useAddressBook } from "@/lib/addressBook";
import { FieldHint, inputBase } from "@/components/ui";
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

export function AddressBookContent({
  chainName,
  trustedAddrs,
  trustedSellers,
  error,
  setError,
  onRevoke,
  onRevokeSeller,
  inline = false,
  adding: controlledAdding,
  onAddingChange,
  fallbackFocusRef,
  onEscapeStateRef,
}: {
  chainName: string;
  trustedAddrs: string[];
  trustedSellers: TrustedSeller[];
  error: string | null;
  setError: (error: string | null) => void;
  onRevoke: (addr: string) => Promise<void>;
  onRevokeSeller: (origin: string, payTo: string) => Promise<void>;
  inline?: boolean;
  adding?: boolean;
  onAddingChange?: (v: boolean) => void;
  fallbackFocusRef?: React.RefObject<HTMLButtonElement | null>;
  onEscapeStateRef?: React.MutableRefObject<(() => boolean) | null>;
}) {
  const { names } = useAddressBook();
  const [active, setActive] = useState<{ addr: string; mode: RowMode } | null>(null);
  const [activeSeller, setActiveSeller] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [localAdding, setLocalAdding] = useState(false);
  const adding = controlledAdding ?? localAdding;
  const setAdding = onAddingChange ?? setLocalAdding;

  const [refocus, setRefocus] = useState<RefocusTarget>(null);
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
      .sort((a, b) =>
        a.name && b.name
          ? a.name.localeCompare(b.name)
          : a.name
            ? -1
            : b.name
              ? 1
              : a.addr.localeCompare(b.addr),
      );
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

  if (onEscapeStateRef) {
    onEscapeStateRef.current = () => {
      if (active) {
        finish(active.addr);
        return true;
      }
      if (activeSeller) {
        finishSeller(activeSeller);
        return true;
      }
      if (adding) {
        closeAdd();
        return true;
      }
      return false;
    };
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
      const fallback = fallbackFocusRef?.current ?? addBtnRef.current ?? null;
      let el: HTMLElement | null;
      if (target === "add") {
        el = addBtnRef.current ?? fallback;
      } else if (target.kind === "seller") {
        const at = (i: number) => (i >= 0 && i < sellers.length ? sellerKey(sellers[i]) : "");
        el =
          sellerActionRefs.current.get(target.key) ??
          sellerActionRefs.current.get(at(target.index) || at(target.index - 1)) ??
          actionRefs.current.get(list[0]?.addr ?? "") ??
          fallback;
      } else {
        el =
          actionRefs.current.get(target.addr) ??
          actionRefs.current.get(list[target.index]?.addr ?? list[target.index - 1]?.addr ?? "") ??
          fallback;
      }
      if (el && !el.closest("[inert]")) el.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [refocus, entries, trustedSellers, fallbackFocusRef]);

  return (
    <div>
      {!inline && (
        <p className="mt-3 text-sm leading-relaxed text-ink-500">
          {t(
            "이름은 이 기기에서 알아보기 위한 표시입니다. 방패 표시는 승인 창에서 자율 결제를 허용한 판매자·주소이며, 철회하면 다음 결제 때 다시 비밀번호를 묻습니다.",
            "Names are labels on this device. The shield marks sellers and addresses you explicitly allowed for autopay. Remove allowance and the next payment asks again.",
          )}
        </p>
      )}
      {error && <p role="alert" className="mt-2.5 text-sm leading-snug text-danger">{error}</p>}

      {trustedSellers.length > 0 && (
        <div className={inline ? "mt-2" : "mt-4"}>
          <p className="text-sm font-medium text-ink-500">
            {t("허용된 판매자", "Allowed sellers")}
          </p>
          <ul className={cn("mt-1.5 flex flex-col gap-1 -mx-2", !inline && "max-h-40 overflow-y-auto")}>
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
        trustedSellers.length === 0 && !adding && (
          <p className={cn(inline ? "mt-2.5 text-sm text-ink-500" : "mt-5 mb-1 text-sm text-ink-500")}>
            {t("등록된 주소가 없습니다.", "No saved addresses yet.")}
          </p>
        )
      ) : (
        <div className={cn(trustedSellers.length > 0 ? "mt-4" : inline ? "mt-2" : "mt-4")}>
          {trustedSellers.length > 0 && (
            <p className="text-sm font-medium text-ink-500">{t("저장된 주소", "Saved addresses")}</p>
          )}
          <ul className={cn("mt-1.5 flex flex-col gap-1 -mx-2", !inline && "max-h-60 overflow-y-auto")}>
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
                onConfirmRemove={() =>
                  void act(e.addr, () =>
                    e.trusted ? onRevoke(e.addr) : saveAddressName(e.addr, ""),
                  )
                }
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
      ) : !inline ? (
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
          <Plus size={14} />
          {t("주소 추가", "Add address")}
        </button>
      ) : null}
    </div>
  );
}

function AddForm({
  busy,
  onSave,
  onCancel,
}: {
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
      className="mt-3 space-y-2"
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
