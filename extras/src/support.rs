//! Shared native capture support.

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct FrameStamp(u64);

impl FrameStamp {
    pub(super) const fn next(self) -> Self { Self(self.0.wrapping_add(1)) }
}
