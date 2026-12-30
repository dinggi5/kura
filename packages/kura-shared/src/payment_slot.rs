// 모든 참여자가 같은 inode를 잠그도록 잠금 파일은 교체하거나 삭제하지 않는다.

use crate::RemoveOutcome;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const LOCK: &str = "payment_request.lock";
const REQUEST: &str = "payment_request.json";

#[derive(Debug)]
pub enum SlotError {
    Busy,
    Io(io::Error),
}

impl std::fmt::Display for SlotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("결제 요청을 처리 중입니다"),
            Self::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for SlotError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Busy => None,
            Self::Io(e) => Some(e),
        }
    }
}

#[must_use]
#[derive(Debug)]
pub struct PaymentSlot {
    dir: PathBuf,
    lock: File,
    // 같은 잠금을 여러 스레드가 공유하면 확인과 삭제 사이에 요청이 바뀔 수 있다.
    _exclusive: std::marker::PhantomData<std::cell::Cell<()>>,
}

impl Drop for PaymentSlot {
    fn drop(&mut self) {
        // 자식 프로세스가 파일을 잠시 물려받아도 마지막 핸들이 닫힐 때까지 기다리지 않는다.
        let _ = self.lock.unlock();
    }
}

impl PaymentSlot {
    fn open_lock(dir: &Path) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(dir.join(LOCK))
    }

    fn locked(dir: &Path, lock: File) -> Self {
        Self {
            dir: dir.to_owned(),
            lock,
            _exclusive: std::marker::PhantomData,
        }
    }

    pub fn acquire(dir: &Path) -> io::Result<Self> {
        let lock = Self::open_lock(dir)?;
        lock.lock()?;
        Ok(Self::locked(dir, lock))
    }

    pub fn acquire_timeout(dir: &Path, timeout: Duration) -> Result<Self, SlotError> {
        let start = Instant::now();
        let lock = Self::open_lock(dir).map_err(SlotError::Io)?;
        loop {
            // 기한이 지난 뒤에도 한 번은 잠금을 시도해야 마지막 대기 중 풀린 잠금을 놓치지 않는다.
            let expired = start.elapsed() >= timeout;
            match lock.try_lock() {
                Ok(()) => return Ok(Self::locked(dir, lock)),
                Err(TryLockError::Error(e)) => return Err(SlotError::Io(e)),
                Err(TryLockError::WouldBlock) if expired => return Err(SlotError::Busy),
                Err(TryLockError::WouldBlock) => {}
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            std::thread::sleep(remaining.min(Duration::from_millis(5)));
        }
    }

    pub fn try_acquire(dir: &Path) -> Result<Self, SlotError> {
        Self::acquire_timeout(dir, Duration::ZERO)
    }

    pub fn request_path_in(dir: &Path) -> PathBuf {
        dir.join(REQUEST)
    }

    pub fn request_path(&self) -> PathBuf {
        Self::request_path_in(&self.dir)
    }

    pub fn claim(&self, prepared_tmp: &Path) -> io::Result<()> {
        fs::hard_link(prepared_tmp, self.request_path())
    }

    fn read_bytes(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.request_path()) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn read_raw(&self) -> io::Result<Option<String>> {
        self.read_bytes()?
            .map(|bytes| {
                String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
            })
            .transpose()
    }

    pub fn pending_id(&self) -> io::Result<Option<String>> {
        self.read_bytes()?.as_deref().map(parse_id).transpose()
    }

    pub fn remove_if_mine(&self, id: &str) -> RemoveOutcome {
        match self.pending_id() {
            Ok(None) => RemoveOutcome::Absent,
            Ok(Some(found)) if found != id => RemoveOutcome::OtherRequest,
            Ok(Some(_)) => match fs::remove_file(self.request_path()) {
                Ok(()) => RemoveOutcome::Removed,
                Err(_) => RemoveOutcome::IoError,
            },
            Err(_) => RemoveOutcome::IoError,
        }
    }

    pub fn touch_if_mine(&self, id: &str) -> io::Result<bool> {
        if self.pending_id()?.as_deref() != Some(id) {
            return Ok(false);
        }
        File::options()
            .write(true)
            .open(self.request_path())?
            .set_modified(SystemTime::now())?;
        Ok(true)
    }

    pub fn quarantine_if_corrupt(&self, broken_name: &str) -> io::Result<bool> {
        let Some(bytes) = self.read_bytes()? else {
            return Ok(false);
        };
        if parse_id(&bytes).is_ok() {
            return Ok(false);
        }
        // 격리 대상이 잠금 파일이나 기존 보관 파일을 덮어쓰지 않도록 한다.
        if Path::new(broken_name).file_name() != Some(broken_name.as_ref())
            || matches!(broken_name, LOCK | REQUEST)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let dest = self.dir.join(broken_name);
        match dest.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        }
        crate::rename_atomic(self.request_path().as_path(), &dest)?;
        Ok(true)
    }
}

fn parse_id(bytes: &[u8]) -> io::Result<String> {
    // 중복 id나 배열을 정상 요청으로 오인하면 다른 요청을 삭제할 수 있다.
    #[derive(serde::Deserialize)]
    struct Request {
        id: String,
    }
    let text = std::str::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
    if !text.trim_start().starts_with('{') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let req: Request = serde_json::from_str(text).map_err(|_| io::ErrorKind::InvalidData)?;
    if req.id.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(req.id)
}
