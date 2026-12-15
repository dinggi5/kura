// 사용자 설정 — 한도·자율 결제·RPC·잠금 동작. ~/.jigap/settings.json 영속화.

use crate::i18n::ts;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::chain::{active_chain, chain_by_id, BASE_MAINNET, BASE_SEPOLIA};
use crate::limits::{parse_eth_nonneg, parse_usdc_nonneg};
use crate::policy::{self, SettingsFile};
use crate::store::{jigap_dir, write_json};

/// 한도 기본값 (사용자가 설정 화면에서 조정 가능). 권한 모델의 가드레일.
/// 신규 기본 체인이 메인넷이 되면서 이 값이 곧 **실돈 한도**다.
/// USDC 5/20 은 실돈으로도 "AI 소액 결제 가드레일"로 적정해 유지. ETH 는 가스·소액
/// 이체용인데 0.05/0.2 는 달러 환산이 USDC 축의 수십 배라 축을 맞춰 0.01/0.05 로 내림.
const DEFAULT_SINGLE_ETH: &str = "0.01";
const DEFAULT_DAILY_ETH: &str = "0.05";
const DEFAULT_SINGLE_USDC: &str = "5";
const DEFAULT_DAILY_USDC: &str = "20";
/// 0.2.0 이전의 ETH 기본 한도 — 기존 사용자를 대신하는 `conservative()` 가 쓴다.
/// 설정 파일이 없던 시절의 지갑이 그때 실제로 적용받던 값이라, 새 기본(0.01/0.05)을
/// 못박으면 되던 송금이 말없이 막힌다(릴리스 노트의
/// "기존 한도 안 건드림" 약속과도 어긋난다).
const LEGACY_SINGLE_ETH: &str = "0.05";
const LEGACY_DAILY_ETH: &str = "0.2";

/// 자율 결제 기본값. 자율 한도 0 = 자율 결제 꺼짐 = 항상 사람 비번 승인(=기존 동작).
/// 보호자가 설정에서 켜야만 작동한다 → 디폴트는 보안 우선.
const DEFAULT_AUTO_APPROVE_USDC: &str = "0";
/// 세션 자동 잠금까지 유휴 시간(분). 0 = 유휴 잠금 안 함(앱 종료·긴급 잠금 시엔 항상 잠김).
const DEFAULT_AUTO_LOCK_MINS: &str = "30";

/// **옛 설정 파일**(chain_id 필드가 없던 예전)의 serde 기본값 — 테스트넷.
///
/// 신규 기본이 메인넷으로 바뀌었지만, 이건 "새 사용자"의 기본이지
/// "필드가 없는 옛 파일"의 해석이 아니다. 옛 파일의 주인은 테스트넷 시절 사용자라,
/// 여기를 메인넷으로 바꾸면 앱 업데이트 한 번에 조용히 실돈 체인으로 옮겨진다.
/// 신규 기본(파일 자체가 없음)은 `Settings::default()` 가 맡는다.
///
/// 읽기 경로(`read_settings`)는 이 값을 쓰지 않는다 — 체인은 늘 `policy::chain_id_for` 가 정한다
/// (같은 답: 필드 없음 → 테스트넷). 이 기본값이 실제로 쓰이는 곳은 **다시 저장할 목적**으로 파일을
/// 그대로 읽는 `read_settings_for_update` 다(옛 파일을 저장해도 테스트넷이 명시적으로 박히게).
fn default_chain_id() -> u64 {
    policy::BASE_SEPOLIA_ID
}

/// 사용자 조정 가능한 한도 설정 (십진수 문자열). 권한 모델의 가드레일.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Settings {
    pub(crate) single_usdc: String,
    pub(crate) daily_usdc: String,
    pub(crate) single_eth: String,
    pub(crate) daily_eth: String,
    /// 자율 결제 한도 (USDC, 십진수). 이 금액 이하의 AI 결제 요청은 세션이 잠금 해제돼 있으면
    /// 비번 없이 자동 승인된다. "0"이면 자율 결제 꺼짐(항상 사람 비번). 옛 설정 파일엔 없어서 기본 "0".
    #[serde(default = "default_auto_approve_usdc")]
    pub(crate) auto_approve_usdc: String,
    /// 세션 자동 잠금 유휴 시간(분). "0"이면 유휴 잠금 안 함. 옛 파일 호환 위해 기본값 지정.
    #[serde(default = "default_auto_lock_mins")]
    pub(crate) auto_lock_mins: String,
    /// 잔액 조회·송금에 쓸 RPC 엔드포인트. 사용자가 프라이버시·속도 이유로 바꿀 수 있다.
    /// **빈 값 = "활성 체인의 공식 RPC를 따라간다"** (effective_rpc 가 active_chain().default_rpc 로 해석).
    /// 읽기는 chain_id 처럼 `policy::rpc_url_for` 가 정본이다 — read_settings 가 어느 갈래든
    /// 이 필드를 그 답으로 덮는다(MCP 와 같은 함수).
    /// 기본을 구체 URL 로 박아 저장하면 active_chain() 을 메인넷으로 바꿔도 옛 RPC 에 고정되는
    /// 함정이 생긴다 → 기본은 빈 값으로 둬서 체인 전환을 자동으로 따라가게 한다.
    #[serde(default)]
    pub(crate) rpc_url: String,
    /// 자리비움 자동 잠금: 창이 포커스를 잃으면(다른 앱 전환·화면 잠금) 세션을 즉시 잠근다. 기본 꺼짐.
    #[serde(default)]
    pub(crate) lock_on_blur: bool,
    /// 자율 결제 알림: 비번 없이 자동 승인된 결제를 OS 알림으로 사후 통지. 기본 켜짐
    /// (자율 = 보호자가 모르는 새 돈이 나가는 유일한 경로라, 끄는 쪽이 명시적 선택이어야 함).
    #[serde(default = "default_true")]
    pub(crate) notify_auto: bool,
    /// 자율 결제 알림에서 금액 숨기기 (프라이버시). macOS 알림은 잠금 화면에도
    /// 뜨고 화면 공유·녹화에도 잡힌다 — 켜면 제목이 금액 없이 "자율 결제"로만 나간다.
    /// 기본 꺼짐(기존 동작 보존 — 금액이 한눈에 보이는 쪽이 사후 인지엔 더 낫다).
    #[serde(default)]
    pub(crate) notify_hide_amount: bool,
    /// 자율 결제는 신뢰 주소(비번으로 승인한 적 있는 받는 주소)만. 기본 켜짐 —
    /// 끄면 한도 이하 금액이면 처음 보는 주소에도 비번 없이 나간다.
    #[serde(default = "default_true")]
    pub(crate) auto_trusted_only: bool,
    /// 활성 체인 ID — 테스트넷(84532) ↔ 메인넷(8453) 런타임 전환. chain::active_chain() 이 이 값을 읽는다.
    /// 옛 설정엔 없어서 기본 = 테스트넷(실돈 안전). 체인별로 사용액·내역·신뢰목록 파일이 분리된다.
    #[serde(default = "default_chain_id")]
    pub(crate) chain_id: u64,
    /// ERC-8004 에이전트 신원 조회. AI 가 상대의 에이전트 번호를 함께 주면, 승인 전에
    /// 온체인 레지스트리를 읽어 **받는 주소·리소스 도메인이 온체인 기재와 같은지 대조**해 승인
    /// 창에 사실 한 줄을 붙인다. 조회는 **읽기 전용·온체인 한정**이다 — 에이전트의 웹 문서를
    /// 가져오지 않는다(이 앱은 바깥에 말을 걸지 않는다).
    ///
    /// **기본 켜짐** — auto_check_update(기본 꺼짐)와 갈리는 이유: 저건 깃허브라는 **새 상대**에게
    /// 말을 거는 일이고, 이건 이미 잔액·결제로 계속 말하고 있는 **그 RPC** 에 읽기를 한 번 더
    /// 얹는 일이다. 새로 생기는 상대가 없으므로, 판단 재료를 주는 쪽을 기본으로 둔다.
    /// 읽기는 `policy::agent_lookup_for` 가 정본 — MCP `erc8004::lookup_enabled` 와 같은 함수.
    #[serde(default = "default_true")]
    pub(crate) agent_lookup: bool,

    // ── 아래 둘은 **앱이 관리하는 필드**다. 설정 화면 폼에서 오는 값이 아니라서
    //    set_settings 가 클라이언트가 보낸 값을 무시하고 디스크 값을 지킨다(preserve_managed).
    //    프론트 Settings 타입엔 이 둘이 없으므로, 안 지키면 "저장하고 닫기" 한 번에 기본값으로 덮인다.
    /// 로그인 시 자동 시작 **희망값**.
    ///
    /// OS 로그인 아이템(LaunchAgent)만 보면 "사용자가 껐다"와 "패키지 관리자가 지웠다"를 구별할
    /// 수 없다. 캐스크의 `uninstall launchctl:` 은 `brew upgrade`·`brew reinstall` 때도 돌아서
    /// plist 를 내린다 → 업데이트 한 번에 자동 시작이 조용히 꺼진다.
    /// 그래서 희망값을 여기 따로 적어 두고, 시작할 때 대조한다(autostart::reconcile).
    ///
    /// None = 아직 모름(이 필드가 없던 시절의 설정 파일) → 첫 실행에서 OS 상태를 그대로 채택한다.
    /// **기본을 false 로 두면 안 된다** — 자동 시작을 켜 둔 기존 사용자가 "꺼짐을 원했다"로
    /// 기록되고, 그 뒤 진짜로 꺼졌을 때 복구 대상에서 빠진다.
    #[serde(default)]
    pub(crate) autostart: Option<bool>,

    /// 시작할 때 업데이트가 있는지 확인. **신규 기본 꺼짐** —
    /// 확인은 깃허브에 HTTPS GET 한 번이고, 그쪽엔 IP 와 현재 버전이 남는다. 로컬 전용을
    /// 내세운 앱의 첫인상이 "말없이 바깥에 안 묻는다"여야 해서 기본을 껐다(켜는 게 선택).
    /// serde 기본은 켜짐 유지 — 이 필드가 없는 옛 파일의 주인은 지금까지 켜진 채 써 온
    /// 사용자라, 그 동작을 보존한다(신규 기본만 바꾼다). 신규는 `Settings::default()`.
    #[serde(default = "default_true")]
    pub(crate) auto_check_update: bool,

    /// 화면 언어. `None` = 아직 안 고름 → 시스템 언어를 따라간다(i18n::init).
    ///
    /// **기본을 "ko" 로 박지 않는다** — 그러면 영어 맥에서 첫 실행이 한국어로 열리고,
    /// 사용자가 언어를 고르지도 않았는데 "골랐다"로 기록돼 시스템 언어를 영영 안 따라간다.
    /// 폼에서 오는 값이 아니라 앱 관리 필드다(set_lang 이 따로 저장 — preserve_managed).
    #[serde(default)]
    pub(crate) lang: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_auto_approve_usdc() -> String {
    DEFAULT_AUTO_APPROVE_USDC.to_string()
}

