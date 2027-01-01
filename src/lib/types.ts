// 백엔드(Tauri 커맨드)와 주고받는 공유 타입. Rust 구조체와 필드가 일치해야 한다.

export type WalletInfo = { address: string };

/** 계정 정보(HD 파생 인덱스 m/44'/60'/0'/0/n). label 이 비면 화면에서 「계정 N」으로 표시한다. */
export type Account = { index: number; address: string; label: string };

export type WalletStatus = {
  state: "encrypted" | "legacy" | "none";
  /** 활성 계정의 주소. 잔액·받기·보내기·내역의 기준. */
  address: string | null;
  backed_up: boolean;
  accounts: Account[];
  active: number;
  accounts_verified?: boolean;
  migration_pending?: boolean;
};

/** 홈에 더한 ERC-20 토큰 잔액. 이 토큰만 읽지 못했으면 balance 가 null 이다. */
export type TokenBalance = { address: string; symbol: string; decimals: number; balance: string | null };
export type Balances = { eth: string; usdc: string; tokens: TokenBalance[] };

export type ChainLimits = {
  single_usdc: string;
  daily_usdc: string;
  single_eth: string;
  daily_eth: string;
  /** 자율 결제 건당 한도(USDC). "0"이면 비활성. */
  auto_approve_usdc: string;
  /** 자율 결제 하루 한도(USDC). "0"이면 비활성. */
  auto_daily_usdc: string;
};

export type Settings = {
  readonly wallet_owner?: string;
  single_usdc: string;
  daily_usdc: string;
  single_eth: string;
  daily_eth: string;
  /** 자율 결제 건당 한도(USDC). "0"이면 비활성. */
  auto_approve_usdc: string;
  /** 자율 결제 하루 한도(USDC). "0"이면 비활성. */
  auto_daily_usdc: string;
  /** 체인별 한도(키는 체인 ID 문자열, 예: "8453" / "84532"). */
  limits_by_chain?: Record<string, ChainLimits>;
  /** 세션 자동 잠금 유휴 시간(분). "0"이면 유휴 잠금 안 함. */
  auto_lock_mins: string;
  /** 커스텀 RPC URL. 빈 값이면 공식 RPC 사용. */
  rpc_url: string;
  lock_on_blur: boolean;
  notify_auto: boolean;
  notify_hide_amount: boolean;
  auto_trusted_only: boolean;
  /** 활성 체인 ID(8453=Base 메인넷, 84532=Base Sepolia). */
  chain_id: number;
  /** ERC-8004 온체인 신원 대조 활성화 여부(기본 켜짐). */
  agent_lookup: boolean;
  /** 시작 시 업데이트 확인 여부(읽기 전용; 변경은 set_auto_check_update 사용). */
  auto_check_update: boolean;
  /** 보조 통화 코드(읽기 전용; 변경은 set_fiat 사용). 없으면 꺼짐. */
  readonly fiat?: string;
};

export type UpdateInfo = {
  version: string;
  current_version: string;
  notes: string | null;
  date: string | null;
};

/** `update://progress` 이벤트 페이로드. total 을 모르면 null. */
export type UpdateProgress = {
  downloaded: number;
  total: number | null;
};

export type SessionStatus = {
  unlocked: boolean;
  verification_required?: boolean;
  daily_limit_required?: boolean;
  remaining_secs: number;
  auto_limit: string;
  auto_daily_limit: string;
  auto_spent_today: string;
};

export type SpendView = { usdc: string; eth: string; auto_usdc: string };

/** x402 허용 판매자 결합 쌍(정규화 origin + 소문자 수취 주소). */
export type TrustedSeller = { origin: string; pay_to: string };

/** 체인 ID를 함께 각인한 신뢰 목록 스냅샷(다른 창 네트워크 전환 뒤 오철회 방지). */
export type TrustedAddrs = { chain_id: number; addrs: string[]; sellers: TrustedSeller[] };

