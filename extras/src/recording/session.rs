//! Capture scheduling and the lifetime of a recording.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::SyncSender;
use std::sync::mpsc::TryRecvError;
#[cfg(test)]
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

use bevy::prelude::*;
use bevy::render::view::screenshot::Capturing;
use bevy::render::view::screenshot::Screenshot;
use bevy::render::view::screenshot::ScreenshotCaptured;
use bevy::window::PrimaryWindow;
use bevy_remote::BrpError;
use bevy_remote::BrpResult;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use super::constants::CHANNEL_CAPACITY;
use super::constants::DRAIN_LIMIT;
use super::constants::ENCODER;
use super::constants::FINISH_LIMIT;
use super::constants::PENDING_LIMIT;
use super::constants::SHUTDOWN_LIMIT;
use super::constants::WRITER_LIMIT;
use super::request::Request;
use super::writer;
use super::writer::Control;
use super::writer::PendingWrite;
use super::writer::Work;
use crate::brp_request;
use crate::constants::RESPONSE_ENCODER_FIELD;
use crate::constants::RESPONSE_FPS_FIELD;
use crate::constants::RESPONSE_HEIGHT_FIELD;
use crate::constants::RESPONSE_PATH_FIELD;
use crate::constants::RESPONSE_STOP_REASON_FIELD;
use crate::constants::RESPONSE_WIDTH_FIELD;
use crate::support::FrameStamp;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StopReason {
    Requested,
    MaxSeconds,
    WindowResized,
    EncoderExited,
    Shutdown,
}

#[derive(Resource, Default)]
pub(super) enum EncoderAvailability {
    #[default]
    Unchecked,
    Available,
}

#[derive(Resource, Default)]
pub(super) struct RecordingState {
    pub(super) recorder: Recorder,
    delivery:            StopDelivery,
}

#[derive(Default)]
enum StopDelivery {
    #[default]
    Ready,
    Suppress(FrameStamp),
}

#[derive(Default)]
pub(super) enum Recorder {
    #[default]
    Idle,
    Active(Box<Session>),
    Finished(BrpResult),
}

enum Phase {
    Recording,
    Draining(StopReason, Duration, Instant),
    Publishing(StopReason),
    Delivered,
}

pub(super) struct Session {
    control:   Control,
    #[cfg(test)]
    worker:    Option<JoinHandle<()>>,
    window:    Entity,
    size:      UVec2,
    fps:       NonZeroU32,
    limit:     Duration,
    started:   Instant,
    phase:     Phase,
    next_tick: u128,
    pending:   VecDeque<Capture>,
    permits:   Arc<()>,
    sender:    SyncSender<Work>,
    result:    Mutex<Receiver<BrpResult>>,
}

enum Readback {
    Waiting,
    Ready(Box<Image>),
}

struct Capture {
    requested: Instant,
    entity:    Entity,
    tick:      u128,
    image:     Readback,
}

pub(super) fn needs_update(state: Res<RecordingState>) -> bool {
    matches!(state.recorder, Recorder::Active(_))
        || matches!(state.delivery, StopDelivery::Suppress(_))
}

fn start_response(request: &Request, output: UVec2) -> Value {
    json!({
        RESPONSE_PATH_FIELD: request.path.to_string_lossy(),
        RESPONSE_WIDTH_FIELD: output.x,
        RESPONSE_HEIGHT_FIELD: output.y,
        RESPONSE_FPS_FIELD: request.fps,
        RESPONSE_ENCODER_FIELD: ENCODER,
    })
}