fn default_auto_lock_mins() -> String {
    DEFAULT_AUTO_LOCK_MINS.to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            single_usdc: DEFAULT_SINGLE_USDC.into(),
            daily_usdc: DEFAULT_DAILY_USDC.into(),
            single_eth: DEFAULT_SINGLE_ETH.into(),
            daily_eth: DEFAULT_DAILY_ETH.into(),
            auto_approve_usdc: DEFAULT_AUTO_APPROVE_USDC.into(),
            auto_lock_mins: DEFAULT_AUTO_LOCK_MINS.into(),
            rpc_url: String::new(), // 빈 값 = 활성 체인 공식 RPC 따라감 (effective_rpc 가 해석)
            lock_on_blur: false,
            notify_auto: true,
            notify_hide_amount: false,
            auto_trusted_only: true,
            // 신규 기본 = 메인넷. 이 지갑의 용도가 "AI 가 실제 결제를
            // 하는 지갑"이라 첫 화면부터 진짜 지갑이어야 한다. 실돈 안전은 체인이 아니라
            // 한도(위 5/20)·자율 결제 기본 꺼짐·비번 승인 기본이 맡는다.
            // 옛 파일(필드 없음)은 default_chain_id(테스트넷)가, 깨진 파일과 "설정 파일만
            // 없는 기존 지갑"은 conservative()(테스트넷)가 따로 맡는다 — 여기는
            // **진짜 신규**(지갑도 설정도 없는 첫 실행)만.
            chain_id: BASE_MAINNET.chain_id,
            agent_lookup: true, // 켜짐 — 필드 doc 참고(새 상대 없음, 같은 RPC 읽기)
            autostart: None,    // 아직 모름 → 첫 실행에서 OS 상태를 채택
            auto_check_update: false, // 신규 기본 꺼짐 — 필드 doc 참고
            lang: None,         // 아직 안 고름 → 시스템 언어
        }
    }
}

impl Settings {
    /// 기존 사용자를 대신할 보수적 기본값 — 체인만 테스트넷.
    ///
    /// `Settings::default()` 가 메인넷이 되면서 "기본값으로 접는" 경로가 기존
    /// 테스트넷 사용자를 조용히 실돈 체인으로 옮길 수 있게 됐다. 그래서 기본값 폴백은
    /// 둘로 갈린다: **진짜 신규**(지갑도 설정도 없음)만 메인넷 default() 를 받고,
    /// 아래 두 경우는 이걸 받는다 —
    /// ① 설정 파일이 **있는데 못 읽는** 경우(깨짐·권한): 표시·동작용 폴백. 저장은
    ///    read_settings_for_update 가 막는다.
    /// ② 설정 파일은 없는데 **지갑 파일이 있는** 경우(예전 설치는 저장 버튼을
    ///    눌러야만 settings.json 이 생겼다): 테스트넷 시절 사용자다 — 이 경우는
    ///    reconcile 이 이 값을 저장해 테스트넷을 명시적으로 못박는다.
    /// 한도 넷을 「모름」으로 — 결제 쪽 `limits::parse_limit_*` 가 이 값을 보면 막는다.
    fn with_limits_unknown(mut self) -> Self {
        for slot in [
            &mut self.single_usdc,
            &mut self.daily_usdc,
            &mut self.single_eth,
            &mut self.daily_eth,
        ] {
            *slot = crate::limits::LIMIT_UNKNOWN.into();
        }
        self
    }

    fn conservative() -> Self {
        Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            // 한도도 그 시절 값 그대로 — 낮아진 새 기본은 진짜 신규만 받는다.
            single_eth: LEGACY_SINGLE_ETH.into(),
            daily_eth: LEGACY_DAILY_ETH.into(),
            ..Settings::default()
        }
    }
}

/// 지갑 파일이 이미 있는가 — settings.json 이 없거나 필드가 비었을 때 "진짜 신규 설치"와
/// "기존 사용자"를 가른다. 암호화본(wallet.enc)과 옛 평문(wallet.json) 둘 다 본다.
/// (언어 기본값도 같은 질문을 쓴다 — i18n::init)
pub(crate) fn wallet_exists() -> bool {
    jigap_dir()
        .map(|d| policy::wallet_exists_in(&d))
        .unwrap_or(false)
}

fn settings_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("settings.json"))
}

