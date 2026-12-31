// AI 연결·에이전트 키·AI 예산·프로젝트 예산·응답 캐시 절약 기록 타입. Rust 구조체와 필드가 일치해야 한다.

/** 기본 UI에 노출하는 주요 에이전트 3종(알파벳순). */
export const PRIMARY_AGENT_IDS = [
  "antigravity",
  "claude-code",
  "codex",
] as const;
export type PrimaryAgentId = (typeof PRIMARY_AGENT_IDS)[number];

/** 이전 버전(v0.9.1 이하) 등록 키 회수 전용 레거시 공식 ID(신규 화면 비노출). */
export const LEGACY_AGENT_IDS = ["claude-desktop", "cursor"] as const;
export type LegacyAgentId = (typeof LEGACY_AGENT_IDS)[number];

/** 내부 격리 자동화 워커 공식 ID(AI 연결 목록·레거시 정리 대상에서 제외). */
export const INTERNAL_AGENT_IDS = ["kura-worker"] as const;
export type InternalAgentId = (typeof INTERNAL_AGENT_IDS)[number];

/** 백엔드·seal.json·위임장 검증기가 인식하는 공식 에이전트 6종. */
export const OFFICIAL_AGENT_IDS = [
  ...PRIMARY_AGENT_IDS,
  ...LEGACY_AGENT_IDS,
  ...INTERNAL_AGENT_IDS,
] as const;
export type OfficialAgentId = (typeof OFFICIAL_AGENT_IDS)[number];
/** 공식 6종 또는 사용자 지정 `custom-<slug>`. */
export type AgentId = string;
export const CUSTOM_AGENT_PREFIX = "custom-";
export const MAX_REGISTERED_AGENTS = 32;

/** USDC 금액은 모두 십진 문자열이다. */
export type MandateView = {
  id: string;
  /** 해지 이후 처음 발급된 판 id(사용액을 세는 단위). */
  stem: string;
  budget: string;
  /** "0"이면 하루 한도 없음. */
  daily: string;
  /** 에이전트별 자율 결제 건당 한도(USDC). "0"이면 자율 결제 비활성. */
  auto_per_tx: string;
  /** 정규화 origin 또는 소문자 주소. 비면 판매자 제한 없음. */
  sellers: string[];
  /** 0이면 기한 없음. */
  expires_at: number;
  issued_at: number;
  /** 등록 키가 바뀌어 더 이상 쓸 수 없는 판. */
  stale: boolean;
};

export type AgentView = {
  id: AgentId;
  /** 봉인된 등록부에 키 주소가 올라 있는지. */
  registered: boolean;
  address: string | null;
  /** 이 맥에 키 파일이 있는지. */
  key_file: boolean;
  /** MCP 하트비트가 최근에 들어왔는지. */
  alive: boolean;
  /** 실행 중인 MCP가 키를 읽었는지. */
  keyed: boolean;
  mandate: MandateView | null;
  /** 위임장을 확인하지 못해 이 AI의 결제를 막고 있으면 그 이유. */
  mandate_error: string | null;
};

export type AgentUsage = {
  agent: string;
  mandate_id: string;
  used: string;
  used_today: string;
  /** 나갔는지 모른 채 예산에 잡혀 있는 금액. 없으면 "0". */
  unresolved: string;
};

/** AI 사용액 장부 상태. clock = 기기 시계가 기록보다 이르다, damaged = 읽지 못했다, keychain = 키체인 확인 불가. */
export type SpendHealth = "ok" | "clock" | "damaged" | "keychain";

export type RequestVerdict = "keyless" | "registered" | "unregistered" | "bad";

export type RequestAgentView = {
  verdict: RequestVerdict;
  agent: string;
  project: string;
  project_open: boolean;
  project_left: string | null;
  mandate_left: string | null;
};

export type ProjectView = {
  project: string;
  agent: string;
  chain_id: number;
  /** 예산이 열린 계정(소문자 주소). */
  from: string;
  budget: string;
  spent: string;
  sellers: string[];
  opened_at: number;
  last_active: number;
};

export type SavingEntry = {
  ts: number;
  owner: string;
  from: string;
  url: string;
  origin: string;
  amount: string;
  pay_to?: string;
  project?: string;
  agent?: string;
};

export type SavingsSummary = {
  today: string;
  /** 보관 기간(7일) 안의 합계. */
  total: string;
  count: number;
  recent: SavingEntry[];
};
