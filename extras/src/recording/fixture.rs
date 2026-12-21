//! Check the file and the response at each recording ending.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::Image;
use bevy::prelude::UVec2;
use bevy::render::render_resource::Extent3d;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;
use bevy_remote::BrpError;
use bevy_remote::BrpResult;
use tempfile::TempDir;

pub(super) const SIZE: UVec2 = UVec2::new(320, 240);
pub(super) const ORIGINAL: &[u8] = b"existing video";
pub(super) const RED_BGRA: [u8; 4] = [36, 6, 246, 0];
pub(super) const BLUE_BGRA: [u8; 4] = [240, 20, 8, 255];

pub(super) struct Destination {
    folder:          TempDir,
    pub(super) path: PathBuf,
}

impl Destination {
    pub(super) fn new() -> BrpResult<Self> {
        let folder = TempDir::new().map_err(BrpError::internal)?;
        let path = folder.path().join("clip.mp4");
        fs::write(&path, ORIGINAL).map_err(BrpError::internal)?;
        Ok(Self { folder, path })
    }

    pub(super) fn contents(&self) -> BrpResult<Vec<u8>> {
        let files = fs::read_dir(self.folder.path())
            .map_err(BrpError::internal)?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(BrpError::internal)?;
        assert_eq!(files.len(), 1, "unexpected temporary files: {files:?}");
        fs::read(&self.path).map_err(BrpError::internal)
    }

    pub(super) fn decode(&self, index: u32, expected: [u8; 4]) -> BrpResult<()> {
        let output = Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error", "-i"])
            .arg(&self.path)
            .arg("-vf")
            .arg(format!(r"select=eq(n\,{index})"))
            .args([
                "-frames:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .output()
            .map_err(BrpError::internal)?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout.len(),
            usize::try_from(SIZE.x * SIZE.y * 3).map_err(BrpError::internal)?
        );
        let [blue, green, red, _] = expected;
        for pixel in output.stdout.as_chunks::<3>().0 {
            assert!(
                pixel
                    .iter()
                    .zip([red, green, blue])
                    .all(|(&actual, wanted)| actual.abs_diff(wanted) <= 6),
                "decoded RGB {pixel:?}, expected BGRA {expected:?}"
            );
        }
        Ok(())
    }
}

pub(super) fn solid(size: UVec2, color: [u8; 4]) -> Image {
    Image::new_fill(
        Extent3d {
            width:                 size.x,
            height:                size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &color,
        TextureFormat::Bgra8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD,
    )
}