/// settings.json 을 세 갈래(없음/못 읽음/본문)로 읽는다. 홈을 못 정하면 「못 읽음」.
fn settings_file() -> SettingsFile {
    settings_path()
        .map(|p| SettingsFile::read(&p))
        .unwrap_or(SettingsFile::Unreadable)
}

/// 설정을 읽는다. 파일이 **없으면** 기본값(신규 = 메인넷), 있는데 **못 읽으면** 보수적
/// 기본값(테스트넷). 이 구분은 기본 체인이 메인넷이 된 순간 생긴 것 —
/// 판단만 떼어낸 `settings_for_read` 에 이유와 테스트가 있다.
pub(crate) fn read_settings() -> Settings {
    settings_for_read(&settings_file(), wallet_exists())
}

/// `read_settings` 의 판단만 떼어낸 순수 함수 (IO 없이 테스트하려고).
/// 없음 + 지갑 없음 = 진짜 신규 → 메인넷 기본. 없음 + 지갑 있음 = 설정 파일이 없던 시절의 기존
/// 사용자 → 테스트넷 보수. 못 읽음·해석 안 됨 → 보수적 기본값.
///
/// 🔴 **체인만은 어느 갈래든 `policy::chain_id_for` 가 정한다** — chain.rs 의 `selected_chain_id`
/// (돈이 나가는 쪽)가 같은 파일을 읽는 바로 그 함수다. 정상 파일이면 Settings 가 읽은 값과 같고
/// (같은 필드를 같은 규칙으로 읽는다), 다른 필드 하나가 깨져 Settings 로는 못 읽는 파일이면 chain_id
/// 만은 그대로 살린다. 실물 하네스에서 두 판정이 갈려 **화면은 「연습용 Base Sepolia」인데
/// 송금은 메인넷 실돈**이었던 것을 그때는 클로저로 이어 붙였고, 지금은 판정 자체를 하나로 합쳤다
/// — 갈릴 길이 코드에 없다.
fn settings_for_read(file: &SettingsFile, wallet_exists: bool) -> Settings {
    let mut s = match file {
        SettingsFile::Missing if !wallet_exists => Settings::default(),
        SettingsFile::Missing => Settings::conservative(),
        // 있는데 못 읽음 — 사용자가 정한 한도를 모른다. 보수 기본(20)으로 채우면 낮춰 둔 한도가 **올라간다**.
        SettingsFile::Unreadable => Settings::conservative().with_limits_unknown(),
        SettingsFile::Text(text) => {
            serde_json::from_str(text).unwrap_or_else(|_| salvage_limits(text))
        }
    };
    s.chain_id = policy::chain_id_for(file, || wallet_exists);
    // RPC 도 같다 — `effective_rpc`(잔액·송금이 붙는 쪽)와 MCP 가 같은 `policy::rpc_url_for`
    // 로 같은 파일을 읽는다. 한도 필드 하나가 깨진 파일에서 화면은 「공식」이라 그리는데 잔액은
    // 커스텀 RPC 에 붙거나(또는 그 반대) MCP 만 커스텀을 쓰는 상태를 없앤다(실측 하네스).
    s.rpc_url = policy::rpc_url_for(file);
    // ERC-8004 조회 스위치도 — MCP `lookup_enabled` 와 같은 함수. 돈은 안 움직이지만 설정 화면이
    // 「켜짐」을 그리는데 MCP 는 건너뛰는 갈림을 없앤다.
    s.agent_lookup = policy::agent_lookup_for(file);
    s
}

/// 통째로는 못 읽는 설정에서 **한도 넷만은 살린다**. 다른 필드 하나가 깨졌다고 보수 기본값으로
/// 가면 사용자가 1 USDC 로 낮춰 둔 일일 한도가 기본 20 으로 **올라가** 그만큼 더 나갈 수 있었다 — 체인·RPC 를 필드
/// 단위로 살리는 것과 같은 처방을 돈의 상한에도. JSON 자체가 깨져 아무것도 못 읽으면 보수 기본값 그대로다.
/// 자율 승인 한도는 살리지 않는다 — 보수 기본값이 「자율 꺼짐」이라 그쪽이 더 안전하다.
/// **못 살린 한도 칸은 「모름」(`LIMIT_UNKNOWN`)** 이다 — 예전엔 보수 기본 20 으로 채워, 1 로 낮춰 둔
/// 한도의 칸이 빠지거나(`null`·숫자) JSON 이 통째로 깨지면 한도가 **올라갔다**. 모르는 한도로는 결제하지 않는다
/// (`limits::parse_limit_*` 가 막고, 설정 화면에서 다시 저장하면 풀린다).
fn salvage_limits(text: &str) -> Settings {
    let mut s = Settings::conservative().with_limits_unknown();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return s;
    };
    for (key, slot) in [
        ("single_usdc", &mut s.single_usdc),
        ("daily_usdc", &mut s.daily_usdc),
        ("single_eth", &mut s.single_eth),
        ("daily_eth", &mut s.daily_eth),
    ] {
        if let Some(x) = v.get(key).and_then(|x| x.as_str()) {
            *slot = x.to_string();
        }
    }
    s
}

/// **덮어쓸 목적으로** 설정을 읽는다. 파일이 있는데 해석이 안 되면 `None`.
///
/// `read_settings` 는 어떤 실패든 기본값으로 삼킨다. 읽기만 할 땐 그게 맞다 — 설정을 못
/// 읽었다고 앱이 안 뜨면 더 손해다. 하지만 **읽은 값을 다시 저장하는 경로**에서는 그 관대함이
/// 그대로 데이터 유실이 된다: 해석 못 한 파일 위에 기본값을 쓰면 사용자의 한도·커스텀 RPC·
/// chain_id 가 한 번에 사라진다(메인넷 사용자가 조용히 테스트넷으로 돌아간다).
///
/// 예전엔 settings.json 을 쓰는 곳이 `set_settings`(사용자가 저장 버튼을 누를 때)
/// 하나뿐이라 이 문제가 없었다. autostart::reconcile 이 **시작할 때마다** 읽고 쓰게 되면서
/// 생긴 위험이라, 저장 경로는 이쪽을 쓴다.
pub(crate) fn read_settings_for_update() -> Option<Settings> {
    settings_for_update(&settings_file(), wallet_exists())
}

/// `read_settings_for_update` 의 판단만 떼어낸 순수 함수 (IO 없이 테스트하려고).
/// 파일이 없을 때 지갑이 이미 있으면(설정 파일이 없던 시절의 기존 사용자) 보수적
/// 기본(테스트넷)을 돌려준다 — reconcile 이 이걸 저장해 테스트넷을 명시적으로 못박는다.
/// 진짜 신규(지갑도 없음)만 메인넷 기본을 받는다.
/// 있는데 못 읽음(권한·홈 못 정함)·해석 안 됨 → None: 덮어쓰지 않는다.
fn settings_for_update(file: &SettingsFile, wallet_exists: bool) -> Option<Settings> {
    match file {
        SettingsFile::Missing if !wallet_exists => Some(Settings::default()),
        SettingsFile::Missing => Some(Settings::conservative()),
        SettingsFile::Unreadable => None,
        SettingsFile::Text(text) => serde_json::from_str(text).ok(),
    }
}

/// 설정을 그대로 저장한다 (앱 내부용 — 사용자 입력 검증 없음).
///
/// `set_settings` 는 폼에서 온 값을 검증하는 경로라, 앱이 스스로 한 필드만 갱신할 때
/// 그걸 통과시킬 이유가 없다(그리고 통과시키면 옛 설정 파일의 어긋난 값 때문에
/// 자동 시작 기록 같은 게 저장에 실패한다). 검증이 필요한 값은 여기로 오지 않는다.
pub(crate) fn save_settings(settings: &Settings) -> Result<(), String> {
    write_json(settings_path()?, settings)
}

