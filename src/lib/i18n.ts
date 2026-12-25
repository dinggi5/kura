// 한국어/영어 인라인 번역. 언어 전환 시 창을 리로드해 상수·훅 밖 문구까지 일괄 갱신한다.

import { invoke } from "@tauri-apps/api/core";

export type Lang = "ko" | "en";

/** 첫 프레임 언어 동기화용 로컬 캐시(정본은 settings.json). */
const CACHE_KEY = "kura.lang";
const RETURN_KEY = "kura.returnPage";

/** 언어 전환 리로드 직전 기록한 복귀 화면을 1회만 꺼낸다. */
export function takeReturnPage(): string | null {
  try {
    const v = sessionStorage.getItem(RETURN_KEY);
    sessionStorage.removeItem(RETURN_KEY);
    return v;
  } catch {
    return null;
  }
}

function cached(): Lang | null {
  try {
    const v = localStorage.getItem(CACHE_KEY);
    return v === "ko" || v === "en" ? v : null;
  } catch {
    return null;
  }
}

/** 로컬 캐시 저장. 저장 불가 환경에서의 무한 리로드를 막기 위해 성공 여부를 반환한다. */
function remember(l: Lang): boolean {
  try {
    localStorage.setItem(CACHE_KEY, l);
    return true;
  } catch {
    return false;
  }
}

/** localStorage 사용 불가 환경용 URL 쿼리 폴백. */
function fromUrl(): Lang | null {
  try {
    const v = new URLSearchParams(location.search).get("lang");
    return v === "ko" || v === "en" ? v : null;
  } catch {
    return null;
  }
}

function detect(): Lang {
  return typeof navigator !== "undefined" && navigator.language?.toLowerCase().startsWith("en")
    ? "en"
    : "ko";
}

// 모듈 로드 시점에 동기 확정해 상수 정의 안에서도 t()를 사용할 수 있게 한다.
let current: Lang = fromUrl() ?? cached() ?? detect();

export function lang(): Lang {
  return current;
}

export function t<T>(ko: T, en: T): T {
  return current === "en" ? en : ko;
}

export function locale(): string {
  return current === "en" ? "en-US" : "ko-KR";
}

// 미저장 폼·송금 진행 중 다른 창 언어 변경으로 창이 리로드되어 입력이 유실되는 것을 막는 카운터.
let reloadHolds = 0;

/** 언어 동기화 리로드를 보류한다. 반환된 해제 함수는 멱등하다. */
export function holdLangReload(): () => void {
  reloadHolds += 1;
  let done = false;
  return () => {
    if (!done) {
      done = true;
      reloadHolds -= 1;
    }
  };
}

export async function initLang(): Promise<void> {
  document.documentElement.lang = current;
  let backend: Lang;
  try {
    backend = (await invoke<string>("get_lang")) === "en" ? "en" : "ko";
  } catch {
    return;
  }
  if (backend === current) {
    remember(current);
    return;
  }
  if (reloadHolds > 0) return;
  if (remember(backend)) {
    window.location.reload();
    return;
  }
  // 캐시 저장이 막힌 환경에서는 URL 쿼리로 1회만 리로드해 무한 루프를 방지한다.
  if (fromUrl()) {
    current = backend;
    document.documentElement.lang = current;
    return;
  }
  location.search = `?lang=${backend}`;
}

/** 백엔드 저장이 성공한 뒤에만 리로드한다. */
export async function chooseLang(next: Lang, returnTo?: string): Promise<void> {
  if (next === current) return;
  const release = holdLangReload();
  try {
    await invoke("set_lang", { lang: next });
  } catch (e) {
    release();
    throw e;
  }
  if (returnTo) {
    try {
      sessionStorage.setItem(RETURN_KEY, returnTo);
    } catch {
      /* 복귀 위치 저장이 막혀도 언어 전환은 정상 진행한다 */
    }
  }
  if (remember(next)) {
    window.location.reload();
  } else {
    location.search = `?lang=${next}`;
  }
}
