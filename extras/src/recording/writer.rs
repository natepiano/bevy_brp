//! Own the encoder, its input pipe and the unpublished MP4 on one thread.

use std::fs::File;
use std::io::Error;
use std::io::ErrorKind;
use std::io::Read;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;
use std::num::NonZeroU32;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Child;
use std::process::ChildStdin;
use std::process::Command;
use std::process::ExitStatus;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;
use std::time::Instant;

use bevy::prelude::Image;
use bevy::prelude::UVec2;
use bevy::render::render_resource::TextureFormat;
use bevy_remote::BrpError;
use bevy_remote::BrpResult;
use serde_json::json;
use tempfile::TempPath;

use super::constants::ENCODER;
use super::constants::ERROR_TAIL_BYTES;
use super::constants::EXIT_CHECK;
use super::constants::FRAME_RECEIVE_INTERVAL;
use super::constants::PROBE_LIMIT;
use super::constants::QUALITY_ARGS;
use super::session;
use super::session::StopReason;
use crate::constants::RESPONSE_BYTES_FIELD;
use crate::constants::RESPONSE_DURATION_FIELD;
use crate::constants::RESPONSE_FRAMES_FIELD;
use crate::constants::RESPONSE_PATH_FIELD;
use crate::constants::RESPONSE_REPEATED_FRAMES_FIELD;
use crate::constants::RESPONSE_STOP_REASON_FIELD;

pub(super) enum Work {
    Frame(PendingWrite),
    Finish(StopReason, Duration),
}

pub(super) struct PendingWrite {
    pub(super) tick:   u128,
    pub(super) image:  Box<Image>,
    pub(super) permit: Arc<()>,
}

#[derive(Default)]
enum Process {
    #[default]
    Starting,
    Running(Child),
    Cancelled,
    Published,
}

#[derive(Clone, Default)]
pub(super) struct Control(Arc<Mutex<Job>>);

#[derive(Default)]
struct Job {
    process:  Process,
    deadline: Deadline,
}

#[derive(Default)]
enum Deadline {
    #[default]
    Recording,
    FinishBy(Instant),
}

impl Deadline {
    fn passed(&self) -> bool { matches!(self, Self::FinishBy(end) if Instant::now() >= *end) }
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, Job> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn limit(&self, duration: Duration) {
        let mut job = self.lock();
        let end = Instant::now() + duration;
        if !matches!(job.deadline, Deadline::FinishBy(previous) if previous <= end) {
            job.deadline = Deadline::FinishBy(end);
        }
    }

    pub(super) fn expire(&self) -> bool {
        if !self.lock().deadline.passed() {
            return false;
        }
        self.cancel()
    }