/// 잔액·송금·서명이 실제로 붙는 RPC. 판정은 `policy::rpc_url_for` + `policy::pick_rpc` — MCP
/// `effective_rpc` 와 **같은 함수**로 같은 settings.json 을 읽는다. 지정한 게 없으면 활성
/// 체인의 공식 RPC. GUI 에는 환경변수로 체인을 갈아타는 경로가 없어 `forced_other_chain` 은 늘 false.
pub(crate) fn effective_rpc() -> String {
    policy::pick_rpc(
        &policy::rpc_url_for(&settings_file()),
        false,
        active_chain().default_rpc,
    )
}

/// 에러·로그 문자열의 URL 을 `[RPC]` 로 가린다 — 정본은 `policy::redact_urls`(MCP·CLI 와 같은 함수).
pub(crate) use crate::policy::redact_urls;

/// 현재 한도 설정을 돌려준다 (없으면 기본값).
#[tauri::command]
pub(crate) fn get_settings() -> Settings {
    read_settings()
}

/// 설정 파일이 **있는데 못 읽고 있는가**. `read_settings` 는 그때 한도·옵션을 보수적
/// 기본값으로 조용히 접는다 — 사용자가 고른 값이 아니므로 화면에 알려야 한다(실측 하네스에서
/// 필드 하나 빠진 파일로 발견). 체인과 RPC 는 그 폴백을 타지 않는다(`policy::chain_id_for`·
/// `rpc_url_for` 가 그 두 필드만 따로 읽어 화면·송금·MCP 가 같은 값을 본다) — 그래서 배너 문구는
/// 「체인·RPC 는 화면에 보이는 대로」 다. 동작은 안 바꾼다 — 알림만. 판정은
/// `read_settings_for_update` 와 같다: 파일 없음은 정상(false), 깨짐·권한·홈 못 정함이 true.
/// 저장이 막히는 조건과 같은 하나의 술어라 문구도 같은 상황을 가리킨다.
#[tauri::command]
pub(crate) fn settings_file_broken() -> bool {
    read_settings_for_update().is_none()
}

/// 시작 시 업데이트 자동 확인 토글.
/// 앱 관리 필드라 "저장하고 닫기"와 무관하게 즉시 적용된다(자동 시작 토글과 같은 결).
#[tauri::command]
pub(crate) fn set_auto_check_update(enabled: bool) -> Result<(), String> {
    // 해석 안 되는 파일 위에 기본값을 쓰지 않는다(read_settings_for_update 주석 참고).
    // 여기서 Err 를 내면 프론트가 토글을 원복하는데, 실제로 아무것도 안 바뀌었으니 맞는 표시다.
    let mut s = read_settings_for_update().ok_or(ts!(
        "설정 파일을 읽지 못해서 저장하지 않았어요",
        "Couldn't read the settings file, so nothing was saved."
    ))?;
    s.auto_check_update = enabled;
    save_settings(&s)
}

/// 화면 언어를 고른다. 앱 관리 필드라 "저장하고 닫기"와 무관하게 즉시 적용된다.
///
/// 저장에 실패하면 전역 언어도 **안 바꾼다** — 화면만 영어로 바뀌고 다음 실행에 한국어로
/// 돌아오면, 사용자는 자기가 뭘 잘못했는지 알 수 없다. 실패는 실패로 보이는 쪽이 낫다.
#[tauri::command]
pub(crate) fn set_lang(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    let parsed = crate::i18n::parse(&lang);
    let mut s = read_settings_for_update().ok_or_else(|| {
        crate::i18n::ts!(
            ts!(
                "설정 파일을 읽지 못해서 저장하지 않았어요",
                "Couldn't read the settings file, so nothing was saved."
            ),
            "Couldn't read the settings file, so nothing was saved."
        )
        .to_string()
    })?;
    s.lang = Some(crate::i18n::code(parsed).to_string());
    save_settings(&s)?;
    crate::i18n::set(parsed);
    // 트레이 메뉴는 앱이 시작할 때 만들어져 있다 — 새 언어로 다시 붙인다.
    crate::tray::retitle(&app);
    Ok(())
}

/// 현재 화면 언어 코드("ko"/"en"). 프론트가 첫 화면을 그리기 전에 물어본다 —
/// 설정에 값이 없으면 i18n::init 이 시작할 때 정한 **시스템 언어**가 나온다.
#[tauri::command]
pub(crate) fn get_lang() -> String {
    crate::i18n::code(crate::i18n::lang()).to_string()
}

