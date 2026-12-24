// URL origin 정규화·IDN/Punycode(`xn--`) 판별·와일드카드 검사 유틸(화면 표시 및 1차 검증용).
// 최종 보안 차단은 항상 백엔드(`packages/kura-shared` · `src-tauri`)가 수행한다.

export type ResourceOriginInfo = {
  /** 정규화 origin(`scheme://host[:port]`, 호스트는 Punycode ASCII). */
  origin: string;
  /** 정규화 호스트(포트 제외, Punycode ASCII). */
  host: string;
  /** 레이블에 `xn--` Punycode가 있거나 원문 호스트에 비-ASCII 문자가 포함됐는지. */
  isIdn: boolean;
};

/** 호스트 문자열이 IDN(비-ASCII) 또는 Punycode(`xn--`) 레이블을 포함하는지 판별한다. */
export function isIdnHost(host: string): boolean {
  const clean = host.trim().replace(/^\[|\]$/g, "").replace(/\.+$/, "");
  if (!clean) return false;
  if (/[^\x00-\x7f]/.test(clean)) return true;
  return clean.split(".").some((label) => label.toLowerCase().startsWith("xn--"));
}

/** 원문 URL의 authority 조각(인증정보 포함 여부 검사용)을 추출한다. */
function extractAuthority(raw: string): string {
  const sep = raw.indexOf("://");
  if (sep < 1) return "";
  return raw.slice(sep + 3).split(/[/?#\\]/, 1)[0] ?? "";
}

/** authority에서 포트를 제외한 호스트 조각을 추출한다. */
function hostOfAuthority(authority: string): string {
  if (authority.startsWith("[")) {
    const end = authority.indexOf("]");
    return end >= 0 ? authority.slice(0, end + 1) : authority;
  }
  const colon = authority.lastIndexOf(":");
  return colon >= 0 ? authority.slice(0, colon) : authority;
}

/** x402 리소스 URL에서 정규화 origin과 IDN/Punycode 정보를 추출한다. 유효하지 않으면 null. */
export function inspectResourceOrigin(raw: string | undefined): ResourceOriginInfo | null {
  if (!raw || !raw.trim()) return null;
  const trimmed = raw.trim();
  const authority = extractAuthority(trimmed);
  if (!authority || authority.includes("@")) return null;
  const rawHost = hostOfAuthority(authority);
  if (rawHost.includes("*")) return null;
  try {
    const u = new URL(trimmed);
    if ((u.protocol !== "http:" && u.protocol !== "https:") || u.username || u.password) {
      return null;
    }
    const host = u.hostname.replace(/\.+$/, "").toLowerCase();
    if (!host || host.includes("*")) return null;
    const isDefaultPort =
      (u.protocol === "http:" && u.port === "80") ||
      (u.protocol === "https:" && u.port === "443");
    const port = u.port && !isDefaultPort ? `:${u.port}` : "";
    const origin = `${u.protocol}//${host}${port}`;
    const isIdn = isIdnHost(host) || isIdnHost(rawHost);
    return { origin, host, isIdn };
  } catch {
    return null;
  }
}

/** 판매자 항목 문자열에 와일드카드(`*`)가 포함됐는지 검사한다. */
export function hasWildcardSeller(items: string[]): boolean {
  return items.some((s) => s.includes("*"));
}