    fn attach(&self, mut child: Child) -> BrpResult<()> {
        {
            let mut job = self.lock();
            if matches!(job.process, Process::Starting) {
                job.process = Process::Running(child);
                drop(job);
                return Ok(());
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Err(timeout_error())
    }

    fn status(&self) -> BrpResult<Option<ExitStatus>> {
        match &mut self.lock().process {
            Process::Running(child) => child.try_wait().map_err(BrpError::internal),
            _ => Err(timeout_error()),
        }
    }

    /// Return false when the writer already published the file. Its result follows.
    pub(super) fn cancel(&self) -> bool {
        let child = {
            let mut job = self.lock();
            if matches!(job.process, Process::Published) {
                return false;
            }
            std::mem::replace(&mut job.process, Process::Cancelled)
        };
        if let Process::Running(child) = child {
            terminate(child);
        }
        true
    }

    // Hold the lock during the rename. A cancel then runs before it or after it.
    fn publish(&self, temporary: TempPath, path: &Path) -> BrpResult<()> {
        let mut job = self.lock();
        if matches!(job.process, Process::Cancelled) || job.deadline.passed() {
            return Err(timeout_error());
        }
        temporary.persist(path).map_err(BrpError::internal)?;
        job.process = Process::Published;
        drop(job);
        Ok(())
    }
}

struct Completed {
    reason:  StopReason,
    frames:  u128,
    repeats: u128,
}
struct WrittenFrame {
    tick:  u128,
    image: Box<Image>,
}

impl PendingWrite {
    fn write_once(self, encoder: &mut Encoder) -> BrpResult<WrittenFrame> {
        if self.image.texture_descriptor.format != encoder.format {
            return Err(BrpError::internal(format!(
                "Recording texture format changed to {:?}",
                self.image.texture_descriptor.format
            )));
        }
        encoder.write_until(&self.image, self.tick + 1)?;
        drop(self.permit);
        Ok(WrittenFrame {
            tick:  self.tick,
            image: self.image,
        })
    }
}

impl WrittenFrame {
    fn repeat_until(&self, encoder: &mut Encoder, end: u128) -> BrpResult<()> {
        let (count, repeats) = session::frame_span(self.tick, end);
        encoder.write_until(&self.image, self.tick + count)?;
        encoder.repeats += repeats;
        Ok(())
    }
}

struct Encoder {
    control: Control,
    input:   ChildStdin,
    errors:  File,
    format:  TextureFormat,
    frames:  u128,
    repeats: u128,
}

impl Encoder {
    fn open(command: &mut Command, format: TextureFormat, control: Control) -> BrpResult<Self> {
        let errors = tempfile::tempfile().map_err(BrpError::internal)?;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(errors.try_clone().map_err(BrpError::internal)?)
            .spawn()
            .map_err(spawn_error)?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| BrpError::internal("Missing ffmpeg input"))?;
        control.attach(child)?;
        Ok(Self {
            control,
            input,
            errors,
            format,
            frames: 0,
            repeats: 0,
        })
    }

    fn write_until(&mut self, image: &Image, end: u128) -> BrpResult<()> {
        let bytes = image
            .data
            .as_deref()
            .ok_or_else(|| BrpError::internal("Missing screenshot pixels"))?;
        for _ in self.frames..end {
            self.input.write_all(bytes).map_err(BrpError::internal)?;
            self.frames += 1;
        }
        Ok(())
    }

    fn finish(mut self, result: BrpResult<StopReason>) -> BrpResult<Completed> {
        drop(self.input);
        let status = loop {
            if let Some(status) = self.control.status()? {
                break status;
            }
            std::thread::park_timeout(EXIT_CHECK);
        };
        if !status.success() || result.is_err() {
            let detail =
                result.map_or_else(|error| error.message, |_| "Encoder exited early".into());
            return Err(BrpError::internal(format!(
                "ffmpeg stopped ({status}): {detail}. {}",
                error_tail(&mut self.errors)?
            )));
        }
        Ok(Completed {
            reason:  result?,
            frames:  self.frames,
            repeats: self.repeats,
        })
    }
}

fn terminate(mut child: Child) {
    let _ = child.kill();
    // Reap the child outside the app frame.
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = child.wait();
    });
}

pub(super) fn timeout_error() -> BrpError {
    BrpError::internal("ffmpeg did not finish before the recording deadline")
}

fn error_tail(file: &mut File) -> BrpResult<String> {
    let length = file.metadata().map_err(BrpError::internal)?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(ERROR_TAIL_BYTES)))
        .map_err(BrpError::internal)?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).map_err(BrpError::internal)?;
    Ok(String::from_utf8_lossy(&tail).into_owned())
}

fn probe_status(mut child: Child, limit: Duration) -> BrpResult<ExitStatus> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(BrpError::internal)? {
            return Ok(status);
        }
        if started.elapsed() >= limit {
            terminate(child);
            return Err(BrpError::internal("ffmpeg encoder check timed out"));
        }
        std::thread::park_timeout(EXIT_CHECK);
    }
}

fn spawn_error(error: Error) -> BrpError {
    if error.kind() == ErrorKind::NotFound {
        return BrpError::internal(
            "Cannot find ffmpeg. Install ffmpeg on the computer that runs the app, \
             make sure that it is on PATH, then call start_recording again.",
        );
    }
    BrpError::internal(format!("Cannot run ffmpeg: {error}"))
}

pub(super) fn check_encoder() -> BrpResult<()> { probe_encoder(&mut Command::new("ffmpeg")) }

fn probe_encoder(command: &mut Command) -> BrpResult<()> {
    let mut list = tempfile::tempfile().map_err(BrpError::internal)?;
    let mut errors = tempfile::tempfile().map_err(BrpError::internal)?;
    let child = command
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stdout(list.try_clone().map_err(BrpError::internal)?)
        .stderr(errors.try_clone().map_err(BrpError::internal)?)
        .spawn()
        .map_err(spawn_error)?;
    let status = probe_status(child, PROBE_LIMIT)?;
    list.rewind().map_err(BrpError::internal)?;
    let mut output = String::new();
    list.read_to_string(&mut output)
        .map_err(BrpError::internal)?;
    if !status.success()
        || !output
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(ENCODER))
    {
        return Err(BrpError::internal(format!(
            "ffmpeg requires the {ENCODER} encoder. {}",
            error_tail(&mut errors)?
        )));
    }
    Ok(())
}

