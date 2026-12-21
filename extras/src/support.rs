//! Shared native capture support.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use tempfile::NamedTempFile;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct FrameStamp(u64);

impl FrameStamp {
    pub(super) const fn next(self) -> Self { Self(self.0.wrapping_add(1)) }
}

/// Create a file beside its destination. Publication preserves its normal creation mode.
pub(super) fn temporary_capture(folder: &Path) -> std::io::Result<NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".brp-capture-");
    #[cfg(unix)]
    {
        // The OS applies the process umask at creation.
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    builder.tempfile_in(folder)
}
