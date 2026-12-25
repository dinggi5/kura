// x402 서비스 카탈로그 분류·예시 프롬프트 및 로컬 거래 판매자 집계 순수 유틸리티.

import { normalizeSellerOrigin, type ServiceEntry } from "./catalog";
import { BASE_SEPOLIA } from "./chain";
import { fmtExact, formatBaseUnits, parseBaseUnits } from "./format";
import { t } from "./i18n";
import type { HistoryEntry, TrustedAddrs } from "./types";

export type ServiceGroupId = "all" | "web" | "ai" | "data" | "test";

export const SERVICE_GROUPS: { id: ServiceGroupId; label: () => string; categories: readonly string[] }[] = [
  { id: "all", label: () => t("전체", "All"), categories: [] },
  { id: "web", label: () => t("검색·웹", "Search & web"), categories: ["search", "crawl"] },
  { id: "ai", label: () => t("AI·이미지", "AI & image"), categories: ["llm", "image"] },
  { id: "data", label: () => t("데이터·저장", "Data & storage"), categories: ["data", "storage"] },
  { id: "test", label: () => t("테스트넷", "Testnet"), categories: ["test"] },
];

export const USER_SERVICE_CATEGORIES = ["search", "crawl", "llm", "image", "storage", "data"] as const;
export type UserServiceCategory = (typeof USER_SERVICE_CATEGORIES)[number];

export function matchesServiceGroup(entry: ServiceEntry, group: ServiceGroupId): boolean {
  if (group === "all") return true;
  if (group === "test") return entry.category === "test" || entry.chain_id === BASE_SEPOLIA.id;
  const g = SERVICE_GROUPS.find((x) => x.id === group);
  return Boolean(g?.categories.includes(entry.category));
}

export function categoryLabel(category: string): string {
  switch (category) {
    case "search":
      return t("검색", "Search");
    case "crawl":
      return t("웹 추출", "Web extract");
    case "llm":
      return "LLM";
    case "image":
      return t("이미지 생성", "Image");
    case "storage":
      return t("저장소", "Storage");
    case "data":
      return t("실시간 데이터", "Live data");
    case "test":
      return t("테스트넷", "Testnet");
    default:
      return category;
  }
}

/** AI 대화창에 그대로 붙여넣어 바로 실행할 수 있는 서비스별 예시 프롬프트를 생성한다. */
export function servicePrompt(entry: ServiceEntry): string {
  switch (entry.id) {
    case "exa-search":
      return t(
        `Kura로 ${entry.name}(${entry.url})에서 최근 Base x402 소식 3건을 찾아 요약해 줘.`,
        `Use Kura to search ${entry.name} (${entry.url}) for 3 recent Base x402 updates and summarize them.`,
      );
    case "exa-contents":
      return t(
        `Kura로 ${entry.name}(${entry.url})를 호출해 https://www.x402.org 본문을 추출해 줘.`,
        `Use Kura to extract the page text of https://www.x402.org via ${entry.name} (${entry.url}).`,
      );
    case "blockrun-chat":
      return t(
        `Kura로 ${entry.name}(${entry.url})에 x402 프로토콜을 한 문장으로 요약해 달라고 요청해 줘.`,
        `Use Kura to ask ${entry.name} (${entry.url}) to explain x402 in one sentence.`,
      );
    case "aispace-image":
      return t(
        `Kura로 ${entry.name}(${entry.url})에서 돌 책상 위 미니멀 세라믹 화병 이미지를 생성해 줘.`,
        `Use Kura to generate a minimal ceramic vase on a stone desk with ${entry.name} (${entry.url}).`,
      );
    case "pinata-ipfs":
      return t(
        `Kura로 ${entry.name}(${entry.url})에서 1KB 공개 IPFS 업로드 URL을 발급받아 줘.`,
        `Use Kura to request a 1KB public IPFS upload URL from ${entry.name} (${entry.url}).`,
      );
    case "weatherxm-current":
    case "weatherxm-testnet":
      return t(
        `Kura로 ${entry.name}(${entry.url})에서 서울 현재 날씨를 가져와 줘.`,
        `Use Kura to fetch Seoul's current weather from ${entry.name} (${entry.url}).`,
      );
    default:
      return t(
        `Kura로 ${entry.name}(${entry.url})를 호출해 결과를 요약해 줘.`,
        `Use Kura to call ${entry.name} (${entry.url}) and summarize the result.`,
      );
  }
}

