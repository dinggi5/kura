// x402 서비스 카탈로그(내장 검증 예시 + 사용자 로컬 추가) 클라이언트 유틸(오프라인 · 캐시 · origin 정규화 · 첫 결제 예시).

import { invoke } from "@tauri-apps/api/core";
import { BASE_MAINNET, BASE_SEPOLIA } from "./chain";
import { t } from "./i18n";
import { notifySync } from "./sync";

export interface ServiceEntry {
  id: string;
  name: string;
  category: string;
  chain_id: number;
  network: string;
  origin: string;
  method: string;
  url: string;
  approx_usdc: string;
  sample_body: string | null;
  docs_url: string;
  summary_ko: string;
  summary_en: string;
  note_ko: string;
  note_en: string;
  custom?: boolean;
}

export interface ServiceCatalogView {
  services: ServiceEntry[];
  custom_error: string | null;
}

export interface CustomServiceInput {
  name: string;
  url: string;
  category: string;
  chain_id: number;
  approx_usdc: string;
  summary: string;
  docs_url: string;
}

export interface CatalogOrigin {
  origin: string;
  label: string;
}

export interface FirstPaymentExample {
  chainId: number;
  testnet: boolean;
  serviceName: string;
  approxUsdc: string;
  prompt: string;
}

const FALLBACK_MAINNET = {
  id: "exa-search",
  name: "Exa Search",
  approxUsdc: "0.007",
  url: "https://api.exa.ai/search",
} as const;

const FALLBACK_TESTNET = {
  id: "weatherxm-testnet",
  name: "WeatherXM Testnet",
  approxUsdc: "0.005",
  url: "https://agent-testnet.weatherxm.com/api/current?lat=37.5665&lon=126.9780",
} as const;

let cachedCatalogView: Promise<ServiceCatalogView> | null = null;

/** 카탈로그 메모리 캐시를 비워 다음 조회에서 최신 사용자 추가 서비스를 다시 읽게 한다. */
export function invalidateCatalogCache(): void {
  cachedCatalogView = null;
}

/** 백엔드 내장·사용자 추가 x402 서비스 전체와 사용자 파일 오류 상태를 조회한다(오프라인 전용). */
export function loadServiceCatalogView(force = false): Promise<ServiceCatalogView> {
  if (force || !cachedCatalogView) {
    cachedCatalogView = invoke<ServiceCatalogView>("get_service_catalog").catch(() => {
      cachedCatalogView = null;
      return { services: [], custom_error: null };
    });
  }
  return cachedCatalogView;
}

/** 백엔드 카탈로그 항목 목록만 조회한다(오프라인 데이터, 외부 네트워크 요청 없음). */
export function loadServiceCatalog(force = false): Promise<ServiceEntry[]> {
  return loadServiceCatalogView(force).then((v) => v.services);
}

/** 로컬 사용자 x402 서비스를 추가하고 캐시 무효화 및 다중 창 동기화를 알린다. */
export async function addCustomService(input: CustomServiceInput): Promise<ServiceEntry> {
  const created = await invoke<ServiceEntry>("add_custom_service", { input });
  invalidateCatalogCache();
  notifySync();
  return created;
}

/** 로컬 사용자 x402 서비스를 제거하고 캐시 무효화 및 다중 창 동기화를 알린다. */
export async function removeCustomService(id: string): Promise<boolean> {
  const removed = await invoke<boolean>("remove_custom_service", { id });
  invalidateCatalogCache();
  notifySync();
  return removed;
}

/** 판매자 입력(origin 또는 주소) 비교용 정규화 — 대소문자·끝 `/`·기본 포트(`:443`/`:80`)를 맞춘다. */
export function normalizeSellerOrigin(raw: string): string {
  const s = raw.trim();
  if (!s) return "";
  try {
    const u = new URL(s);
    if ((u.protocol !== "http:" && u.protocol !== "https:") || u.username || u.password) {
      return s.toLowerCase();
    }
    if (u.search || u.hash || (u.pathname !== "" && u.pathname !== "/")) {
      return s.toLowerCase();
    }
    const host = u.hostname.replace(/\.+$/, "").toLowerCase();
    if (!host) return s.toLowerCase();
    const isDefaultPort =
      (u.protocol === "http:" && u.port === "80") ||
      (u.protocol === "https:" && u.port === "443");
    const port = u.port && !isDefaultPort ? `:${u.port}` : "";
    return `${u.protocol}//${host}${port}`;
  } catch {
    return s.toLowerCase();
  }
}

