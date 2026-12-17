// Kura MCP 라이브러리 모듈. 바이너리(src/main.rs·src/bin/kura/main.rs)와 통합 테스트가 공유한다.
// 어느 모듈도 비밀(니모닉·개인키)을 다루지 않으며 파일 읽기·RPC·HTTP만 수행한다.

pub mod chain;
pub mod erc8004;
pub mod fetch;
pub mod flow;
pub mod i18n;
pub mod payment;
pub mod taint;
/// ~/.jigap 파일 해석과 공용 규칙의 정본(공유 크레이트 `kura-shared`).
pub use kura_shared as policy;
pub mod wallet;
pub mod x402;
