//! Keep ready channels from monopolizing one foreground poll. Diagnostics never
//! take a path or user text from the caller, and only the watchdog writes to disk.
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{
    OnceLock,
    atomic::{AtomicU8, Ordering},
};
use std::task::Poll;
use std::time::{Duration, Instant, SystemTime};

const SLICE: Duration = Duration::from_millis(4);
const LIMIT: usize = 64;
const STALL: Duration = Duration::from_millis(500);
const CAP: u64 = 256 * 1024;

#[derive(Default)]
pub(crate) struct Budget {
    start: Option<Instant>,
    count: usize,
}
impl Budget {
    pub(crate) async fn before_event(&mut self) {
        if self.count >= LIMIT || self.start.is_some_and(|at| at.elapsed() >= SLICE) {
            // No timer dependency. Requeue behind other ready foreground tasks.
            let mut first = true;
            std::future::poll_fn(|cx| {
                if std::mem::take(&mut first) {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
            *self = Self::default();
        }
        self.start.get_or_insert_with(Instant::now);
        self.count += 1;
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub(crate) enum Stage {
    Other,
    Navigate,
    Listing,
    Media,
    Columns,
    Shell,
    DirectoryRead,
    DirectorySort,
    DirectoryTotal,
}
static ACTIVE: AtomicU8 = AtomicU8::new(0);
static SLOW: OnceLock<flume::Sender<(Stage, Duration)>> = OnceLock::new();
impl Stage {
    pub(crate) fn enter(self) -> Guard {
        Guard {
            previous: ACTIVE.swap(self as u8, Ordering::Relaxed),
            stage: self,
            start: Instant::now(),
        }
    }
    fn current() -> Self {
        [
            Self::Other,
            Self::Navigate,
            Self::Listing,
            Self::Media,
            Self::Columns,
            Self::Shell,
            Self::DirectoryRead,
            Self::DirectorySort,
            Self::DirectoryTotal,
        ][ACTIVE.load(Ordering::Relaxed) as usize]
    }
}
pub(crate) struct Guard {
    previous: u8,
    stage: Stage,
    start: Instant,
}
impl Drop for Guard {
    fn drop(&mut self) {
        ACTIVE.store(self.previous, Ordering::Relaxed);
        report(self.stage, self.start.elapsed());
    }
}

pub(crate) fn report(stage: Stage, elapsed: Duration) {
    if elapsed >= STALL
        && let Some(tx) = SLOW.get()
    {
        let _ = tx.try_send((stage, elapsed));
    }
}

fn record(path: &Path, kind: &str, stage: Stage, elapsed: Duration) -> std::io::Result<()> {
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let line = format!("{time} {kind} {stage:?} {}ms\n", elapsed.as_millis());
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    if file.metadata()?.len() + line.len() as u64 > CAP {
        file.set_len(0)?;
    }
    file.seek(SeekFrom::End(0))?;
    file.write_all(line.as_bytes())
}

pub(crate) fn start(cx: &mut gpui::App) {
    let Some(path) = crate::paths::log_file().map(|p| p.with_file_name("ui-stalls.log")) else {
        return;
    };
    let (slow_tx, slow) = flume::bounded(32);
    if SLOW.set(slow_tx).is_err() {
        return;
    }
    let (ping, requests) = flume::bounded::<()>(1);
    let (reply, acks) = flume::bounded::<Instant>(1);
    cx.spawn(async move |_| {
        while requests.recv_async().await.is_ok() {
            if reply.try_send(Instant::now()).is_err() {
                break;
            }
        }
    })
    .detach();
    let _ = std::thread::Builder::new()
        .name("ui-watchdog".into())
        .spawn(move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let start = Instant::now();
                if ping.send(()).is_err() {
                    break;
                }
                if !wait_for_ui(&path, &acks, start, STALL) {
                    break;
                }
                for (stage, duration) in slow.try_iter().take(32) {
                    let _ = record(&path, "operation", stage, duration);
                }
            }
        });
}

fn wait_for_ui(
    path: &Path,
    acks: &flume::Receiver<Instant>,
    start: Instant,
    timeout: Duration,
) -> bool {
    match acks.recv_timeout(timeout) {
        Ok(at) if at.duration_since(start) >= timeout => {
            let _ = record(path, "resumed", Stage::Other, at.duration_since(start));
        }
        Ok(_) => {}
        Err(flume::RecvTimeoutError::Disconnected) => return false,
        Err(flume::RecvTimeoutError::Timeout) => {
            let stage = Stage::current();
            let _ = record(path, "waiting", stage, start.elapsed());
            let Ok(at) = acks.recv() else { return false };
            let _ = record(path, "resumed", stage, at.duration_since(start));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ready_burst_yields_and_resumes_in_order() {
        let mut budget = Budget::default();
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let mut n = 0;
        let mut task = std::pin::pin!(async {
            for _ in 0..=LIMIT {
                budget.before_event().await;
                n += 1;
            }
            n
        });
        assert!(task.as_mut().poll(&mut cx).is_pending());
        loop {
            if let Poll::Ready(done) = task.as_mut().poll(&mut cx) {
                assert_eq!(done, LIMIT + 1);
                break;
            }
        }
    }
    #[test]
    fn slow_batch_yields_before_count_limit() {
        let mut budget = Budget {
            start: Some(Instant::now() - SLICE),
            count: 1,
        };
        let mut task = std::pin::pin!(budget.before_event());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(task.as_mut().poll(&mut cx).is_pending());
        assert!(task.as_mut().poll(&mut cx).is_ready());
    }
    #[test]
    fn stalled_then_resumed_ui_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let (tx, rx) = flume::bounded(1);
        let start = Instant::now();
        let log_path = path.clone();
        let responder = std::thread::spawn(move || {
            while !log_path.exists() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
            tx.send(Instant::now()).unwrap();
        });
        assert!(wait_for_ui(&path, &rx, start, STALL));
        responder.join().unwrap();
        let log = std::fs::read_to_string(path).unwrap();
        assert!(log.contains(" waiting ") && log.contains(" resumed "));
    }
    #[test]
    fn diagnostic_file_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("log");
        std::fs::write(&file, vec![0; CAP as usize]).unwrap();
        record(&file, "operation", Stage::Columns, STALL).unwrap();
        let line = std::fs::read_to_string(file).unwrap();
        assert!(line.ends_with("operation Columns 500ms\n"));
        assert!(line.len() < 100);
    }
}