pub(super) const fn padded(size: UVec2) -> UVec2 {
    UVec2::new(size.x.next_multiple_of(2), size.y.next_multiple_of(2))
}

fn command(size: UVec2, fps: NonZeroU32, format: TextureFormat) -> BrpResult<Command> {
    let pixels = match format {
        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => "bgr0",
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => "rgb0",
        _ => {
            return Err(BrpError::internal(format!(
                "Unsupported recording texture format {format:?}"
            )));
        },
    };
    let output = padded(size);
    let mut command = Command::new("ffmpeg");
    command
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pixel_format",
            pixels,
            "-video_size",
        ])
        .arg(format!("{}x{}", size.x, size.y))
        .arg("-framerate")
        .arg(fps.to_string())
        .args(["-i", "pipe:0", "-an", "-vf"])
        .arg(format!(
            "pad={}:{}:0:0,scale=out_color_matrix=bt709:out_range=tv",
            output.x, output.y
        ))
        .args(["-c:v", ENCODER]);
    command.args(QUALITY_ARGS);
    command.args([
        "-pix_fmt",
        "yuv420p",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
        "-movflags",
        "+faststart",
        "-f",
        "mp4",
    ]);
    Ok(command)
}

fn temporary_video(folder: &Path) -> BrpResult<TempPath> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".brp-capture-");
    #[cfg(unix)]
    {
        // The OS applies the process umask at creation.
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    builder
        .tempfile_in(folder)
        .map(tempfile::NamedTempFile::into_temp_path)
        .map_err(BrpError::internal)
}

fn stream(
    encoder: &mut Encoder,
    mut last: WrittenFrame,
    origin: u128,
    fps: NonZeroU32,
    frames: &Receiver<Work>,
) -> BrpResult<StopReason> {
    loop {
        if encoder.control.status()?.is_some() {
            return Ok(StopReason::EncoderExited);
        }
        match frames.recv_timeout(FRAME_RECEIVE_INTERVAL) {
            Ok(Work::Frame(mut next)) => {
                next.tick = next.tick.saturating_sub(origin);
                last.repeat_until(encoder, next.tick)?;
                if next.image.size() != last.image.size() {
                    return Ok(StopReason::WindowResized);
                }
                last = next.write_once(encoder)?;
            },
            Ok(Work::Finish(reason, elapsed)) => {
                last.repeat_until(
                    encoder,
                    session::frame_count(elapsed, fps).saturating_sub(origin),
                )?;
                return Ok(reason);
            },
            Err(RecvTimeoutError::Timeout) => {},
            Err(RecvTimeoutError::Disconnected) => {
                return Err(BrpError::internal("Recording channel closed"));
            },
        }
    }
}

pub(super) fn record(
    path: &Path,
    control: &Control,
    size: UVec2,
    fps: NonZeroU32,
    frames: &Receiver<Work>,
) -> BrpResult {
    let folder = path
        .parent()
        .ok_or_else(|| BrpError::internal("Missing recording folder"))?;
    let temporary = temporary_video(folder)?;
    let mut first = match frames.recv() {
        Ok(Work::Frame(first)) => first,
        Ok(Work::Finish(reason, _)) => {
            return Err(BrpError::internal(format!(
                "Recording stopped before the first capture ({})",
                json!(reason)
            )));
        },
        Err(error) => return Err(BrpError::internal(error)),
    };
    let origin = first.tick;
    first.tick = 0;
    if first.image.size() != size {
        return Err(BrpError::internal(
            "Window size changed before the first capture",
        ));
    }
    let format = first.image.texture_descriptor.format;
    let mut encoder = Encoder::open(
        command(size, fps, format)?.arg(&temporary),
        format,
        control.clone(),
    )?;
    let result = first
        .write_once(&mut encoder)
        .and_then(|last| stream(&mut encoder, last, origin, fps, frames));
    let completed = encoder.finish(result)?;
    let bytes = temporary.metadata().map_err(BrpError::internal)?.len();
    if completed.frames == 0 || bytes == 0 {
        return Err(BrpError::internal("ffmpeg produced an empty recording"));
    }
    control.publish(temporary, path)?;
    recording_result(path, fps, completed, bytes)
}