pub(super) fn start(
    In(params): In<Option<Value>>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    mut state: ResMut<RecordingState>,
    mut availability: ResMut<EncoderAvailability>,
) -> BrpResult {
    let request = Request::parse(params)?;
    match &state.recorder {
        Recorder::Active(session) => {
            return Err(match session.phase {
                Phase::Draining(reason, ..) | Phase::Publishing(reason) => {
                    BrpError::internal(format!(
                        "Recording stopped ({}). Wait for stop_recording to return the file result before starting again.",
                        json!(reason)
                    ))
                },
                Phase::Recording | Phase::Delivered => {
                    BrpError::internal("A recording is already active")
                },
            });
        },
        Recorder::Finished(result) => {
            let reason = result.as_ref().map_or_else(
                |_| json!("failed"),
                |report| report[RESPONSE_STOP_REASON_FIELD].clone(),
            );
            return Err(BrpError::internal(format!(
                "Recording stopped ({reason}). Call stop_recording to get its result before starting again."
            )));
        },
        Recorder::Idle => {},
    }
    let (window, primary) = windows
        .single()
        .map_err(|_| BrpError::internal("Recording requires one primary window"))?;
    let size = primary.physical_size();
    if size.min_element() == 0 {
        return Err(BrpError::internal(
            "The primary window has zero width or height",
        ));
    }
    if matches!(*availability, EncoderAvailability::Unchecked) {
        writer::check_encoder()?;
        *availability = EncoderAvailability::Available;
    }
    let output = writer::padded(size);
    let response = start_response(&request, output);
    let (sender, frames) = mpsc::sync_channel(CHANNEL_CAPACITY);
    let (completed, result) = mpsc::channel();
    let fps = request.fps;
    let control = Control::default();
    let worker_control = control.clone();
    let worker = std::thread::Builder::new()
        .name("BRP video writer".into())
        .spawn(move || {
            let _ = completed.send(writer::record(
                &request.path,
                &worker_control,
                size,
                fps,
                &frames,
            ));
        })
        .map_err(BrpError::internal)?;
    #[cfg(not(test))]
    drop(worker);
    state.recorder = Recorder::Active(Box::new(Session {
        control,
        #[cfg(test)]
        worker: Some(worker),
        window,
        size,
        fps,
        limit: Duration::from_secs(request.max_seconds.get().into()),
        started: Instant::now(),
        phase: Phase::Recording,
        next_tick: 0,
        pending: VecDeque::with_capacity(PENDING_LIMIT),
        permits: Arc::new(()),
        sender,
        result: Mutex::new(result),
    }));
    Ok(response)
}

pub(super) fn stop(
    In(params): In<Option<Value>>,
    mut state: ResMut<RecordingState>,
) -> BrpResult<Option<Value>> {
    if matches!(state.delivery, StopDelivery::Suppress(_)) {
        return Ok(None);
    }
    if params.is_some_and(|value| !value.as_object().is_some_and(serde_json::Map::is_empty)) {
        state.delivery = StopDelivery::Suppress(FrameStamp::default());
        return Err(brp_request::invalid_params(
            "stop_recording takes no parameters".into(),
        ));
    }
    if let Recorder::Active(session) = &mut state.recorder {
        session.stop(StopReason::Requested);
        return Ok(None);
    }
    state.delivery = StopDelivery::Suppress(FrameStamp::default());
    match std::mem::take(&mut state.recorder) {
        Recorder::Finished(result) => result.map(Some),
        _ => Err(BrpError::internal("There is no recording to stop")),
    }
}

fn captured(mut event: On<ScreenshotCaptured>, mut state: ResMut<RecordingState>) {
    if let Recorder::Active(session) = &mut state.recorder
        && let Some(capture) = session
            .pending
            .iter_mut()
            .find(|c| c.entity == event.entity)
    {
        capture.image = Readback::Ready(Box::new(std::mem::take(&mut event.event_mut().image)));
    }
}

fn retain_captures(
    pending: &mut VecDeque<Capture>,
    phase: &Phase,
    now: Instant,
    exists: impl Fn(Entity) -> bool,
) {
    // Keep the entity alive. Bevy inserts Captured when a late image arrives.
    pending.retain(|capture| {
        matches!(capture.image, Readback::Ready(_))
            || (exists(capture.entity)
                && (!matches!(phase, Phase::Recording)
                    || now.duration_since(capture.requested) <= DRAIN_LIMIT))
    });
}