export function splitSellerLines(raw: string): string[] {
  return raw
    .split(/[\s,]+/)
    .map((x) => x.trim())
    .filter(Boolean);
}

/** 허용 판매자 textarea 문자열에서 지정 origin을 추가하거나 제거한다. */
export function toggleSellerOrigin(
  currentText: string,
  origin: string,
  maxSellers: number,
): string {
  const items = splitSellerLines(currentText);
  const target = normalizeSellerOrigin(origin);
  if (items.some((item) => normalizeSellerOrigin(item) === target)) {
    return items.filter((item) => normalizeSellerOrigin(item) !== target).join("\n");
  }
  if (items.length >= maxSellers) return currentText;
  return [...items, origin].join("\n");
}

function commonOriginLabel(names: string[]): string {
  if (names.length === 1) return names[0];
  const wordLists = names.map((n) => n.trim().split(/\s+/));
  const shared: string[] = [];
  for (let i = 0; i < wordLists[0].length; i++) {
    const word = wordLists[0][i];
    if (wordLists.every((list) => list[i] === word)) shared.push(word);
    else break;
  }
  return shared.length > 0 ? shared.join(" ") : names[0];
}

/** 현재 체인에 속한 내장 검증 카탈로그 항목에서 고유 origin 목록을 순서대로 추출한다. */
export function uniqueCatalogOrigins(entries: ServiceEntry[], chainId: number): CatalogOrigin[] {
  const groups = new Map<string, { origin: string; names: string[] }>();
  for (const entry of entries) {
    if (entry.custom || entry.chain_id !== chainId) continue;
    const key = normalizeSellerOrigin(entry.origin);
    const existing = groups.get(key);
    if (existing) {
      if (!existing.names.includes(entry.name)) existing.names.push(entry.name);
    } else {
      groups.set(key, { origin: entry.origin, names: [entry.name] });
    }
  }
  return Array.from(groups.values()).map(({ origin, names }) => ({
    origin,
    label: commonOriginLabel(names),
  }));
}

/** 지정 체인 기준 첫 결제 예시 프롬프트를 카탈로그 항목에서 조립한다(로딩 전·실패 시 정적 폴백). */
export function firstPaymentExample(
  chainId: number,
  entries: ServiceEntry[] = [],
): FirstPaymentExample {
  if (chainId === BASE_SEPOLIA.id) {
    const item = entries.find((e) => e.id === FALLBACK_TESTNET.id);
    const serviceName = item?.name ?? FALLBACK_TESTNET.name;
    const approxUsdc = item?.approx_usdc ?? FALLBACK_TESTNET.approxUsdc;
    const url = item?.url ?? FALLBACK_TESTNET.url;
    return {
      chainId: BASE_SEPOLIA.id,
      testnet: true,
      serviceName,
      approxUsdc,
      prompt: t(
        `Kura로 ${serviceName}(${url})에서 서울 현재 날씨를 가져와 줘.`,
        `Use Kura to fetch Seoul's current weather from ${serviceName} (${url}).`,
      ),
    };
  }
  const item = entries.find((e) => e.id === FALLBACK_MAINNET.id);
  const serviceName = item?.name ?? FALLBACK_MAINNET.name;
  const approxUsdc = item?.approx_usdc ?? FALLBACK_MAINNET.approxUsdc;
  const url = item?.url ?? FALLBACK_MAINNET.url;
  return {
    chainId: BASE_MAINNET.id,
    testnet: false,
    serviceName,
    approxUsdc,
    prompt: t(
      `Kura로 ${serviceName}(${url})에서 최근 Base x402 소식 3건을 찾아 요약해 줘.`,
      `Use Kura to search ${serviceName} (${url}) for 3 recent Base x402 updates and summarize them.`,
    ),
  };
}