fn recording_result(path: &Path, fps: NonZeroU32, completed: Completed, bytes: u64) -> BrpResult {
    let Completed {
        reason,
        frames,
        repeats,
    } = completed;
    let duration = Duration::from_nanos(
        u64::try_from(frames * 1_000_000_000 / u128::from(fps.get()))
            .map_err(BrpError::internal)?,
    );
    Ok(json!({
        RESPONSE_PATH_FIELD: path.to_string_lossy(),
        RESPONSE_DURATION_FIELD: duration.as_secs_f64(),
        RESPONSE_FRAMES_FIELD: frames,
        RESPONSE_REPEATED_FRAMES_FIELD: repeats,
        RESPONSE_BYTES_FIELD: bytes,
        RESPONSE_STOP_REASON_FIELD: reason,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use bevy::ecs::system::RunSystemOnce;
    use bevy::prelude::World;

    use super::*;
    use crate::recording::constants::CHANNEL_CAPACITY;
    use crate::recording::constants::sixty;
    use crate::recording::fixture::*;
    use crate::recording::session::Recorder;
    use crate::recording::session::RecordingState;
    use crate::recording::session::stop;
    use crate::recording::writer;

    #[cfg(unix)]
    #[test]
    fn recording_result_accepts_a_non_utf8_path() -> BrpResult<()> {
        use std::os::unix::ffi::OsStrExt;

        let path = Path::new(std::ffi::OsStr::from_bytes(b"/\xff/clip.mp4"));
        let completed = Completed {
            reason:  StopReason::Requested,
            frames:  1,
            repeats: 0,
        };
        assert_eq!(
            recording_result(path, sixty(), completed, 1)?["path"],
            "/\u{fffd}/clip.mp4"
        );
        Ok(())
    }

    #[test]
    fn missing_ffmpeg_reports_installation_steps() -> BrpResult<()> {
        let folder = tempfile::TempDir::new().map_err(BrpError::internal)?;
        let error = probe_encoder(&mut Command::new(folder.path().join("ffmpeg")))
            .err()
            .ok_or_else(|| BrpError::internal("The missing program ran"))?;
        assert_eq!(
            error.message,
            "Cannot find ffmpeg. Install ffmpeg on the computer that runs the app, \
             make sure that it is on PATH, then call start_recording again."
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn published_video_uses_the_normal_file_mode_and_cannot_expire() -> BrpResult<()> {
        let folder = tempfile::TempDir::new().map_err(BrpError::internal)?;
        let reference = folder.path().join("ordinary");
        std::fs::write(&reference, b"ordinary").map_err(BrpError::internal)?;
        let destination = folder.path().join("clip.mp4");
        let control = Control::default();
        control.limit(Duration::from_secs(60));
        control.publish(temporary_video(folder.path())?, &destination)?;
        control.limit(Duration::ZERO);
        assert!(!control.expire());
        assert_eq!(
            destination
                .metadata()
                .map_err(BrpError::internal)?
                .permissions()
                .mode(),
            reference
                .metadata()
                .map_err(BrpError::internal)?
                .permissions()
                .mode()
        );
        Ok(())
    }

    #[test]
    fn keeps_input_pixels_and_pads_odd_dimensions_for_chroma() -> BrpResult<()> {
        for (format, pixels) in [
            (TextureFormat::Bgra8UnormSrgb, "bgr0"),
            (TextureFormat::Rgba8Unorm, "rgb0"),
        ] {
            let command = command(UVec2::new(641, 479), sixty(), format)?;
            let args = command.get_args().collect::<Vec<_>>();
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["-pixel_format", pixels])
            );
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["-video_size", "641x479"])
            );
            assert!(
                args.iter()
                    .any(|arg| arg.to_string_lossy().starts_with("pad=642:480:"))
            );
            assert!(args.windows(2).any(|pair| pair == ["-pix_fmt", "yuv420p"]));
        }
        Ok(())
    }
    fn frame(tick: u128, image: Image) -> Work {
        Work::Frame(PendingWrite {
            tick,
            image: Box::new(image),
            permit: Arc::new(()),
        })
    }

    fn record(
        destination: &Destination,
        size: UVec2,
        work: impl IntoIterator<Item = Work>,
    ) -> BrpResult {
        let (sender, receiver) = mpsc::sync_channel(CHANNEL_CAPACITY);
        for item in work {
            sender.try_send(item).map_err(BrpError::internal)?;
        }
        drop(sender);
        let result = writer::record(
            &destination.path,
            &Control::default(),
            size,
            sixty(),
            &receiver,
        );
        let mut world = World::new();
        world.init_resource::<RecordingState>();
        world.resource_mut::<RecordingState>().recorder = Recorder::Finished(result);
        let response = world
            .run_system_once_with(stop, None)
            .map_err(BrpError::internal)?;
        assert!(matches!(
            world.resource::<RecordingState>().recorder,
            Recorder::Idle
        ));
        response?.ok_or_else(|| {
            BrpError::internal("stop_recording did not deliver the completed result")
        })
    }

    #[test]
    fn stop_before_the_first_capture_keeps_the_existing_file() -> BrpResult<()> {
        for reason in [
            StopReason::Requested,
            StopReason::MaxSeconds,
            StopReason::WindowResized,
        ] {
            let destination = Destination::new()?;
            let result = record(&destination, SIZE, [Work::Finish(reason, Duration::ZERO)]);
            assert!(
                matches!(&result, Err(error) if error.message.contains("before the first capture")),
                "{result:?}"
            );
            let name = json!(reason);
            assert!(
                matches!(&result, Err(error) if error.message.contains(name.as_str().ok_or_else(|| BrpError::internal("missing reason"))?))
            );
            assert_eq!(destination.contents()?, ORIGINAL);
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires ffmpeg"]
    fn publishes_the_captured_colors_and_repeats_until_stop_or_resize() -> BrpResult<()> {
        for (origin, ending, reason) in [
            (
                0,
                Work::Finish(StopReason::Requested, Duration::from_millis(80)),
                "requested",
            ),
            (0, frame(5, solid(SIZE * 2, RED_BGRA)), "window_resized"),
            (
                3,
                Work::Finish(StopReason::MaxSeconds, Duration::from_millis(130)),
                "max_seconds",
            ),
        ] {
            let destination = Destination::new()?;
            let result = record(
                &destination,
                SIZE,
                [
                    frame(origin, solid(SIZE, RED_BGRA)),
                    frame(origin + 3, solid(SIZE, BLUE_BGRA)),
                    ending,
                ],
            )?;
            let bytes = destination.contents()?;
            assert_ne!(bytes, ORIGINAL);
            assert_eq!(result["path"], json!(destination.path));
            assert_eq!(result["bytes"], bytes.len());
            assert_eq!(result["frames"], 5);
            assert_eq!(result["repeated_frames"], 3);
            assert_eq!(result["stop_reason"], reason);
            destination.decode(2, RED_BGRA)?;
            destination.decode(4, BLUE_BGRA)?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires ffmpeg"]
    fn early_encoder_exit_reports_ffmpeg_text_and_keeps_the_existing_file() -> BrpResult<()> {
        let destination = Destination::new()?;
        // Force ffmpeg to reject the raw stream before it reads the large pipe write.
        let mut image = solid(SIZE * 4, RED_BGRA);
        image.texture_descriptor.size.width = 0;
        let result = record(&destination, image.size(), [frame(0, image)]);
        let error = result
            .err()
            .ok_or_else(|| BrpError::internal("ffmpeg accepted zero width"))?;
        assert!(
            error.message.contains("ffmpeg stopped"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("0x960") || error.message.contains("Invalid argument"),
            "{}",
            error.message
        );
        assert_eq!(destination.contents()?, ORIGINAL);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_stalled_encoder_cannot_keep_the_pipe_open_or_publish_after_timeout() -> BrpResult<()> {
        let limit = Duration::from_millis(50);
        let control = Control::default();
        let mut encoder = Encoder::open(
            Command::new("sleep").arg("5"),
            TextureFormat::Bgra8UnormSrgb,
            control.clone(),
        )?;
        let image = solid(SIZE * 4, RED_BGRA);
        let (sent, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let written = encoder
                .write_until(&image, 1)
                .map(|()| StopReason::Requested);
            let _ = sent.send(encoder.finish(written));
        });
        control.limit(limit);
        assert!(matches!(
            result.recv_timeout(limit),
            Err(RecvTimeoutError::Timeout)
        ));
        assert!(control.expire());
        let completion = result
            .recv_timeout(Duration::from_secs(2))
            .map_err(BrpError::internal)?;
        worker
            .join()
            .map_err(|_| BrpError::internal("Writer failed"))?;
        assert!(
            matches!(completion, Err(error) if error.message.contains("ffmpeg did not finish"))
        );
        let destination = Destination::new()?;
        let temporary = temporary_video(
            destination
                .path
                .parent()
                .ok_or_else(|| BrpError::internal("Missing folder"))?,
        )?;
        assert!(control.publish(temporary, &destination.path).is_err());
        assert_eq!(destination.contents()?, ORIGINAL);
        let probe = Command::new("sleep")
            .arg("5")
            .spawn()
            .map_err(BrpError::internal)?;
        assert!(
            matches!(probe_status(probe, limit), Err(error) if error.message.contains("timed out"))
        );
        Ok(())
    }
}
