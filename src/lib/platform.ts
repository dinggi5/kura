// 실행 OS 판정과 OS별 단축키·표기 — 화면은 userAgent를 직접 읽지 않고 이 모듈만 쓴다.

const ua = typeof navigator === "undefined" ? "" : navigator.userAgent;

export const isMac = /mac/i.test(ua);
export const isWindows = /windows/i.test(ua);

/** CSS가 OS별 여백·모서리를 고를 수 있도록 <html data-os> 를 채운다. */
export function markPlatform(): void {
  if (isWindows) document.documentElement.dataset.os = "windows";
}

/** 문구에서 OS마다 이름이 다른 대상을 고른다. */
export function byOs<T>(mac: T, windows: T): T {
  return isWindows ? windows : mac;
}

/** 단축키 표기(⌘K · Ctrl+K). */
export function shortcutLabel(key: string): string {
  return isMac ? `⌘${key}` : `Ctrl+${key}`;
}

/** OS 기본 보조 키(⌘ · Ctrl)만 눌렸는지 확인한다. */
export function hasModKey(e: KeyboardEvent): boolean {
  return (isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) && !e.altKey;
}

/** 한글 자판에서는 key 가 «ㅏ»로 오므로, 라틴 문자가 아닐 때만 물리 키로 판정한다. */
export function isLetterKey(e: KeyboardEvent, letter: string): boolean {
  return /^[a-z]$/i.test(e.key)
    ? e.key.toLowerCase() === letter
    : e.code === `Key${letter.toUpperCase()}`;
}
