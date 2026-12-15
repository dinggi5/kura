// x402_fetch 요청 조립과 응답 처리.
//
// - 요청: `FetchRequest` 하나로 첫 요청과 결제 재요청을 조립해 승인한 요청과 동일한 method·headers·body를 보장한다.
// - 응답: 텍스트·JSON은 본문으로 반환하고(길이 상한 초과 시 전체를 파일 저장), 바이너리는 파일로 저장한다.

mod request;
mod response;
mod storage;
#[cfg(test)]
mod tests;

pub use request::{FetchRequest, MAX_REQUEST_BODY_BYTES};
pub use response::{
    classify, read_limited, read_response, FetchedBody, InlineImage, MAX_BODY_CHARS,
    MAX_INLINE_IMAGE_BYTES, MAX_RESPONSE_BYTES,
};
pub use storage::mime_of;