const fn can_request_capture(pending: usize, writer: usize) -> bool {
    pending < PENDING_LIMIT && writer < WRITER_LIMIT
}

pub(super) fn advance(
    entities: Query<Entity>,
    mut state: ResMut<RecordingState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    shots: Query<&Screenshot, Without<Capturing>>,
    mut exit: MessageReader<AppExit>,
    mut commands: Commands,
) {
    // Remote runs a delivered watch again during the next request frame.
    if let StopDelivery::Suppress(frame) = state.delivery {
        state.delivery = if frame == FrameStamp::default() {
            StopDelivery::Suppress(frame.next())
        } else {
            StopDelivery::Ready
        };
    }
    let Recorder::Active(session) = &mut state.recorder else {
        return;
    };
    if exit.read().next().is_some() {
        state.recorder = Recorder::Idle;
        return;
    }
    match session
        .result
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .try_recv()
    {
        Ok(result) => {
            session.phase = Phase::Delivered;
            state.recorder = Recorder::Finished(result);
            return;
        },
        Err(TryRecvError::Disconnected) => {
            session.phase = Phase::Delivered;
            state.recorder = Recorder::Finished(Err(BrpError::internal(
                "Recording worker stopped without a result",
            )));
            return;
        },
        Err(TryRecvError::Empty) => {},
    }

    if session.control.expire() {
        session.phase = Phase::Delivered;
        state.recorder = Recorder::Finished(Err(writer::timeout_error()));
        return;
    }
    let now = Instant::now();
    retain_captures(&mut session.pending, &session.phase, now, |entity| {
        entities.contains(entity)
    });
    let elapsed = now.duration_since(session.started);
    if !windows
        .get(session.window)
        .is_ok_and(|w| w.physical_size() == session.size)
    {
        session.stop(StopReason::WindowResized);
    } else if elapsed >= session.limit {
        session.stop(StopReason::MaxSeconds);
    }
    session.flush();
    let pending = session.pending.len();
    // The session owns one reference. Each pending write owns one more.
    let writer = Arc::strong_count(&session.permits) - 1;
    if !matches!(session.phase, Phase::Recording) || !can_request_capture(pending, writer) {
        return;
    }
    let tick = request_tick(elapsed, session.fps);
    if tick < session.next_tick
        || (session.next_tick != 0 && tick >= frame_count(session.limit, session.fps))
    {
        return;
    }
    let target = Screenshot::primary_window();
    let primary = Some(session.window);
    if shots
        .iter()
        .any(|shot| shot.0.normalize(primary) == target.0.normalize(primary))
    {
        return;
    }
    // The first request sets the origin of the video timeline.
    let tick = if session.next_tick == 0 {
        session.limit -= elapsed;
        session.started = now;
        0
    } else {
        tick
    };
    let entity = commands.spawn(target).observe(captured).id();
    session.pending.push_back(Capture {
        requested: now,
        entity,
        tick,
        image: Readback::Waiting,
    });
    session.next_tick = tick + 1;
}

impl Session {
    fn stop(&mut self, reason: StopReason) {
        if matches!(self.phase, Phase::Recording) {
            self.control.limit(FINISH_LIMIT);
            self.phase = Phase::Draining(
                reason,
                self.started.elapsed().min(self.limit),
                Instant::now(),
            );
        }
    }

