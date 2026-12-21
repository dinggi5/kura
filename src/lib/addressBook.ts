// 주소록 이름표 — 창마다 한 번 읽어 두고 다른 창의 변경은 동기화 이벤트로 다시 읽는다.
// 결제 허용 판단에는 쓰지 않는다. 이름은 표시용이며 앱 밖에서 바뀔 수 있다.

import { useCallback, useEffect, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { notifySync } from "@/lib/sync";

type Names = Record<string, string>;
type Book = { names: Names };

let names: Names = {};
let loading: Promise<void> | null = null;
let loaded = false;
let stopWatching: (() => void) | null = null;
const listeners = new Set<() => void>();

function publish(next: Names) {
  names = next;
  loaded = true;
  listeners.forEach((fn) => fn());
}

export function reloadAddressBook(): Promise<void> {
  loading ??= invoke<Book>("get_address_book")
    .then((book) => publish(book.names))
    .catch(() => {})
    .finally(() => {
      loading = null;
    });
  return loading;
}

// 행마다 훅을 써도 창 하나에 리스너는 한 벌만 둔다.
function watch(): () => void {
  const off = listen("kura-sync", () => void reloadAddressBook());
  const onReturn = () => {
    if (!document.hidden) void reloadAddressBook();
  };
  window.addEventListener("focus", onReturn);
  document.addEventListener("visibilitychange", onReturn);
  return () => {
    void off.then((f) => f());
    window.removeEventListener("focus", onReturn);
    document.removeEventListener("visibilitychange", onReturn);
  };
}

function subscribe(fn: () => void) {
  listeners.add(fn);
  stopWatching ??= watch();
  return () => {
    listeners.delete(fn);
    if (listeners.size === 0 && stopWatching) {
      stopWatching();
      stopWatching = null;
    }
  };
}

// 같은 이름이 여러 주소에 붙어 있으면 어느 쪽인지 오인할 수 있어 이름을 보여 주지 않는다.
function uniqueNames(book: Names): Names {
  const count = new Map<string, number>();
  for (const name of Object.values(book)) {
    const key = name.normalize("NFKC").toLowerCase();
    count.set(key, (count.get(key) ?? 0) + 1);
  }
  return Object.fromEntries(Object.entries(book)
    .filter(([, name]) => count.get(name.normalize("NFKC").toLowerCase()) === 1));
}

export async function saveAddressName(addr: string, name: string): Promise<void> {
  const book = await invoke<Book>("set_address_name", { addr, name });
  publish(book.names);
  notifySync();
}

let uniqueCache: { from: Names; to: Names } | null = null;
function unique(book: Names): Names {
  if (uniqueCache?.from !== book) uniqueCache = { from: book, to: uniqueNames(book) };
  return uniqueCache.to;
}

/** names 는 주소록 화면용 원본, shown·nameOf 는 중복 이름을 뺀 표시용이다. */
export function useAddressBook() {
  const book = useSyncExternalStore(subscribe, () => names);
  useEffect(() => {
    if (!loaded) void reloadAddressBook();
  }, []);
  const shown = unique(book);
  const nameOf = useCallback(
    (addr: string | null | undefined) => (addr ? shown[addr.trim().toLowerCase()] ?? null : null),
    [shown],
  );
  return { names: book, shown, nameOf };
}