/** 거래 내역 항목(상태·`detail` 계약의 정본은 `packages/kura-shared`의 `HistoryEntry` 참조). */
export type HistoryEntry = {
  id?: string;
  ts: number;
  token: string;
  /** 등록 토큰의 계약 주소(USDC·ETH 는 없음). */
  token_address?: string;
  /** 보낸 계정 주소(소유자 식별·금고 수령 방향 판별). */
  from?: string;
  to: string;
  amount: string;
  /** settled는 판매자 성공 보고 또는 온체인 인가 사용, canceled는 온체인 인가 취소를 뜻한다. */
  status:
    | "sent" | "received" | "unknown" | "reverted" | "blocked" | "failed"
    | "signed" | "settled" | "settle_failed" | "expired" | "canceled";
  /** signed·settled·settle_failed·expired·canceled는 인가 nonce, blocked·failed는 사유, 나머지는 거래 해시다. */
  detail: string;
  /** 온체인에서 결과를 확인했을 때만 true다. 판매자 보고만 받은 settled는 미확인 상태다. */
  checked?: boolean;
  /** 확인 전에는 판매자가 보고한 정산 해시다. 해시를 모르면 비워 둔다. */
  settle_tx?: string;
  /** x402 결제 대상의 정규화된 판매자 origin(`scheme://host[:port]`). */
  origin?: string;
  /** 요청에 서명한 등록 에이전트 id. */
  agent?: string;
  project?: string;
  /** 이 결제를 덮은 AI 예산 판 id. */
  mandate?: string;
  /** 에이전트 키로 서명된 조달 영수증. */
  receipt?: SignedNote | null;
  /** 세션 자율 승인으로 예약한 결제 여부. */
  auto?: boolean;
  /** 온체인 금고 작업 종류(vault_create·vault_deposit·vault_pull·vault_policy·vault_pause·vault_unpause·vault_withdraw). */
  vault_action?: string;
  /** 온체인 금고 컨트랙트 주소. */
  vault_address?: string;
};

/** 서명된 문서(AI 예산·영수증). `message`는 서명 원문 JSON이다. */
export type SignedNote = { message: string; signer: string; sig: string };

/** 온체인 대조 결과(판정이 아닌 비교 사실). */
export type CheckResult = "match" | "differs" | "unset" | "unknown";

/** ERC-8004 온체인 대조 결과. 등록은 무허가이므로 사칭 방지를 위해 자기신고 이름과 안전 판정은 담지 않는다. */
export type AgentTrust = {
  agent_id: number;
  chain_id: number;
  registered: boolean;
  wallet: string;
  wallet_check: CheckResult;
  uri_domain: string;
  resource_domain: string;
  domain_check: CheckResult;
  /** 피드백 주소 수. null 은 조회 실패(0과 구분). */
  feedback_clients: number | null;
};

export type PaymentRequest = {
  id: string;
  token: string;
  to: string;
  amount: string;
  memo: string;
  created: number;
  /** "transfer" | "x402". 생략 시 transfer. */
  kind?: string;
  resource?: string;
  /** 요청 생성 시점 체인 ID(승인 시 활성 체인과 대조). */
  chain_id?: number;
  /** 요청 생성 시점 활성 계정(승인 시 현재 계정과 대조). */
  account?: number;
  from?: string;
  agent?: AgentTrust;
  result_protocol?: number;
  taint_checked?: boolean;
  tainted_from?: string | null;
  /** 에이전트가 붙인 프로젝트 이름. */
  project?: string;
  /** 요청 전체에 대한 에이전트 키 서명. */
  agent_sig?: { id: string; address: string; sig: string } | null;
  /** 무인 자동화 워커 요청(자율 승인 불가 시 승인 창 없이 즉시 거절). */
  headless_auto_only?: boolean;
};

export type PaymentResult = {
  id: string;
  status: "approved" | "rejected" | "failed" | "unknown";
  tx_hash: string;
  detail: string;
};