    fn flush(&mut self) {
        if let Phase::Draining(_, _, since) = self.phase
            && since.elapsed() >= DRAIN_LIMIT
        {
            self.pending
                .retain(|capture| matches!(capture.image, Readback::Ready(_)));
        }
        // GPU callbacks can arrive out of order. Keep request order at the writer.
        if matches!(self.phase, Phase::Publishing(..)) {
            return;
        }
        while let Some(capture) = self
            .pending
            .pop_front_if(|c| matches!(c.image, Readback::Ready(_)))
        {
            if let Readback::Ready(image) = capture.image {
                let _ = self.sender.try_send(Work::Frame(PendingWrite {
                    tick: capture.tick,
                    image,
                    permit: self.permits.clone(),
                }));
            }
        }
        if let Phase::Draining(reason, elapsed, _) = self.phase
            && self.pending.is_empty()
        {
            // The channel reserves one extra slot for this message.
            let _ = self.sender.try_send(Work::Finish(reason, elapsed));
            self.phase = Phase::Publishing(reason);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if matches!(self.phase, Phase::Delivered) {
            return;
        }
        self.stop(StopReason::Shutdown);
        self.control.limit(SHUTDOWN_LIMIT);
        // No further GPU callbacks can arrive. Keep the frames that are ready.
        self.pending
            .retain(|capture| matches!(capture.image, Readback::Ready(_)));
        self.flush();
        let receiver = self
            .result
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let result = receiver.recv_timeout(SHUTDOWN_LIMIT).or_else(|error| {
            if self.control.cancel() {
                Err(error)
            } else {
                receiver.recv_timeout(SHUTDOWN_LIMIT)
            }
        });
        match result {
            Ok(Ok(report)) => info!("Published recording {}", report[RESPONSE_PATH_FIELD]),
            Ok(Err(error)) => warn!("Recording failed during shutdown: {}", error.message),
            Err(error) => warn!(
                "Recording failed during shutdown: {} ({error})",
                writer::timeout_error().message
            ),
        }
    }
}

const fn request_tick(elapsed: Duration, fps: NonZeroU32) -> u128 {
    (elapsed.as_nanos() * fps.get() as u128 + 500_000_000) / 1_000_000_000
}

// Count video timestamps strictly before the end of the clip.
pub(super) const fn frame_count(elapsed: Duration, fps: NonZeroU32) -> u128 {
    (elapsed.as_nanos() * fps.get() as u128).div_ceil(1_000_000_000)
}

// Write each accepted capture once, even if the clip ends before its first tick.
// Only the remaining ticks before the next capture or the end need repeats.
pub(super) const fn frame_span(first: u128, end: u128) -> (u128, u128) {
    let repeats = end.saturating_sub(first).saturating_sub(1);
    (1 + repeats, repeats)
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::window::WindowResolution;
    use bevy_remote::BrpMessage;
    use bevy_remote::BrpSender;
    use bevy_remote::RemoteMethods;
    use bevy_remote::RemotePlugin;

    use super::*;
    use crate::constants::EXTRAS_COMMAND_PREFIX;
    use crate::constants::METHOD_START_RECORDING;
    use crate::constants::METHOD_STOP_RECORDING;
    use crate::recording::RecordingPlugin;
    use crate::recording::constants::sixty;
    use crate::recording::fixture::*;
    use crate::recording::remote_methods;

    #[cfg(unix)]
    #[test]
    fn start_response_accepts_a_non_utf8_path() {
        use std::os::unix::ffi::OsStrExt;

        let request = Request {
            path:        std::ffi::OsStr::from_bytes(b"/\xff/clip.mp4").into(),
            fps:         sixty(),
            max_seconds: sixty(),
        };
        assert_eq!(start_response(&request, SIZE)["path"], "/\u{fffd}/clip.mp4");
    }

    #[test]
    fn gpu_and_writer_limits_control_capture_requests_separately() {
        for (pending, writer, expected) in
            [(3, 0, true), (0, 3, false), (6, 0, false), (5, 2, true)]
        {
            assert_eq!(
                can_request_capture(pending, writer),
                expected,
                "{pending} pending, {writer} at the writer"
            );
        }
    }

    #[test]
    fn expired_captures_free_pending_slots_while_recording() {
        let start = Instant::now();
        let now = start + DRAIN_LIMIT + Duration::from_millis(1);
        let waiting = |requested, tick| Capture {
            requested,
            entity: Entity::PLACEHOLDER,
            tick,
            image: Readback::Waiting,
        };
        let mut pending = VecDeque::from([waiting(start, 0), waiting(now, 1)]);
        retain_captures(&mut pending, &Phase::Recording, now, |_| true);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending.front().map(|capture| capture.requested), Some(now));
        assert!(can_request_capture(pending.len(), 0));
    }

