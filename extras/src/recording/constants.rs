//! Timing, queue limits and video encoding policy.

use std::num::NonZeroU32;
use std::time::Duration;

pub(super) const MAX_FPS: u32 = 120;
pub(super) const MAX_SECONDS: u32 = 600;

// Limit the captures that wait for GPU readback or an earlier capture.
pub(super) const PENDING_LIMIT: usize = 6;
// Stop new requests when this many frames await their first encoder write.
pub(super) const WRITER_LIMIT: usize = 3;
// A flush can send all pending captures while the writer holds three frames.
// Reserve one more slot for Finish so try_send always has room.
pub(super) const CHANNEL_CAPACITY: usize = PENDING_LIMIT + WRITER_LIMIT + 1;
pub(super) const DRAIN_LIMIT: Duration = Duration::from_secs(3);
pub(super) const SHUTDOWN_LIMIT: Duration = Duration::from_secs(3);
pub(super) const FINISH_LIMIT: Duration = Duration::from_secs(30);
pub(super) const PROBE_LIMIT: Duration = Duration::from_secs(2);
pub(super) const EXIT_CHECK: Duration = Duration::from_millis(10);
pub(super) const FRAME_RECEIVE_INTERVAL: Duration = Duration::from_millis(100);
pub(super) const ERROR_TAIL_BYTES: u64 = 4096;
#[cfg(target_os = "macos")]
pub(super) const QUALITY_ARGS: &[&str] = &["-q:v", "65"];
#[cfg(not(target_os = "macos"))]
pub(super) const QUALITY_ARGS: &[&str] = &["-preset", "veryfast", "-crf", "20"];
#[cfg(target_os = "macos")]
pub(super) const ENCODER: &str = "h264_videotoolbox";
#[cfg(not(target_os = "macos"))]
pub(super) const ENCODER: &str = "libx264";

pub(super) const fn sixty() -> NonZeroU32 {
    match NonZeroU32::new(60) {
        Some(value) => value,
        None => NonZeroU32::MIN,
    }
}
