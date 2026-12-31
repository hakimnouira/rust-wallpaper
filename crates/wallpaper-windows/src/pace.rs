//! Bounded DWM compositor clock pacing (inspired by DeskGlaze's `src/pace.rs`).
//!
//! Uses `DCompositionWaitForCompositorClock` from `dcomp.dll` on Windows 11 with a hard
//! `40 ms` timeout so a stalled or powered-off compositor never freezes animations. On
//! Windows 10 (or when unavailable), falls back to `DwmFlush()` on a bounded single-slot
//! worker thread that discards stale replies instead of blocking or replaying late frames.

use std::sync::{
    mpsc::{sync_channel, SyncSender},
    OnceLock,
};
use std::time::{Duration, Instant};

const COMPOSITOR_TIMEOUT: Duration = Duration::from_millis(40);
const FALLBACK_FRAME: Duration = Duration::from_millis(16);

#[cfg(windows)]
type CompositorWaitFn = unsafe extern "system" fn(u32, *const core::ffi::c_void, u32) -> u32;

#[cfg(windows)]
#[link(name = "dwmapi")]
extern "system" {
    fn DwmFlush() -> i32;
}

type FlushRequest = (Instant, SyncSender<bool>);

fn request_with_timeout(queue: &SyncSender<FlushRequest>, limit: Duration) -> bool {
    let (tx, rx) = sync_channel(1);
    queue.try_send((Instant::now(), tx)).is_ok() && rx.recv_timeout(limit).unwrap_or(false)
}

#[cfg(windows)]
fn dwm_flush_bounded() -> bool {
    static QUEUE: OnceLock<Option<SyncSender<FlushRequest>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = sync_channel::<FlushRequest>(1);
        std::thread::Builder::new()
            .name("rw-dwm-wait".into())
            .spawn(move || {
                for (start, reply) in rx {
                    if start.elapsed() < COMPOSITOR_TIMEOUT {
                        let ok = unsafe { DwmFlush() >= 0 };
                        let _ = reply.send(ok);
                    }
                }
            })
            .ok()?;
        Some(tx)
    });
    queue
        .as_ref()
        .is_some_and(|q| request_with_timeout(q, COMPOSITOR_TIMEOUT))
}

/// Waits for one DWM compositor tick with a hard 40 ms cap.
/// Falls back to a short sleep if the compositor is stalled, asleep, or unavailable.
#[cfg(windows)]
pub fn wait_compositor_tick() {
    static CLOCK: OnceLock<Option<CompositorWaitFn>> = OnceLock::new();
    let clock = CLOCK.get_or_init(|| unsafe {
        use windows::core::{s, w};
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let module = LoadLibraryW(w!("dcomp.dll")).ok()?;
        let sym = GetProcAddress(module, s!("DCompositionWaitForCompositorClock"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            CompositorWaitFn,
        >(sym))
    });

    let start = Instant::now();
    let ok = match clock {
        Some(wait_fn) => unsafe {
            wait_fn(0, core::ptr::null(), COMPOSITOR_TIMEOUT.as_millis() as u32) == 0
        },
        None => dwm_flush_bounded(),
    };

    if !ok {
        if let Some(left) = FALLBACK_FRAME.checked_sub(start.elapsed()) {
            std::thread::sleep(left);
        }
    }
}

#[cfg(not(windows))]
pub fn wait_compositor_tick() {
    std::thread::sleep(FALLBACK_FRAME);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_compositor_does_not_block_or_replay_late_frames() {
        let (tx, rx) = sync_channel(1);
        assert!(!request_with_timeout(&tx, Duration::from_millis(1)));
        assert!(!request_with_timeout(&tx, COMPOSITOR_TIMEOUT)); // queue full, must not block
        let (_, late) = rx.recv().unwrap();
        assert!(late.send(true).is_err());
        std::thread::scope(|s| {
            s.spawn(move || rx.recv().unwrap().1.send(true).unwrap());
            assert!(request_with_timeout(&tx, Duration::from_secs(2)));
        });
    }
}
