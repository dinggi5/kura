// 주소록 이름표 — 창마다 한 번 읽어 두고 다른 창의 변경은 동기화 이벤트로 다시 읽는다.
// 결제 허용 판단에는 쓰지 않는다. 이름은 표시용이며 앱 밖에서 바뀔 수 있다.

import { useCallback, useEffect, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { notifySync, useSync } from "@/lib/sync";

type Names = Record<string, string>;
type Book = { names: Names };

let names: Names = {};
let loading: Promise<void> | null = null;
let loaded = false;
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

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function nameOf(book: Names, addr: string | null | undefined): string | null {
  if (!addr) return null;
  return book[addr.trim().toLowerCase()] ?? null;
}

export async function saveAddressName(addr: string, name: string): Promise<void> {
  const book = await invoke<Book>("set_address_name", { addr, name });
  publish(book.names);
  notifySync();
}

export function useAddressBook() {
  const book = useSyncExternalStore(subscribe, () => names);
  useEffect(() => {
    if (!loaded) void reloadAddressBook();
  }, []);
  useSync(reloadAddressBook);
  const lookup = useCallback((addr: string | null | undefined) => nameOf(book, addr), [book]);
  return { names: book, nameOf: lookup };
}
