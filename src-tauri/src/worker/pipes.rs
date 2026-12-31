// 자식 프로세스 파이프 비우기 — 상한을 넘는 출력은 버려 메모리를 묶고, 파이프가 차서 자식이 멈추지 않게 끝까지 읽는다.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read};
use std::sync::{Arc, Condvar, Mutex};

const TAIL_BYTES: usize = 4 * 1024;
const TAIL_LINE_CHARS: usize = 300;

/// 줄 단위로 읽어 넘긴다. `max`를 넘는 줄은 메모리에 쌓지 않고 통째로 버린다.
pub(super) fn for_each_line(r: impl Read, max: usize, mut f: impl FnMut(&[u8])) {
    let mut reader = BufReader::new(r);
    let mut line = Vec::new();
    let mut overflow = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok([]) => break,
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let (part, newline) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (&chunk[..i], Some(i + 1)),
            None => (chunk, None),
        };
        if !overflow && line.len() + part.len() <= max {
            line.extend_from_slice(part);
        } else {
            overflow = true;
            line.clear();
        }
        let used = newline.unwrap_or(chunk.len());
        reader.consume(used);
        if newline.is_some() {
            if !overflow {
                f(&line);
            }
            line.clear();
            overflow = false;
        }
    }
    if !overflow && !line.is_empty() {
        f(&line);
    }
}

/// 최대 `max` 바이트까지만 모으고 나머지는 읽어 버린다(파이프가 막혀 자식이 멈추지 않게).
pub(super) fn read_capped(mut r: impl Read, max: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let room = max.saturating_sub(out.len());
                out.extend_from_slice(&buf[..n.min(room)]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    out
}

/// stderr 꼬리 버퍼. 마지막 몇 KiB만 남겨 크래시 사유를 보고한다.
#[derive(Default)]
pub(super) struct Tail(VecDeque<u8>);

impl Tail {
    pub(super) fn push(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
        let extra = self.0.len().saturating_sub(TAIL_BYTES);
        self.0.drain(..extra);
    }

    pub(super) fn last_line(&self) -> Option<String> {
        let (a, b) = self.0.as_slices();
        let text = String::from_utf8_lossy(&[a, b].concat()).into_owned();
        text.lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| crate::policy::worker::sanitize_run_text(l, TAIL_LINE_CHARS))
            .filter(|l| !l.is_empty())
    }
}

/// stderr를 끝까지 비우며 꼬리만 남긴다.
pub(super) fn drain_tail(r: impl Read, tail: Arc<Mutex<Tail>>) {
    let mut r = r;
    let mut buf = [0u8; 4096];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => tail
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

/// stderr를 비우고 끝나면 완료 신호를 보낸다(종료 직후 마지막 오류 줄 유실 방지).
pub(super) fn drain_tail_notify(
    r: impl Read,
    tail: Arc<Mutex<Tail>>,
    done: Arc<(Mutex<bool>, Condvar)>,
) {
    drain_tail(r, tail);
    let mut finished = done.0.lock().unwrap_or_else(|e| e.into_inner());
    *finished = true;
    done.1.notify_all();
}
