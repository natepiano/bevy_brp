//! Record the primary window without changing the app clock.

mod constants;
#[cfg(test)]
mod fixture;
mod request;
mod session;
mod writer;

use bevy::prelude::*;
use bevy_remote::RemoteLast;
use bevy_remote::RemoteMethodSystemId;
use bevy_remote::RemoteSystems;
use session::EncoderAvailability;
use session::RecordingState;

use crate::constants::EXTRAS_COMMAND_PREFIX;
use crate::constants::METHOD_START_RECORDING;
use crate::constants::METHOD_STOP_RECORDING;

pub(super) struct RecordingPlugin;

impl Plugin for RecordingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RecordingState>()
            .init_resource::<EncoderAvailability>()
            .add_systems(
                RemoteLast,
                session::advance
                    .after(RemoteSystems::ProcessRequests)
                    .run_if(session::needs_update),
            );
    }
}

/// Bevy requires exclusive world access to register the method systems during plugin setup.
pub(super) fn remote_methods(world: &mut World) -> [(String, RemoteMethodSystemId); 2] {
    [
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_START_RECORDING}"),
            RemoteMethodSystemId::Instant(world.register_system(session::start)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_STOP_RECORDING}"),
            RemoteMethodSystemId::Watching(world.register_system(session::stop)),
        ),
    ]
}
