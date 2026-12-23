// 검증된 x402 예시 서비스 정적 카탈로그 클라이언트 유틸(Tauri 오프라인 커맨드 캐시 · origin 정규화 · 첫 결제 예시).

import { invoke } from "@tauri-apps/api/core";
import { BASE_MAINNET, BASE_SEPOLIA } from "./chain";
import { t } from "./i18n";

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
}

export interface CatalogOrigin {
  origin: string;
  label: string;
  host: string;
}

export interface FirstPaymentExample {
  chainId: number;
  testnet: boolean;
  serviceName: string;
  approxUsdc: string;
  prompt: string;
}

let cachedCatalog: Promise<ServiceEntry[]> | null = null;

/** 백엔드 정적 카탈로그를 1회 조회해 캐시한다(오프라인 데이터, 외부 네트워크 요청 없음). */
export function loadServiceCatalog(): Promise<ServiceEntry[]> {
  if (!cachedCatalog) {
    cachedCatalog = invoke<ServiceEntry[]>("get_service_catalog").catch(() => {
      cachedCatalog = null;
      return [];
    });
  }
  return cachedCatalog;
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

function originHost(origin: string): string {
  const idx = origin.indexOf("://");
  return idx >= 0 ? origin.slice(idx + 3) : origin;
}

/** 현재 체인에 속한 카탈로그 항목에서 고유 origin 목록을 순서대로 추출한다. */
export function uniqueCatalogOrigins(entries: ServiceEntry[], chainId: number): CatalogOrigin[] {
  const groups = new Map<string, { origin: string; names: string[] }>();
  for (const entry of entries) {
    if (entry.chain_id !== chainId) continue;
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
    host: originHost(origin),
  }));
}

/** 지정 체인 기준 첫 결제 예시 프롬프트를 생성한다(메인넷: Exa Search / 테스트넷: WeatherXM Testnet). */
export function firstPaymentExample(chainId: number): FirstPaymentExample {
  if (chainId === BASE_SEPOLIA.id) {
    return {
      chainId: BASE_SEPOLIA.id,
      testnet: true,
      serviceName: "WeatherXM Testnet",
      approxUsdc: "0.005",
      prompt: t(
        "Kura로 WeatherXM 테스트넷(https://agent-testnet.weatherxm.com/api/current?lat=37.5665&lon=126.9780)에서 서울 현재 날씨를 가져와 줘.",
        "Use Kura to fetch Seoul's current weather from WeatherXM Testnet (https://agent-testnet.weatherxm.com/api/current?lat=37.5665&lon=126.9780).",
      ),
    };
  }
  return {
    chainId: BASE_MAINNET.id,
    testnet: false,
    serviceName: "Exa Search",
    approxUsdc: "0.007",
    prompt: t(
      "Kura로 Exa Search(https://api.exa.ai/search)에서 최근 Base x402 소식 3건을 찾아 요약해 줘.",
      "Use Kura to search Exa (https://api.exa.ai/search) for 3 recent Base x402 updates and summarize them.",
    ),
  };
}