export type SellerSummary = {
  /** 정규화 origin(x402) 또는 소문자 EVM 주소(직접 송금). */
  key: string;
  origin: string;
  host: string;
  payTos: string[];
  /** 실제 진행·결제 시도 건수(차단·실패·만료·취소·되돌려짐 제외). */
  count: number;
  /** 확정·송금된 USDC 합계(1e-6). */
  paidUsdc: bigint;
  /** 송금된 ETH 합계(1e-18). */
  paidEth: bigint;
  last: number;
  entries: HistoryEntry[];
};

const ACTIVE_SELLER_STATUSES = new Set(["sent", "signed", "settled", "unknown", "settle_failed"]);
const PAID_STATUSES = new Set(["sent", "settled"]);

function hostOfOrigin(origin: string): string {
  try {
    return new URL(origin).host;
  } catch {
    return origin;
  }
}

function sellerKeyOf(entry: HistoryEntry): { key: string; origin: string; host: string } | null {
  if (entry.status === "received") return null;
  const rawOrigin = (entry.origin ?? "").trim();
  if (rawOrigin) {
    const norm = normalizeSellerOrigin(rawOrigin);
    if (norm) return { key: norm, origin: norm, host: hostOfOrigin(norm) };
  }
  const to = entry.to.trim().toLowerCase();
  if (to) return { key: to, origin: "", host: "" };
  return null;
}

/** 로컬 거래 내역에서 실제 결제 기록이 있는 거래 판매자 목록을 집계한다. */
export function sellersOf(entries: HistoryEntry[]): SellerSummary[] {
  const activeKeys = new Set<string>();
  for (const e of entries) {
    if (!ACTIVE_SELLER_STATUSES.has(e.status)) continue;
    const id = sellerKeyOf(e);
    if (id) activeKeys.add(id.key);
  }

  const map = new Map<string, SellerSummary>();
  for (const e of entries) {
    const id = sellerKeyOf(e);
    if (!id || !activeKeys.has(id.key)) continue;
    const cur = map.get(id.key) ?? {
      key: id.key,
      origin: id.origin,
      host: id.host,
      payTos: [],
      count: 0,
      paidUsdc: 0n,
      paidEth: 0n,
      last: 0,
      entries: [],
    };
    cur.entries.push(e);
    const to = e.to.trim().toLowerCase();
    if (to && !cur.payTos.includes(to)) cur.payTos.push(to);
    if (ACTIVE_SELLER_STATUSES.has(e.status)) {
      cur.count += 1;
      cur.last = Math.max(cur.last, e.ts);
    }
    if (PAID_STATUSES.has(e.status)) {
      if (e.token === "USDC") {
        cur.paidUsdc += parseBaseUnits(e.amount, 6) ?? 0n;
      } else if (e.token === "ETH") {
        cur.paidEth += parseBaseUnits(e.amount, 18) ?? 0n;
      }
    }
    map.set(id.key, cur);
  }

  const list = [...map.values()];
  for (const s of list) {
    s.entries.sort((a, b) => b.ts - a.ts);
  }
  return list.sort((a, b) => b.last - a.last);
}

/** 누적 금액 요약 문자열(USDC 우선, ETH 병기). */
export function fmtSellerPaid(seller: SellerSummary): string {
  const parts: string[] = [];
  if (seller.paidUsdc > 0n || seller.paidEth === 0n) {
    parts.push(`${fmtExact(formatBaseUnits(seller.paidUsdc, 6))} USDC`);
  }
  if (seller.paidEth > 0n) {
    parts.push(`${fmtExact(formatBaseUnits(seller.paidEth, 18))} ETH`);
  }
  return parts.join(" · ");
}

/** 현재 체인의 신뢰 목록에서 이 판매자에 자율 결제가 허용된 수취 주소 목록을 찾는다. */
export function allowedPayTosFor(
  seller: SellerSummary,
  trusted: TrustedAddrs | null,
  chainId: number,
): string[] {
  if (!trusted || trusted.chain_id !== chainId) return [];
  if (seller.origin) {
    const allowedPairs = new Set(
      trusted.sellers
        .filter((s) => normalizeSellerOrigin(s.origin) === seller.origin)
        .map((s) => s.pay_to.toLowerCase()),
    );
    return seller.payTos.filter((addr) => allowedPairs.has(addr));
  }
  const trustedSet = new Set(trusted.addrs.map((a) => a.toLowerCase()));
  return seller.payTos.filter((addr) => trustedSet.has(addr));
}

/** 카탈로그 서비스의 origin이 현재 체인 허용 판매자 목록에 등록돼 있는지 확인한다. */
export function isCatalogOriginAllowed(
  origin: string,
  trusted: TrustedAddrs | null,
  chainId: number,
): boolean {
  if (!trusted || trusted.chain_id !== chainId) return false;
  const target = normalizeSellerOrigin(origin);
  return trusted.sellers.some((s) => normalizeSellerOrigin(s.origin) === target);
}
