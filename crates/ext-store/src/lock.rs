use crate::store::{Result, error};
use std::{
    fs::{self, File, TryLockError},
    path::Path,
    time::{Duration, Instant},
};

const LOCK_WAIT: Duration = Duration::from_secs(5);
pub const LOCK_FILE: &str = ".lock";

pub(crate) struct StoreLock(File);

impl StoreLock {
    pub(crate) fn acquire(root: &Path) -> Result<Self> {
        fs::create_dir_all(root).map_err(|_| error("the store files could not be saved"))?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(LOCK_FILE))
            .map_err(|_| error("the store files could not be saved"))?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self(file)),
                Err(TryLockError::WouldBlock) if started.elapsed() < LOCK_WAIT => std::thread::sleep(Duration::from_millis(20)),
                Err(TryLockError::WouldBlock) => return Err(error("another app is changing plugins; try again")),
                Err(TryLockError::Error(_)) => return Err(error("the store files could not be saved")),
            }
        }
    }
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