/// 한도 설정을 저장한다. 모든 값이 십진수로 파싱되는지 검증 후 기록.
#[tauri::command]
pub(crate) fn set_settings(mut settings: Settings) -> Result<(), String> {
    // 체인을 먼저 검증한다(미지원 거부) — 그리고 한도는 **들어온 chain_id 의 decimals** 로 검증한다.
    // 저장 전 활성 체인(active_chain) 기준으로 검증하면, 다른 decimals 의 체인으로 토글하는 저장에서
    // 한도 의미가 어긋난다(현재 두 체인 다 6자리라 무해하나, 미래 체인 대비 원자성).
    let dec = chain_by_id(settings.chain_id)
        .ok_or(ts!(
            "지원하지 않는 체인입니다",
            "That chain isn't supported"
        ))?
        .usdc_decimals;
    // 음수 거부(parse_*_nonneg) — 음수 한도가 거대 U256 = "사실상 무제한"으로 둔갑해 가드레일이
    // 조용히 무력화되는 함정 차단. 0 은 정상(=무제한 의도).
    parse_usdc_nonneg(&settings.single_usdc, dec).map_err(|_| {
        ts!(
            "단일 USDC 한도가 올바르지 않습니다 (음수 불가)",
            "The per-payment USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_usdc_nonneg(&settings.daily_usdc, dec).map_err(|_| {
        ts!(
            "일일 USDC 한도가 올바르지 않습니다 (음수 불가)",
            "The daily USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_eth_nonneg(&settings.single_eth).map_err(|_| {
        ts!(
            "단일 ETH 한도가 올바르지 않습니다 (음수 불가)",
            "The per-payment ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_eth_nonneg(&settings.daily_eth).map_err(|_| {
        ts!(
            "일일 ETH 한도가 올바르지 않습니다 (음수 불가)",
            "The daily ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_usdc_nonneg(&settings.auto_approve_usdc, dec).map_err(|_| {
        ts!(
            "자율 결제 한도가 올바르지 않습니다 (음수 불가)",
            "The autopay limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    settings.auto_lock_mins.trim().parse::<u64>().map_err(|_| {
        ts!(
            "자동 잠금(분)은 정수로 입력하세요",
            "Auto-lock minutes must be a whole number"
        )
        .to_string()
    })?;
    let rpc = settings.rpc_url.trim();
    if !(rpc.is_empty() || rpc.starts_with("http://") || rpc.starts_with("https://")) {
        return Err(ts!(
            "RPC 주소는 http(s):// 로 시작해야 합니다",
            "An RPC address has to start with http:// or https://"
        )
        .into());
    }
    // 앱 관리 필드는 클라이언트가 보낸 값을 버리고 디스크 값을 지킨다.
    // 프론트 Settings 타입엔 이것들이 없어서 폼 저장은 항상 기본값(None/true)을 실어 보낸다 —
    // 그대로 쓰면 "저장하고 닫기" 한 번에 자동 시작 희망값이 지워진다(=고치려던 버그의 재발).
    preserve_managed(&mut settings, &read_settings());
    save_settings(&settings)
}

/// 설정 화면의 저장 — **이 창에서 바꾼 칸만** 지금 저장된 값 위에 얹는다.
///
/// 창이 둘이면 두 설정 화면이 같은 파일을 고친다. 폼 전체를 보내면(예전 `set_settings`) 손대지 않은 칸이
/// 그 창이 열릴 때의 옛 값으로 되돌아갔다 — 다른 창에서 끈 자율 결제가 되살아나는 식. 프론트에서 읽고 합쳐
/// 보내는 것도 안 된다(두 창이 같은 옛 값을 읽은 뒤 차례로 쓰면 같은 일이 난다). 합치기를 **여기 한 곳**에서
/// 하면 동기 커맨드라 메인 스레드에서 한 줄로 선다.
///
/// `base_chain_id` = 폼을 채울 때의 체인. 네트워크 칸을 안 바꿨는데 그 사이 다른 창이 체인을 바꿨으면 거절한다 —
/// 테스트넷을 보며 고친 한도가 메인넷에 조용히 얹히면 안 된다(메인넷 경고도 못 봤다).
/// 파일을 못 읽는 상태(깨짐)면 예전처럼 폼 전체를 쓴다 — 그게 깨진 설정을 푸는 길이다.
#[tauri::command]
pub(crate) fn save_settings_edit(
    form: Settings,
    changed: Vec<String>,
    base_chain_id: u64,
) -> Result<(), String> {
    let Some(cur) = read_settings_for_update() else {
        return set_settings(form);
    };
    let merged = merge_edit(&cur, &form, &changed, base_chain_id)?;
    set_settings(merged)
}

/// `save_settings_edit` 의 판단만 (IO 없이 테스트하려고).
fn merge_edit(
    cur: &Settings,
    form: &Settings,
    changed: &[String],
    base_chain_id: u64,
) -> Result<Settings, String> {
    let changed_chain = changed.iter().any(|k| k == "chain_id");
    let changed_rpc = changed.iter().any(|k| k == "rpc_url");
    if !changed_chain && cur.chain_id != base_chain_id {
        return Err(ts!(
            "설정을 연 뒤 다른 창에서 네트워크가 바뀌었어요. 저장하지 않았습니다 — 설정을 닫았다 다시 열어 주세요.",
            "The network was changed in another window after you opened Settings. Nothing was saved — close and reopen Settings."
        )
        .into());
    }
    let bad = || ts!("설정을 합치지 못했어요", "Couldn't merge the settings").to_string();
    let mut out = serde_json::to_value(cur).map_err(|_| bad())?;
    let src = serde_json::to_value(form).map_err(|_| bad())?;
    let (Some(o), Some(f)) = (out.as_object_mut(), src.as_object()) else {
        return Err(bad());
    };
    for k in changed {
        // 모르는 이름은 버린다 — 프론트가 엉뚱한 키를 보내도 파일에 새 칸이 생기지 않게.
        if o.contains_key(k) {
            if let Some(v) = f.get(k) {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    let mut merged: Settings = serde_json::from_value(out).map_err(|_| bad())?;
    // 네트워크가 실제로 바뀌면 RPC 도 체인과 한 쌍으로 새 폼 값을 따른다 — 다른 창이 먼저
    // 다른 Base 체인의 RPC 를 저장해 둔 뒤 이 창이 공식 RPC("")로 체인만 바꿨을 때 옛 체인 RPC 가
    // 새 체인에 섞이는 일을 막는다.
    if changed_chain && cur.chain_id != form.chain_id {
        merged.rpc_url = form.rpc_url.clone();
    }
    // 기존 설정이 지원 종료된 체인(예: Arc)이면 안전하게 Base Sepolia 로 정규화하고,
    // 그 체인의 커스텀 RPC 가 Base 설정에 살아남지 않도록 새 RPC 를 명시적으로 적지 않은 한 비운다.
    if chain_by_id(cur.chain_id).is_none() {
        if !changed_chain {
            merged.chain_id = BASE_SEPOLIA.chain_id;
        }
        if !changed_rpc {
            merged.rpc_url.clear();
        }
    }
    Ok(merged)
}

/// 앱이 관리하는 필드(자동 시작 희망값·자동 업데이트 확인·화면 언어)를 `from` 에서 가져온다.
fn preserve_managed(settings: &mut Settings, from: &Settings) {
    settings.autostart = from.autostart;
    settings.auto_check_update = from.auto_check_update;
    settings.lang = from.lang.clone();
}

#[cfg(test)]
mod tests {
    use super::*;

    // 바꾼 칸만 얹고, 안 바꾼 칸은 다른 창이 저장한 값을 지킨다.
    #[test]
    fn edit_merge_keeps_untouched_fields() {
        // 다른 창이 자율 결제를 껐다.
        let cur = Settings { auto_approve_usdc: "0".into(), ..Default::default() };
        // 이 창은 옛 값(켜짐)을 들고 있고, 바꾼 건 일일 한도뿐.
        let form = Settings { auto_approve_usdc: "3".into(), daily_usdc: "7".into(), ..Default::default() };
        let out = merge_edit(&cur, &form, &["daily_usdc".into()], cur.chain_id).unwrap();
        assert_eq!(out.daily_usdc, "7");
        assert_eq!(out.auto_approve_usdc, "0", "손대지 않은 칸이 옛 값으로 되돌아가면 안 된다");
        // 모르는 키는 무시한다.
        assert!(merge_edit(&cur, &form, &["nope".into()], cur.chain_id).is_ok());
    }

    // 네트워크를 안 바꿨는데 그 사이 체인이 바뀌었으면 거절, 바꿨으면 그 선택을 따른다.
    #[test]
    fn edit_merge_rejects_chain_drift() {
        let cur = Settings::default();
        let form = Settings::default();
        let other = cur.chain_id + 1;
        assert!(merge_edit(&cur, &form, &["daily_usdc".into()], other).is_err());
        let pick = Settings { chain_id: 84532, ..Default::default() };
        let out = merge_edit(&cur, &pick, &["chain_id".into()], other).unwrap();
        assert_eq!(out.chain_id, 84532);
    }

    // 기존 Arc 설정(5042/5042002)에서 저장할 때: 안전하게 Base 로 정규화하고 옛 Arc RPC 를 비운다.
    #[test]
    fn edit_merge_migrates_legacy_arc_safely() {
        let cur = Settings {
            chain_id: 5042,
            rpc_url: "https://arc-rpc.example".into(),
            daily_usdc: "20".into(),
            ..Default::default()
        };
        // ① 한도만 고쳐 저장 → Base Sepolia 로 안전 폴백 + 옛 Arc RPC 정리.
        let form_limit = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: String::new(),
            daily_usdc: "10".into(),
            ..Default::default()
        };
        let out = merge_edit(&cur, &form_limit, &["daily_usdc".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert!(out.rpc_url.is_empty(), "옛 Arc RPC 가 살아남으면 안 된다");
        assert_eq!(out.daily_usdc, "10");

        // ② Base 메인넷만 골라 저장(RPC 미편집) → Base 메인넷 + 옛 Arc RPC 정리.
        let form_mainnet = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: String::new(),
            ..Default::default()
        };
        let out = merge_edit(&cur, &form_mainnet, &["chain_id".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
        assert!(out.rpc_url.is_empty(), "Base 메인넷에 옛 Arc RPC 가 남으면 안 된다");

        // ③ Base 메인넷 + 새 Base RPC 를 함께 지정 → 새 RPC 유지.
        let form_custom = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: "https://base-rpc.example".into(),
            ..Default::default()
        };
        let out = merge_edit(
            &cur,
            &form_custom,
            &["chain_id".into(), "rpc_url".into()],
            5042,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
        assert_eq!(out.rpc_url, "https://base-rpc.example");

        // ④ 아무 칸도 안 바꾸고 저장 → Base Sepolia 로 확정 + 옛 Arc RPC 정리.
        let out = merge_edit(&cur, &form_limit, &[], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert!(out.rpc_url.is_empty());

        // ⑤ 다른 창이 먼저 5042 → Base 메인넷(8453)으로 바꾼 뒤 이 창이 한도만 저장 → 드리프트 거절.
        let moved = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: String::new(),
            ..Default::default()
        };
        assert!(merge_edit(&moved, &form_limit, &["daily_usdc".into()], 5042).is_err());

        // ⑥ 다른 창이 먼저 5042 → Base Sepolia + PublicNode 로 저장한 뒤, 이 창(base=5042)이
        //    Base 메인넷 + 공식 RPC("")로 체인만 바꿔 저장 → Sepolia RPC 가 메인넷에 남으면 안 된다.
        let moved_sepolia = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: "https://base-sepolia-rpc.publicnode.com".into(),
            ..Default::default()
        };
        let out = merge_edit(&moved_sepolia, &form_mainnet, &["chain_id".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
        assert!(out.rpc_url.is_empty(), "다른 창의 Sepolia RPC 가 메인넷에 남으면 안 된다");

        // ⑦ 다른 창이 Base 메인넷 + PublicNode 로 저장한 뒤, 이 창이 Base Sepolia + 공식 RPC("")로
        //    체인만 바꿔 저장 → 메인넷 RPC 가 Sepolia 에 남으면 안 된다.
        let moved_mainnet = Settings {
            chain_id: BASE_MAINNET.chain_id,
            rpc_url: "https://base-rpc.publicnode.com".into(),
            ..Default::default()
        };
        let out = merge_edit(
            &moved_mainnet,
            &form_limit,
            &["chain_id".into()],
            BASE_MAINNET.chain_id,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert!(out.rpc_url.is_empty(), "다른 창의 메인넷 RPC 가 Sepolia 에 남으면 안 된다");

        // ⑧ 다른 창이 먼저 Base Sepolia + PublicNode 로 저장했고 이 창도 같은 체인(Base Sepolia)만
        //    선택해 저장(RPC 미편집) → 체인이 안 바뀌었으므로 다른 창의 같은 체인 RPC 는 유지한다.
        let out = merge_edit(&moved_sepolia, &form_limit, &["chain_id".into()], 5042).unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(out.rpc_url, "https://base-sepolia-rpc.publicnode.com");

        // ⑨ 두 창이 Base 메인넷 + 커스텀/PublicNode RPC 에서 열려 둘 다 Sepolia 를 선택.
        //    A창이 Sepolia PublicNode 를 먼저 저장하고, B창은 RPC 를 직접 편집하지 않아 `changed=["chain_id"]` 로 저장
        //    → 이미 같은 체인(Sepolia)이므로 A창의 Sepolia RPC 가 유지된다.
        let form_sepolia_pn = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: "https://base-sepolia-rpc.publicnode.com".into(),
            ..Default::default()
        };
        let moved_sepolia_custom = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            rpc_url: "https://my-sepolia.example".into(),
            ..Default::default()
        };
        let out = merge_edit(
            &moved_sepolia_custom,
            &form_sepolia_pn,
            &["chain_id".into()],
            BASE_MAINNET.chain_id,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(out.rpc_url, "https://my-sepolia.example");

        // ⑩ 반대로 디스크가 아직 Base 메인넷 + PublicNode 인 상태에서 이 창이 Sepolia 로 전환
        //    (자동 재매핑된 Sepolia PublicNode, `changed=["chain_id"]`) → 실제 체인이 바뀌므로 폼의 새 RPC 가 적용된다.
        let out = merge_edit(
            &moved_mainnet,
            &form_sepolia_pn,
            &["chain_id".into()],
            BASE_MAINNET.chain_id,
        )
        .unwrap();
        assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(out.rpc_url, "https://base-sepolia-rpc.publicnode.com");
    }

    /// ERC-8004 조회는 신규·기존 파일 모두 켜짐이어야 한다.
    /// 기존 파일(필드 없음)까지 켜짐인 이유: 새 바깥 상대가 생기는 게 아니라 이미 쓰던 RPC 에
    /// 읽기를 얹는 것이라, 조용히 꺼진 채 기능이 없는 것처럼 보이는 쪽이 더 나쁘다.
    #[test]
    fn agent_lookup_defaults_on_for_new_and_old_files() {
        assert!(Settings::default().agent_lookup);
        assert!(Settings::conservative().agent_lookup);
        // 이 필드가 없던 시절의 설정 파일 → serde 기본으로 켜짐.
        let old = r#"{"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05"}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(s.agent_lookup);
        // 명시적으로 끈 파일은 꺼진 채로 읽힌다(사용자 선택이 기본값에 먹히지 않게).
        let off = r#"{"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05",
          "agent_lookup":false}"#;
        let s: Settings = serde_json::from_str(off).unwrap();
        assert!(!s.agent_lookup);
    }

    // 기본 설정값 — 신규 기본은 메인넷, 한도는 실돈 가드레일 축(USDC 5/20, ETH 0.01/0.05).
    #[test]
    fn default_settings_values() {
        let s = Settings::default();
        assert_eq!(s.single_usdc, "5");
        assert_eq!(s.daily_usdc, "20");
        assert_eq!(s.single_eth, "0.01");
        assert_eq!(s.daily_eth, "0.05");
        // 자율 결제는 기본 꺼짐(0), 유휴 잠금 30분, RPC=공식, 자리비움잠금 꺼짐.
        assert_eq!(s.auto_approve_usdc, "0");
        assert_eq!(s.auto_lock_mins, "30");
        assert!(s.rpc_url.is_empty()); // 빈 값 = 활성 체인 공식 RPC 따라감
        assert!(!s.lock_on_blur);
        assert_eq!(s.chain_id, BASE_MAINNET.chain_id); // 신규 기본 = 메인넷
        assert!(!s.auto_check_update); // 신규 기본 꺼짐 (프라이버시)
    }

    // 🔴 다른 필드 하나가 깨져 통째로 못 읽는 파일에서도 사용자가 정한 한도는 살아남는다
    // (기본 20 으로 올라가 더 나가지 않게). 자율 한도는 살리지 않는다 — 보수 기본이 「꺼짐」이다.
    // JSON 자체가 깨졌으면 보수 기본값 그대로.
    #[test]
    fn broken_field_keeps_user_limits() {
        let f = SettingsFile::Text(
            r#"{"single_usdc":"0.5","daily_usdc":"1","single_eth":"0.001","daily_eth":"0.002",
               "auto_approve_usdc":"3","auto_lock_mins":42}"#
                .into(),
        );
        let s = settings_for_read(&f, true);
        assert_eq!(
            (s.single_usdc.as_str(), s.daily_usdc.as_str()),
            ("0.5", "1")
        );
        assert_eq!(
            (s.single_eth.as_str(), s.daily_eth.as_str()),
            ("0.001", "0.002")
        );
        assert_eq!(s.auto_approve_usdc, "0");
        // 🔴 한도 칸을 못 살리면 「모름」 — 보수 기본 20 으로 올라가지 않는다.
        let junk = settings_for_read(&SettingsFile::Text("{ 깨짐".into()), true);
        assert_eq!(junk.daily_usdc, crate::limits::LIMIT_UNKNOWN);
        for broken in [
            r#"{"single_usdc":"0.5","daily_usdc":1,"single_eth":"0.001","daily_eth":"0.002"}"#,
            r#"{"single_usdc":"0.5","daily_usdc":null,"single_eth":"0.001","daily_eth":"0.002"}"#,
            r#"{"single_usdc":"0.5","single_eth":"0.001","daily_eth":"0.002"}"#,
        ] {
            let s = settings_for_read(&SettingsFile::Text(broken.into()), true);
            assert_eq!(s.daily_usdc, crate::limits::LIMIT_UNKNOWN, "{broken}");
            assert_eq!(s.single_usdc, "0.5", "{broken}");
        }
        let unreadable = settings_for_read(&SettingsFile::Unreadable, true);
        assert_eq!(unreadable.single_eth, crate::limits::LIMIT_UNKNOWN);
        // 파일이 없던 시절의 기존 사용자(없음 + 지갑)는 그 시절 한도 그대로 — 「모름」이 아니다.
        assert_ne!(
            settings_for_read(&SettingsFile::Missing, true).daily_usdc,
            crate::limits::LIMIT_UNKNOWN
        );
    }

    // 🔴 신규(파일 없음)와 깨진 파일(있는데 못 읽음)은 다른 답이어야 한다.
    // 신규 기본이 메인넷이 된 순간, "깨졌으면 기본값" 경로가 테스트넷 사용자를 조용히
    // 실돈 체인으로 옮기는 문이 된다 — 깨진 파일은 돈 축을 테스트넷으로 접는다.
    #[test]
    fn read_fallbacks_split_new_vs_corrupt() {
        let text = |s: &str| SettingsFile::Text(s.to_string());
        // 파일 없음 + 지갑 없음 = 진짜 신규 → 메인넷 기본.
        assert_eq!(
            settings_for_read(&SettingsFile::Missing, false).chain_id,
            BASE_MAINNET.chain_id
        );
        // 🔴 파일 없음 + 지갑 있음 = 예전 설치(저장을 눌러야만 settings.json 이
        // 생겼다) → 테스트넷 보수. 여기가 메인넷이면 기존 지갑이 조용히 실돈 체인으로
        // 옮겨진다.
        let legacy = settings_for_read(&SettingsFile::Missing, true);
        assert_eq!(legacy.chain_id, BASE_SEPOLIA.chain_id);
        // 🔴 그 시절 ETH 한도(0.05/0.2)도 그대로 — 낮아진 새 기본을 못박으면 되던 송금이
        // 말없이 막힌다. USDC 는 변경 없음(5/20).
        assert_eq!(legacy.single_eth, "0.05");
        assert_eq!(legacy.daily_eth, "0.2");
        // 있는데 못 읽음(권한·홈 못 정함) → 보수적. 지갑 유무는 상관없다.
        assert_eq!(
            settings_for_read(&SettingsFile::Unreadable, false).chain_id,
            BASE_SEPOLIA.chain_id
        );
        // 깨진 JSON → 보수적(테스트넷). 한도는 「모름」, 나머지 값은 기본과 동일.
        let c = settings_for_read(&text("{ 이건 JSON 이 아니다"), true);
        assert_eq!(c.chain_id, BASE_SEPOLIA.chain_id);
        assert_eq!(c.single_usdc, crate::limits::LIMIT_UNKNOWN);
        assert!(!c.auto_check_update);
        // 정상 JSON 은 그대로.
        let ok = settings_for_read(
            &text(
                r#"{"single_usdc":"7","daily_usdc":"30",
            "single_eth":"0.1","daily_eth":"0.5","chain_id":8453}"#,
            ),
            true,
        );
        assert_eq!(ok.chain_id, 8453);
        assert_eq!(ok.single_usdc, "7");
    }

    // 🔴 프론트가 그리는 체인(read_settings → chain_id)과 돈이 나가는 체인(chain.rs → policy::chain_id_for)
    // 이 **같은 파일에 같은 답**을 내야 한다 (실물 하네스에서 발견). 다른 필드 하나만 깨진
    // 파일에서 둘이 갈리면 화면은 「연습용」인데 송금은 메인넷으로 나간다. 지금은 둘이 같은 함수라
    // 구조적으로 못 갈리지만, 누가 Settings 파싱값을 다시 정본으로 삼으면 여기서 잡힌다.
    #[test]
    fn read_chain_matches_backend_selection() {
        let cases = [
            "{ 이건 JSON 이 아니다",
            "",
            r#"{"chain_id":8453}"#, // 한도 필드 전부 없음(필수) → Settings 파싱 실패
            r#"{"single_usdc":5,"chain_id":8453}"#, // 타입 틀림
            r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":5042002}"#, // 실측 하네스
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#, // chain_id 없음(옛 파일)
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5","chain_id":1}"#, // 미지원 id
        ];
        for text in cases {
            let file = SettingsFile::Text(text.to_string());
            let backend = policy::chain_id_for(&file, || unreachable!());
            let front = settings_for_read(&file, true).chain_id;
            assert_eq!(front, backend, "갈렸다: {text}");
        }
        // 한도 필드가 빠져 Settings 로는 못 읽는 파일 — 체인만은 살아 있어야 한다.
        let f = settings_for_read(&SettingsFile::Text(r#"{"chain_id":8453}"#.into()), true);
        assert_eq!(f.chain_id, BASE_MAINNET.chain_id);
        // 못 살린 한도는 「모름」 — 보수 기본 20 으로 올라가지 않게.
        assert_eq!(f.single_usdc, crate::limits::LIMIT_UNKNOWN);
        // 파일 없음도 양쪽이 같은 함수를 타므로 같은 답이다.
        for wallet in [false, true] {
            assert_eq!(
                settings_for_read(&SettingsFile::Missing, wallet).chain_id,
                policy::chain_id_for(&SettingsFile::Missing, || wallet)
            );
        }
    }

    // 🔴 화면이 그리는 RPC(read_settings → rpc_url)와 잔액·송금이 붙는 RPC(effective_rpc →
    // policy::rpc_url_for)가 **같은 파일에 같은 답**을 내야 한다. 실측에서
    // 한도 필드가 깨진 파일에서 GUI 는 공식 RPC 로 접고 MCP 는 커스텀 RPC 를 봤다. 이제 셋이
    // 같은 함수라 못 갈리지만, 누가 Settings 파싱값을 다시 정본으로 삼으면 여기서 잡힌다.
    #[test]
    fn read_rpc_matches_backend_selection() {
        let cases = [
            "{ 이건 JSON 이 아니다",
            "",
            r#"{"rpc_url":"https://x.invalid"}"#, // 한도 필드 전부 없음 → Settings 파싱 실패
            r#"{"single_usdc":5,"rpc_url":"https://x.invalid"}"#, // 타입 틀림
            r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#, // 실측 하네스
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#, // rpc_url 없음(옛 파일)
            r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5","rpc_url":" https://y.invalid "}"#, // 정상 + 공백
            r#"{"chain_id":84532,"chain_id":8453,"rpc_url":"https://x.invalid"}"#, // 키 중복
        ];
        for text in cases {
            let file = SettingsFile::Text(text.to_string());
            let backend = policy::rpc_url_for(&file);
            let front = settings_for_read(&file, true).rpc_url;
            assert_eq!(front, backend, "갈렸다: {text}");
        }
        // 필드가 빠진 파일 — Settings 로는 못 읽지만 지정 RPC 와 체인은 살아 있어야 한다.
        let f = settings_for_read(
            &SettingsFile::Text(
                r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#.into(),
            ),
            true,
        );
        assert_eq!(f.rpc_url, "http://127.0.0.1:8545");
        assert_eq!(f.chain_id, BASE_MAINNET.chain_id);
        // 못 살린 한도는 「모름」, 살린 칸은 그대로.
        assert_eq!(f.single_usdc, crate::limits::LIMIT_UNKNOWN);
        assert_eq!(f.daily_usdc, "20");
        // 파일 없음·못 읽음은 지정 RPC 없음(공식).
        assert!(settings_for_read(&SettingsFile::Missing, true)
            .rpc_url
            .is_empty());
        assert!(settings_for_read(&SettingsFile::Unreadable, true)
            .rpc_url
            .is_empty());
    }

    // 옛 settings.json(자율 결제 필드 없음)도 손실 없이 로드되고 새 필드는 기본값이 된다.
    // (#[serde(default)] 가 없으면 파싱 실패 → 사용자의 기존 한도가 통째로 날아가는 버그)
    #[test]
    fn old_settings_without_auto_fields_loads() {
        let old = r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(s.single_usdc, "7"); // 기존 값 보존
        assert_eq!(s.daily_usdc, "30");
        assert_eq!(s.auto_approve_usdc, "0"); // 새 필드는 기본값
        assert_eq!(s.auto_lock_mins, "30");
        assert!(s.rpc_url.is_empty()); // 옛 파일엔 RPC 없음 → 빈 값(=공식 폴백)
        assert!(!s.lock_on_blur);
        assert!(s.notify_auto); // 알림은 기본 켜짐 (끄는 쪽이 명시적 선택)
        assert!(!s.notify_hide_amount); // 금액 숨기기는 기본 꺼짐 (기존 동작 보존)
        assert!(s.auto_trusted_only); // 신뢰 주소 가드도 기본 켜짐 (안전 쪽 디폴트)
        assert_eq!(s.chain_id, BASE_SEPOLIA.chain_id); // 옛 파일엔 chain_id 없음 → 테스트넷
                                                       // 자동 시작 필드도 옛 파일에서 안전하게 온다. autostart 기본은 **None**(false 아님) —
                                                       // false 면 자동 시작을 켜 둔 기존 사용자가 "끔을 원했다"로 기록돼 복구 대상에서 빠진다.
        assert_eq!(s.autostart, None);
        // 필드 없는 옛 파일은 켜짐 유지 — 그 사용자는 지금까지 켜진 채 써 왔다(동작 보존).
        // 신규(파일 없음)만 꺼짐이 기본이다(default_settings_values 참고).
        assert!(s.auto_check_update);
    }

    // 🔴 해석 안 되는 설정 파일 위에 기본값을 쓰면 안 된다.
    //
    // read_settings 는 어떤 실패든 기본값으로 삼키는데, 지금은 autostart::reconcile 이
    // **시작할 때마다** 읽고-쓰기를 한다. 그 경로가 read_settings 를 쓰면, 파일이 한 번 깨진
    // 순간 사용자의 한도·커스텀 RPC·chain_id 가 통째로 기본값으로 덮인다 —
    // 메인넷(8453)을 쓰던 사람이 아무 말 없이 테스트넷으로 돌아간다.
    #[test]
    fn corrupt_settings_are_never_overwritten() {
        let text = |s: &str| SettingsFile::Text(s.to_string());
        // 파일 없음 + 지갑 없음 = 진짜 신규 → 메인넷 기본에서 시작해 만들어도 안전.
        assert_eq!(
            settings_for_update(&SettingsFile::Missing, false)
                .expect("신규인데 None")
                .chain_id,
            BASE_MAINNET.chain_id
        );
        // 🔴 파일 없음 + 지갑 있음 = 설정 파일이 없던 시절의 기존 사용자 → 테스트넷
        // 보수 기본을 저장해 못박는다. 메인넷을 저장하면 기존 지갑이 조용히 실돈
        // 체인으로 옮겨진다.
        assert_eq!(
            settings_for_update(&SettingsFile::Missing, true)
                .expect("레거시인데 None")
                .chain_id,
            BASE_SEPOLIA.chain_id
        );
        // 있는데 못 읽음(권한·홈 못 정함) → None. 덮어쓰지 않는다.
        assert!(settings_for_update(&SettingsFile::Unreadable, false).is_none());

        // 정상 JSON → 그대로 읽힌다.
        let ok = settings_for_update(
            &text(
                r#"{"single_usdc":"7","daily_usdc":"30",
            "single_eth":"0.1","daily_eth":"0.5","chain_id":8453}"#,
            ),
            true,
        );
        assert_eq!(ok.expect("정상 JSON 인데 None").chain_id, 8453);

        // 🔴 깨진 JSON·타입이 어긋난 값 → None. 호출부는 여기서 손을 떼야 한다.
        assert!(settings_for_update(&text("{ 이건 JSON 이 아니다"), true).is_none());
        assert!(settings_for_update(&text(r#"{"single_usdc": 5}"#), true).is_none()); // 문자열이어야 함
        assert!(settings_for_update(&text(""), true).is_none());
        // 필수 필드(serde default 없음) 하나만 빠져도 통째로 못 읽는다 — 실측 하네스에서
        // 손으로 쓴 파일이 이렇게 접혀 커스텀 RPC 가 무시됐다. 이 경우가 화면 알림의 대상이다.
        assert!(settings_for_update(
            &text(r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"https://example.invalid"}"#),
            true
        )
        .is_none());
    }

    // 🔴 폼 저장이 앱 관리 필드를 지우면 안 된다.
    // 프론트 Settings 타입엔 autostart·auto_check_update 가 없어서, 설정 화면의
    // "저장하고 닫기"는 항상 이 셋을 기본값(None/None/true)으로 실어 보낸다. 그대로 쓰면
    // 저장 한 번에 자동 시작 희망값이 날아가고 — 이번 세션이 고치려던 버그가 그대로 되살아난다.
    #[test]
    fn form_save_does_not_wipe_app_managed_fields() {
        let on_disk = Settings {
            autostart: Some(true),
            auto_check_update: false,
            ..Default::default()
        };
        // 프론트가 보낸 것 = 폼 필드만 있고 관리 필드는 기본값인 상태.
        let mut from_form = Settings {
            single_usdc: "9".into(),
            ..Default::default()
        };
        assert_eq!(from_form.autostart, None); // 전제 확인

        preserve_managed(&mut from_form, &on_disk);

        assert_eq!(from_form.autostart, Some(true)); // 희망값 보존
        assert!(!from_form.auto_check_update); // 꺼 둔 것도 보존
        assert_eq!(from_form.single_usdc, "9"); // 폼 값은 그대로 반영
    }

    // 음수 한도는 저장을 거부해야 한다 (거대 U256=무제한 둔갑 차단). 양수·0 은 통과.
    #[test]
    fn set_settings_rejects_negative_limits() {
        let neg_single = Settings {
            single_usdc: "-1".into(),
            ..Default::default()
        };
        assert!(set_settings(neg_single).is_err());

        let neg_auto = Settings {
            auto_approve_usdc: "-0.01".into(),
            ..Default::default()
        };
        assert!(set_settings(neg_auto).is_err());

        let neg_eth = Settings {
            daily_eth: "-0.2".into(),
            ..Default::default()
        };
        assert!(set_settings(neg_eth).is_err());
    }

    // 알 수 없는 체인 ID와 지원 종료된 Arc 체인은 저장 거부 (지원 체인=Base 테스트넷/메인넷만).
    // (Err 경로만 검사 — 유효 입력으로 set_settings 를 부르면 실제 ~/.jigap/settings.json 을 덮어써서
    //  테스트가 사용자 설정·체인을 바꿔버린다. 음수 한도 테스트와 같은 이유로 거부 케이스만.)
    #[test]
    fn set_settings_rejects_unknown_chain() {
        for unsupported in [1, 5042, 5_042_002] {
            let bad = Settings {
                chain_id: unsupported,
                ..Default::default()
            };
            let err = set_settings(bad).unwrap_err();
            assert!(
                err.contains("지원하지 않는 체인") || err.contains("not supported") || err.contains("isn't supported"),
                "체인 {unsupported} 검증 메시지가 아님: {err}"
            );
        }
    }

    // redact_urls 테스트는 policy::tests 가 본다(정본이 그쪽으로 갔다).
}