export type AgentStatus = { connected: boolean; client: string };

/** 로컬 파일 기반 AI 연결 감지 상태(실제 연결 여부는 AgentStatus 기준). */
export type ConnectStatus = {
  cli_path: string | null;
  cli_registered: boolean;
  /** 다른 경로로 등록된 kura 항목 존재 여부. */
  cli_registered_other: boolean;
  /** 등록·안내용 kura-mcp 경로(임시 위치 실행 시 설치본 기준). */
  mcp_path: string | null;
  /** App Translocation·DMG 등 임시 위치 실행 여부. */
  temp_location: boolean;
  app_version: string;
  /** 임시 위치 실행 시 설치본 버전이 현재 앱과 다르면 해당 버전, 아니면 null. */
  installed_version_mismatch: string | null;
  ag_installed: boolean;
  ag_config_path: string | null;
  ag_registered: boolean;
  ag_registered_other: boolean;
  ag_keyed: boolean;
  /** Claude Code 등록에 에이전트 키 환경변수가 실려 있는지. */
  cli_keyed: boolean;
  codex_path: string | null;
  codex_registered: boolean;
  codex_registered_other: boolean;
  codex_keyed: boolean;
};

export type ConnectError = {
  message: string;
  /** 수동 재등록 실패 시 기존 등록 복구용 명령(기존 항목이 있었을 때만 제공). */
  restore_command: string | null;
};

export type SealState =
  | "uninitialized" | "unverified" | "ok" | "changed" | "missing"
  | "invalid" | "unreadable" | "rollback" | "unanchored" | "write_failed";
export type SealItem = {
  field: string;
  chain_id: number | null;
  before: string | null;
  after: string | null;
};
export type SealCheck = {
  state: SealState;
  blocked: boolean;
  owner: string | null;
  digest: string | null;
  items: SealItem[];
  can_restore: boolean;
  can_accept: boolean;
  can_reset?: boolean;
  reset_chain_id?: number;
};

export type AddressSource = "account" | "vault" | "trusted" | "payment" | "send";
export type SimilarMatch = {
  address: string;
  source: AddressSource;
  label: string;
  prefix_match: number;
  suffix_match: number;
  diff_count: number;
};
export type SimilarCheck = {
  matches: SimilarMatch[];
  unreadable: boolean;
  review_id: string;
};
export type TaintReason = "body" | "redirect" | "partial" | "store";
export type UnverifiedField = "resource" | "history" | "trusted" | "corpus" | "owner" | "taint";
export type PaymentRisk =
  | { kind: "repeat"; secs: number }
  | { kind: "amount_changed"; secs: number; amount: string }
  | { kind: "rapid"; count: number; mins: number }
  | { kind: "pay_to_changed"; host: string; known: string[]; more: number }
  | { kind: "similar_address"; matches: SimilarMatch[] }
  | { kind: "tainted"; source: string; reason: TaintReason }
  | { kind: "unverified"; what: UnverifiedField };
export type RiskReport = {
  review_id: string;
  request_digest: string;
  risks: PaymentRisk[];
};

export type SimulationStatus = "ok" | "failed" | "mismatch" | "unavailable";
export type BalanceChange = {
  role: "sender" | "recipient" | "seller";
  /** "ETH" · "USDC" 또는 등록 토큰의 기호. */
  token: string;
  before: string;
  after: string;
  delta: string;
  decimals: number;
  estimated: boolean;
};
export type SimulationPreview = {
  status: SimulationStatus;
  evidence: "rpc_simulated" | "precheck";
  blockNumber: string;
  blockHash: string;
  blockTimestamp?: number;
  checkedAt: number;
  changes: BalanceChange[];
  gasEstimate?: string | null;
  estimatedFeeWei?: string | null;
  feeCeilingWei?: string | null;
  reviewId?: string | null;
  errorCode?: string | null;
  detail?: string | null;
};
