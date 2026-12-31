// Kura MCP 라이브러리 모듈. 바이너리(src/main.rs·src/bin/kura/main.rs)와 통합 테스트가 공유한다.
// 어느 모듈도 지갑 비밀(니모닉·지갑 개인키)을 다루지 않는다. 에이전트 키는 요청 출처 서명에만 쓴다.

pub mod agent;
pub mod cache;
pub mod catalog;

pub mod chain;
pub mod erc8004;
pub mod fetch;
pub mod flow;
pub mod i18n;
pub mod payment;
pub mod taint;
/// ~/.kura 파일 해석과 공용 규칙의 정본(공유 크레이트 `kura-shared`).
pub use kura_shared as policy;
pub mod wallet;
pub mod worker;
pub mod x402;
