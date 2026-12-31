// GET 탐색에서만 Location을 따라간다. 결제 요청에는 이 루프를 쓰지 않는다.
use crate::{
    fetch::{self, FetchRequest},
    taint, tf, ts,
};
use reqwest::{header::LOCATION, redirect::Policy, Client, Response, Url};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

const MAX_REDIRECTS: usize = 10;
const TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct ProbeResult {
    pub response: Response,
    pub hops: Vec<Url>,
    pub pin_peer: bool,
}

fn timed_out() -> String {
    ts!(
        "요청 시간이 30초를 넘었습니다.",
        "The request exceeded 30 seconds."
    )
    .into()
}

fn blocked() -> String {
    ts!(
        "외부 응답이 안내한 주소가 안전한 공개 서버인지 확인하지 못해 요청을 중단했습니다.",
        "Stopped the request because the external response did not point to a verified public destination."
    )
    .into()
}

pub(super) fn local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_multicast()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..=19).contains(&b))
        }
        IpAddr::V6(v) => {
            v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || v.is_unique_local()
                || v.is_unicast_link_local()
                || v.to_ipv4().is_some_and(|ip| local(ip.into()))
        }
    }
}

fn host_matches(host: &str, check_ip: impl FnOnce(IpAddr) -> bool) -> bool {
    let host = host.trim_end_matches('.');
    let bytes = host.as_bytes();
    host.eq_ignore_ascii_case("localhost")
        || (bytes.len() > 10 && bytes[bytes.len() - 10..].eq_ignore_ascii_case(b".localhost"))
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(check_ip)
}

fn local_host(host: &str) -> bool {
    host_matches(host, local)
}

fn is_loopback_source(source: &Url) -> bool {
    source
        .host_str()
        .is_some_and(|host| host_matches(host, |ip| ip.to_canonical().is_loopback()))
}

// 새 도구 호출도 외부 응답·불완전 기록·저장소 장애의 영향을 받을 수 있으면 첫 연결부터 DNS를 검사하고 고정한다.
pub(super) fn requires_public_destination(owner: Option<&str>, url: &Url) -> bool {
    let check = taint::referring_origins(owner, url);
    check.uncertain
        || check
            .sources
            .iter()
            .any(|source| !is_loopback_source(source))
}

// 검사한 DNS 응답을 연결에도 사용한다. 프록시의 별도 DNS 조회를 거치지 않는다.
async fn client_for(url: &Url, public: bool, deadline: Instant) -> Result<Client, String> {
    let mut builder = Client::builder().redirect(Policy::none());
    if public {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(blocked());
        }
        let host = url.host_str().ok_or_else(blocked)?;
        if local_host(host) {
            return Err(blocked());
        }
        let port = url.port_or_known_default().ok_or_else(blocked)?;
        let lookup = tokio::net::lookup_host((host.trim_matches(['[', ']']), port));
        let addrs: Vec<SocketAddr> = timeout_at(deadline, lookup)
            .await
            .map_err(|_| timed_out())?
            .map_err(|_| blocked())?
            .collect();
        if addrs.is_empty() || addrs.iter().any(|a| local(a.ip())) {
            return Err(blocked());
        }
        builder = builder.no_proxy().resolve_to_addrs(host, &addrs);
    }
    super::deliver::build_client(builder)
}

/// `force_public_https`이면 첫 주소와 모든 리다이렉트 홉을 공개 HTTPS로 한정하고 DNS를 고정한다.
pub(super) async fn probe_with(
    url: &str,
    request: &FetchRequest,
    owner: Option<&str>,
    force_public_https: bool,
) -> Result<ProbeResult, String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut current = Url::parse(url).map_err(|_| ts!("URL을 확인하십시오.", "Check the URL."))?;
    if force_public_https && current.scheme() != "https" {
        return Err(blocked());
    }
    let mut hops = vec![current.clone()];
    let mut public = force_public_https || requires_public_destination(owner, &current);
    loop {
        let client = client_for(&current, public, deadline).await?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(timed_out)?;
        let response = request
            .apply(&client, current.as_str())
            .timeout(remaining)
            .send()
            .await
            .map_err(|e| {
                let _ = taint::record_partial(owner, &current);
                let e = e.without_url();
                tf!("요청을 보내지 못했습니다: {e}", "The request failed: {e}")
            })?;
        let http_status = response.status().as_u16();
        if !fetch::redirect_status(http_status) {
            return Ok(ProbeResult {
                response,
                pin_peer: public || hops.len() > 1,
                hops,
            });
        }
        public |= !current.host_str().is_some_and(local_host)
            || response.remote_addr().is_none_or(|a| !local(a.ip()));
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|h| h.to_str().ok());
        let next = next_hop(&current, location, request, http_status, hops.len(), public)
            .and_then(|u| {
                if force_public_https && u.scheme() != "https" {
                    Err(blocked())
                } else {
                    Ok(u)
                }
            });
        // 차단하거나 다음 연결이 실패하더라도 현재 홉의 본문과 Location을 먼저 기록한다.
        fetch::read_limited_for(response, kura_shared::TAINT_MAX_SCAN_BYTES, owner).await?;
        current = next?;
        hops.push(current.clone());
    }
}

pub(super) fn next_hop(
    current: &Url,
    location: Option<&str>,
    request: &FetchRequest,
    http_status: u16,
    visited: usize,
    public: bool,
) -> Result<Url, String> {
    let next = location
        .and_then(|s| current.join(s).ok())
        .filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.username().is_empty()
                && u.password().is_none()
        })
        .ok_or_else(blocked)?;
    if public && next.host_str().is_none_or(local_host) {
        return Err(blocked());
    }
    if !request.is_plain_get() {
        return Err(tf!(
            "서버가 다른 주소를 안내했습니다(HTTP {http_status} → {next}). 요청을 중단했고 결제하지 않았습니다.",
            "The server redirected this request (HTTP {http_status} → {next}). The request stopped. Nothing was paid."
        ));
    }
    if visited > MAX_REDIRECTS {
        return Err(ts!("리다이렉트가 10회를 넘었습니다.", "More than 10 redirects.").into());
    }
    Ok(next)
}