    #[test]
    fn requests_use_the_nearest_tick_and_the_clip_end_rounds_up() {
        let tick = |micros| request_tick(Duration::from_micros(micros), sixty());
        assert_eq!([0, 16_700, 33_300, 50_050].map(tick), [0, 1, 2, 3]);
        assert_eq!(frame_count(Duration::from_micros(50_001), sixty()), 4);
        for (start_us, end_us, frames, repeats) in [
            (0, 1, 1, 0),
            (1, 16_666, 1, 0),
            (16_666, 16_667, 1, 0),
            (0, 50_000, 3, 2),
            (50_000, 50_001, 1, 0),
            (50_001, 1_000_000, 57, 56),
        ] {
            assert_eq!(
                frame_span(tick(start_us), tick(end_us)),
                (frames, repeats),
                "{start_us} to {end_us} us"
            );
        }
    }

    #[test]
    #[ignore = "requires ffmpeg"]
    fn shutdown_writes_ready_captures_and_a_draining_session_explains_the_delay() -> BrpResult<()> {
        enum Ending {
            Shutdown,
            TimeLimit,
            MissingReadback,
        }
        for ending in [Ending::Shutdown, Ending::TimeLimit, Ending::MissingReadback] {
            let destination = Destination::new()?;
            let mut world = World::new();
            world.init_resource::<RecordingState>();
            world.init_resource::<EncoderAvailability>();
            world.spawn((
                PrimaryWindow,
                Window {
                    resolution: WindowResolution::new(SIZE.x, SIZE.y),
                    ..default()
                },
            ));
            let params = Some(json!({"path": destination.path}));
            world
                .run_system_once_with(start, params.clone())
                .map_err(BrpError::internal)??;
            let worker = {
                let mut state = world.resource_mut::<RecordingState>();
                let Recorder::Active(session) = &mut state.recorder else {
                    return Err(BrpError::internal("Missing recording session"));
                };
                if matches!(ending, Ending::MissingReadback) {
                    session.pending.push_back(Capture {
                        requested: Instant::now(),
                        entity:    Entity::PLACEHOLDER,
                        tick:      0,
                        image:     Readback::Waiting,
                    });
                }
                session.pending.push_back(Capture {
                    requested: Instant::now(),
                    entity:    Entity::PLACEHOLDER,
                    image:     Readback::Ready(Box::new(solid(SIZE, RED_BGRA))),
                    tick:      2,
                });
                match ending {
                    Ending::Shutdown => {},
                    Ending::TimeLimit => session.stop(StopReason::MaxSeconds),
                    Ending::MissingReadback => {
                        session.phase = Phase::Draining(
                            StopReason::MaxSeconds,
                            Duration::from_millis(50),
                            Instant::now()
                                .checked_sub(DRAIN_LIMIT)
                                .ok_or_else(|| BrpError::internal("Clock starts too late"))?,
                        );
                        session.flush();
                        assert!(session.pending.is_empty());
                    },
                }
                session
                    .worker
                    .take()
                    .ok_or_else(|| BrpError::internal("missing writer"))?
            };
            if !matches!(ending, Ending::Shutdown) {
                let refusal = world
                    .run_system_once_with(start, params)
                    .map_err(BrpError::internal)?
                    .err()
                    .ok_or_else(|| BrpError::internal("Start succeeded during drain"))?;
                assert!(
                    refusal.message.contains("max_seconds")
                        && refusal.message.contains("stop_recording"),
                    "{}",
                    refusal.message
                );
            }
            drop(world);
            worker
                .join()
                .map_err(|_| BrpError::internal("Writer failed"))?;
            assert_ne!(destination.contents()?, ORIGINAL);
            destination.decode(0, RED_BGRA)?;
        }
        Ok(())
    }

