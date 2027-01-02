// Windows 중복 실행 — 새로 켠 Kura가 이미 켜진 Kura에 «창 열기»를 알리고 바로 물러난다.
// macOS는 시스템이 기존 앱에 Reopen 이벤트를 보내므로 이 모듈이 필요 없다.

use crate::app_lock::{acquire_with_policy, AppLockOutcome, LockPolicy, LockReport};
use alloy::primitives::keccak256;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

/// 지갑 데이터 폴더마다 분리한 세션 로컬 이벤트 이름(고정 이름 선점과 계정 간 충돌 방지).
fn event_name() -> String {
    let base = crate::store::data_dir()
        .map(|d| d.canonicalize().unwrap_or(d))
        .map(|d| {
            let s = d.to_string_lossy().to_lowercase();
            s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
        })
        .unwrap_or_default();
    let hex = format!("{:x}", keccak256(base.as_bytes()));
    format!(r"Local\Kura.OpenWindow.{}", &hex[..16])
}

static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);

struct Event(HANDLE);

// SAFETY: 이벤트 핸들은 프로세스 전체에서 유효하고, 커널이 동시 접근을 처리한다.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn from_raw(handle: HANDLE) -> Option<Self> {
        (!handle.is_null()).then_some(Self(handle))
    }

    fn create(name: &str) -> Option<Self> {
        let name = wide(name);
        // SAFETY: name은 호출 동안 살아 있는 NUL 종료 문자열이다. 자동 재설정, 초기 상태는 꺼짐.
        let event = Self::from_raw(unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) })?;
        // 이미 다른 프로세스가 선점한 이벤트는 받아 쓰지 않는다.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return None;
        }
        Some(event)
    }

    fn open(name: &str) -> Option<Self> {
        let name = wide(name);
        // SAFETY: name은 호출 동안 살아 있는 NUL 종료 문자열이다.
        Self::from_raw(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) })
    }

    fn set(&self) -> bool {
        // SAFETY: self가 살아 있는 동안 핸들은 유효하다.
        unsafe { SetEvent(self.0) != 0 }
    }

    fn wait(&self) -> bool {
        // SAFETY: self가 살아 있는 동안 핸들은 유효하다.
        unsafe { WaitForSingleObject(self.0, INFINITE) == WAIT_OBJECT_0 }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: 이 값만 핸들을 소유하며 한 번만 닫는다.
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct Listener {
    event: Arc<Event>,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    fn start(name: &str, on_signal: impl Fn() + Send + 'static) -> Option<Self> {
        let event = Arc::new(Event::create(name)?);
        let stopping = Arc::new(AtomicBool::new(false));
        let (waiting, stop) = (event.clone(), stopping.clone());
        let thread = std::thread::spawn(move || {
            while waiting.wait() && !stop.load(Ordering::Acquire) {
                on_signal();
            }
        });
        Some(Self {
            event,
            stopping,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.event.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn signal(name: &str) -> bool {
    let Some(event) = Event::open(name) else {
        return false;
    };
    // 방금 사용자가 켠 쪽만 창을 앞으로 올릴 수 있어, 그 권한을 기존 Kura에 넘긴다.
    // SAFETY: 포인터를 받지 않는 호출이다.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    event.set()
}

/// 지갑 폴더를 잠근다. 이미 켜진 Kura가 있으면 창을 열게 하고 기다리지 않는다.
/// 로그인 자동 시작은 창을 열지 않는 실행이므로 알리지 않는다.
pub(crate) fn acquire_or_hand_off(background: bool) -> LockReport {
    let name = event_name();
    acquire_or(LockPolicy::default(), || !background && signal(&name))
}

/// 잠금과 알림을 번갈아 시도한다.
/// 기존 Kura가 켜지는 중이면 신호 받을 준비가 되는 대로 알리고, 꺼지는 중이면 잠금이 풀리는 대로 이어받는다.
fn acquire_or(policy: LockPolicy, hand_off: impl Fn() -> bool) -> LockReport {
    let start = Instant::now();
    let mut attempts = 0;
    loop {
        let last = start.elapsed() >= policy.wait;
        let mut report = acquire_with_policy(LockPolicy {
            wait: Duration::ZERO,
            poll: policy.poll,
        });
        attempts += report.attempts;
        report.attempts = attempts;
        report.elapsed = start.elapsed();
        if report.outcome != AppLockOutcome::Busy || hand_off() || last {
            return report;
        }
        std::thread::sleep(policy.poll);
    }
}

/// 다른 실행이 보낸 신호를 받아 메인 스레드에서 창을 연다.
pub(crate) fn listen(app: &tauri::AppHandle) {
    let app = app.clone();
    let name = event_name();
    let listener = Listener::start(&name, move || {
        let target = app.clone();
        // 종료할 때 메인 스레드가 이 스레드를 기다리므로 여기서는 맡기기만 한다.
        let _ = app.run_on_main_thread(move || crate::reopen(&target));
    });
    if let Ok(mut slot) = LISTENER.lock() {
        *slot = listener;
    }
}

/// 신호 받기를 끝낸다. 재시작으로 새로 뜬 Kura가 꺼지는 쪽에 창을 맡기고 물러나지 않게 한다.
pub(crate) fn stop_listening() {
    if let Ok(mut slot) = LISTENER.lock() {
        slot.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn signal_reaches_listener_until_it_stops() {
        let name = format!(r"Local\Kura.Test.{:016x}", rand::random::<u64>());
        assert!(!signal(&name));
        let (tx, rx) = mpsc::channel();
        let listener = Listener::start(&name, move || tx.send(()).unwrap()).unwrap();
        for _ in 0..2 {
            assert!(signal(&name));
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        drop(listener);
        assert!(rx.try_recv().is_err());
        assert!(!signal(&name));
    }

    #[test]
    fn existing_event_is_rejected_by_listener() {
        let name = format!(r"Local\Kura.Dup.{:016x}", rand::random::<u64>());
        let first = Event::create(&name).unwrap();
        assert!(Event::create(&name).is_none());
        drop(first);
        assert!(Event::create(&name).is_some());
    }
    // 기존 Kura가 켜지는 중이라 아직 신호를 못 받아도, 준비되면 기한을 채우지 않고 물러난다.
    #[test]
    fn busy_lock_keeps_offering_until_handed_off() {
        let _dir = crate::store::test_dir::use_temp("relaunch");
        let dir = crate::store::data_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let held = std::fs::File::create(dir.join("app.lock")).unwrap();
        held.lock().unwrap();
        let policy = |wait| LockPolicy {
            wait: Duration::from_millis(wait),
            poll: Duration::from_millis(5),
        };

        let offers = std::cell::Cell::new(0);
        let report = acquire_or(policy(60_000), || {
            offers.set(offers.get() + 1);
            offers.get() == 3
        });
        assert_eq!(report.outcome, AppLockOutcome::Busy);
        assert_eq!((offers.get(), report.attempts), (3, 3));

        let report = acquire_or(policy(0), || false);
        assert_eq!((report.outcome, report.attempts), (AppLockOutcome::Busy, 1));
    }
}