    #[test]
    fn start_after_an_automatic_stop_waits_for_its_result() -> BrpResult<()> {
        let destination = Destination::new()?;
        let mut world = World::new();
        world.init_resource::<RecordingState>();
        world.insert_resource(EncoderAvailability::Available);
        world.spawn((PrimaryWindow, Window::default()));
        world.resource_mut::<RecordingState>().recorder =
            Recorder::Finished(Ok(json!({ RESPONSE_STOP_REASON_FIELD: "max_seconds" })));
        let refusal = world
            .run_system_once_with(start, Some(json!({ "path": destination.path })))
            .map_err(BrpError::internal)?
            .err()
            .ok_or_else(|| BrpError::internal("Start replaced an unread result"))?;
        assert!(
            refusal.message.contains("max_seconds") && refusal.message.contains("stop_recording"),
            "{}",
            refusal.message
        );
        let report = world
            .run_system_once_with(stop, None)
            .map_err(BrpError::internal)??
            .ok_or_else(|| BrpError::internal("stop_recording did not deliver the result"))?;
        assert_eq!(report[RESPONSE_STOP_REASON_FIELD], "max_seconds");
        Ok(())
    }

    #[test]
    fn a_delivered_stop_cannot_stop_the_next_recording() -> BrpResult<()> {
        let destination = Destination::new()?;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, RemotePlugin::default(), RecordingPlugin));
        for (method, handler) in remote_methods(app.world_mut()) {
            app.world_mut()
                .resource_mut::<RemoteMethods>()
                .insert(method, handler);
        }
        app.insert_resource(EncoderAvailability::Available);
        app.world_mut().spawn((PrimaryWindow, Window::default()));
        app.update();
        app.world_mut().resource_mut::<RecordingState>().recorder =
            Recorder::Finished(Ok(json!({"stop_reason":"requested"})));
        let send = |app: &App, method: &str, params| {
            let (sender, receiver) = async_channel::bounded(1);
            app.world()
                .resource::<BrpSender>()
                .force_send(BrpMessage {
                    method: format!("{EXTRAS_COMMAND_PREFIX}{method}"),
                    params,
                    sender,
                })
                .map_err(BrpError::internal)?;
            Ok::<_, BrpError>(receiver)
        };
        let old = send(&app, METHOD_STOP_RECORDING, None)?;
        app.update();
        assert_eq!(
            old.try_recv().map_err(BrpError::internal)??["stop_reason"],
            "requested"
        );
        let started = send(
            &app,
            METHOD_START_RECORDING,
            Some(json!({"path":destination.path})),
        )?;
        let new_stop = send(&app, METHOD_STOP_RECORDING, None)?;
        app.update();
        started.try_recv().map_err(BrpError::internal)??;
        assert!(old.is_empty() && new_stop.is_empty());
        drop(old);
        let (entity, worker) = {
            let mut state = app.world_mut().resource_mut::<RecordingState>();
            let Recorder::Active(session) = &mut state.recorder else {
                return Err(BrpError::internal("Missing session"));
            };
            assert!(matches!(session.phase, Phase::Recording));
            let request = session
                .pending
                .front()
                .ok_or_else(|| BrpError::internal("Missing capture request"))?;
            (
                request.entity,
                session
                    .worker
                    .take()
                    .ok_or_else(|| BrpError::internal("Missing writer"))?,
            )
        };
        app.world_mut().despawn(entity);
        app.update();
        let state = app.world().resource::<RecordingState>();
        let Recorder::Active(session) = &state.recorder else {
            return Err(BrpError::internal("Missing stop"));
        };
        assert!(matches!(
            session.phase,
            Phase::Publishing(StopReason::Requested)
        ));
        assert!(session.pending.is_empty());
        assert_eq!(Arc::strong_count(&session.permits), 1);
        drop(app);
        worker
            .join()
            .map_err(|_| BrpError::internal("Writer failed"))?;
        assert_eq!(destination.contents()?, ORIGINAL);
        Ok(())
    }
}
