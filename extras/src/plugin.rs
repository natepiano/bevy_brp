//! Plugin implementation for extra BRP methods

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Mutex;

#[cfg(feature = "diagnostics")]
use bevy::diagnostic::FrameTimeDiagnosticsPlugin;
use bevy::prelude::*;
use bevy::render::RenderApp;
#[cfg(not(target_arch = "wasm32"))]
use bevy::window::PrimaryWindow;
use bevy_remote::RemoteMethodSystemId;
use bevy_remote::RemoteMethods;
use bevy_remote::RemotePlugin;
#[cfg(not(target_arch = "wasm32"))]
use bevy_remote::http::RemoteHttpPlugin;

#[cfg(not(target_arch = "wasm32"))]
use super::DEFAULT_REMOTE_PORT;
use super::agent_tools;
use super::agent_tools::RegisteredAgentTools;
use super::component_registration;
#[cfg(not(target_arch = "wasm32"))]
use super::constants::BRP_EXTRAS_PORT_ENV_VAR;
use super::constants::EXTRAS_COMMAND_PREFIX;
use super::constants::METHOD_AGENT_TOOLS;
use super::constants::METHOD_CLICK_MOUSE;
use super::constants::METHOD_DOUBLE_CLICK_MOUSE;
use super::constants::METHOD_DOUBLE_TAP_GESTURE;
use super::constants::METHOD_DRAG_MOUSE;
#[cfg(feature = "diagnostics")]
use super::constants::METHOD_GET_DIAGNOSTICS;
use super::constants::METHOD_MOVE_MOUSE;
use super::constants::METHOD_PINCH_GESTURE;
use super::constants::METHOD_ROTATION_GESTURE;
use super::constants::METHOD_SCREENSHOT;
use super::constants::METHOD_SCROLL_MOUSE;
use super::constants::METHOD_SEND_KEYS;
use super::constants::METHOD_SEND_MOUSE_BUTTON;
use super::constants::METHOD_SET_WINDOW_TITLE;
use super::constants::METHOD_SHUTDOWN;
use super::constants::METHOD_TYPE_TEXT;
#[cfg(feature = "diagnostics")]
use super::diagnostics;
#[cfg(feature = "gamepad")]
use super::gamepad;
#[cfg(feature = "gamepad")]
use super::gamepad::GamepadPlugin;
use super::keyboard;
use super::keyboard::KeyboardPlugin;
use super::mouse;
use super::mouse::MousePlugin;
use super::remote_guard;
use super::screenshot;
use super::screenshot::ScreenshotPlugin;
use super::shutdown;
use super::window_title;
#[cfg(all(feature = "recording", not(target_arch = "wasm32")))]
use crate::recording::RecordingPlugin;

// ---------------------------------------------------------------------------
// Plugin struct and const shorthand
// ---------------------------------------------------------------------------

/// Plugin that adds extra BRP methods to a Bevy app
///
/// Currently provides:
/// - `brp_extras/screenshot`: Capture screenshots
/// - `brp_extras/shutdown`: Gracefully shutdown the app
/// - `brp_extras/send_keys`: Send keyboard input
/// - `brp_extras/set_window_title`: Change the window title
/// - `brp_extras/connect_gamepad` and friends: Drive a simulated gamepad (`gamepad` feature)
///
/// On native targets, this also adds `RemoteHttpPlugin` for HTTP transport.
/// On WASM, only the methods are registered - you need to add your own
/// transport (e.g. a WebSocket relay).
///
/// # HTTP transport configuration
///
/// On native targets, HTTP transport can be configured in three ways
/// (mutually exclusive, enforced at compile time):
///
/// ```no_run
/// # use bevy::prelude::*;
/// # use bevy_brp_extras::BrpExtrasPlugin;
/// // 1. Default — uses BRP_EXTRAS_PORT env var or port 15702
/// App::new().add_plugins((DefaultPlugins, BrpExtrasPlugin::default()));
///
/// // 2. Explicit port
/// App::new().add_plugins((DefaultPlugins, BrpExtrasPlugin::with_port(9000)));
/// ```
///
/// ```ignore
/// // 3. Full control — provide your own RemoteHttpPlugin
/// App::new().add_plugins((DefaultPlugins, BrpExtrasPlugin::with_http_plugin(
///     RemoteHttpPlugin::default()
///         .with_port(9000)
///         .with_address([0, 0, 0, 0])
/// )));
/// ```
#[allow(
    non_upper_case_globals,
    reason = "const shares struct name for ergonomic plugin construction"
)]
pub const BrpExtrasPlugin: BrpExtrasPlugin = BrpExtrasPlugin::new();

/// Plugin type for adding extra BRP methods.
///
/// The `HttpConfig` type parameter controls how HTTP transport is configured.
/// See the [module-level documentation](struct@BrpExtrasPlugin) for usage examples.
pub struct BrpExtrasPlugin<HttpConfig = Unconfigured> {
    http_config:  HttpConfig,
    #[cfg(not(target_arch = "wasm32"))]
    port_display: Option<PortDisplay>,
}

impl BrpExtrasPlugin<Unconfigured> {
    /// Create a new plugin instance with default HTTP configuration.
    ///
    /// Uses `BRP_EXTRAS_PORT` environment variable if set, otherwise port 15702.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            http_config:                                      Unconfigured,
            #[cfg(not(target_arch = "wasm32"))]
            port_display:                                     None,
        }
    }

    /// Create plugin with a custom port (native only, ignored on WASM).
    ///
    /// The `BRP_EXTRAS_PORT` environment variable takes precedence if set.
    ///
    /// This is mutually exclusive with [`with_http_plugin`](Self::with_http_plugin)
    /// — the compiler enforces that only one can be used.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub const fn with_port(port: u16) -> BrpExtrasPlugin<PortConfigured> {
        BrpExtrasPlugin {
            http_config:  PortConfigured(port),
            port_display: None,
        }
    }

    /// Provide a fully configured `RemoteHttpPlugin` (native only).
    ///
    /// When using this method, `BrpExtrasPlugin` adds the provided plugin as-is.
    /// The `BRP_EXTRAS_PORT` environment variable and `with_port()` are not used.
    ///
    /// This is mutually exclusive with [`with_port`](Self::with_port)
    /// — the compiler enforces that only one can be used.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub const fn with_http_plugin(
        plugin: RemoteHttpPlugin,
    ) -> BrpExtrasPlugin<HttpPluginConfigured> {
        BrpExtrasPlugin {
            http_config:  HttpPluginConfigured(Mutex::new(Some(plugin))),
            port_display: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Port resolution
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
impl<H: HasEffectivePort> BrpExtrasPlugin<H> {
    /// Get the effective port that will be used for HTTP transport.
    ///
    /// Priority order:
    /// 1. `BRP_EXTRAS_PORT` environment variable (highest priority)
    /// 2. Configured port (via [`with_port`](BrpExtrasPlugin::with_port)) or default (15702)
    ///
    /// Returns `(port, source_description)` for logging.
    #[must_use]
    pub fn get_effective_port(&self) -> (u16, String) {
        let fallback = self.http_config.fallback_port();

        let env_port = std::env::var(BRP_EXTRAS_PORT_ENV_VAR)
            .ok()
            .and_then(|s| s.parse::<u16>().ok());

        let effective_port = env_port.unwrap_or(fallback);

        let explicit = self.http_config.is_explicit();

        let source_description = match (env_port, explicit) {
            (Some(_), false) => {
                format!("environment override from default {DEFAULT_REMOTE_PORT}")
            },
            (Some(_), true) => {
                format!("environment override from with_port {fallback}")
            },
            (None, false) => "default".to_string(),
            (None, true) => "with_port".to_string(),
        };

        (effective_port, source_description)
    }

    /// Append `(port: XXXXX)` to the primary window's title at startup.
    ///
    /// - [`PortDisplay::Always`] — always appends the port
    /// - [`PortDisplay::NonDefault`] — only appends when the effective port differs from the
    ///   default (15702)
    ///
    /// If not called, the window title is left unchanged.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use bevy::prelude::*;
    /// # use bevy_brp_extras::BrpExtrasPlugin;
    /// # use bevy_brp_extras::PortDisplay;
    /// App::new()
    ///     .add_plugins(DefaultPlugins)
    ///     .add_plugins(BrpExtrasPlugin::with_port(9000).port_in_title(PortDisplay::NonDefault))
    ///     .run();
    /// ```
    #[must_use]
    pub const fn port_in_title(mut self, display: PortDisplay) -> Self {
        self.port_display = Some(display);
        self
    }
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl Default for BrpExtrasPlugin<Unconfigured> {
    fn default() -> Self { Self::new() }
}

impl Plugin for BrpExtrasPlugin<Unconfigured> {
    fn build(&self, app: &mut App) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            add_managed_http_transport(app, None);
            maybe_add_port_title_system(app, &self.http_config, self.port_display);
        }

        build_shared(app);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Plugin for BrpExtrasPlugin<PortConfigured> {
    fn build(&self, app: &mut App) {
        add_managed_http_transport(app, Some(self.http_config.0));
        maybe_add_port_title_system(app, &self.http_config, self.port_display);
        build_shared(app);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Plugin for BrpExtrasPlugin<HttpPluginConfigured> {
    fn build(&self, app: &mut App) {
        let Some(plugin) = self
            .http_config
            .0
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
        else {
            error!("failed to retrieve `RemoteHttpPlugin` configuration");
            build_shared(app);
            return;
        };

        if app.is_plugin_added::<RemoteHttpPlugin>() {
            warn!(
                "`RemoteHttpPlugin` is already added — the `RemoteHttpPlugin` provided to \
                 `BrpExtrasPlugin::with_http_plugin()` will be ignored. The existing HTTP \
                 transport will be used as-is."
            );
        } else {
            app.add_plugins(plugin);
        }

        build_shared(app);
    }
}

// ---------------------------------------------------------------------------
// Port display configuration
// ---------------------------------------------------------------------------

/// Controls whether the BRP port is appended to the window title.
///
/// Used with [`BrpExtrasPlugin::port_in_title`] to display the port in the
/// primary window's title bar.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug)]
pub enum PortDisplay {
    /// Always append `(port: XXXXX)` to the window title.
    Always,
    /// Only append when not using the default port (15702).
    NonDefault,
}

// ---------------------------------------------------------------------------
// HTTP configuration state types
// ---------------------------------------------------------------------------

/// No HTTP configuration specified — uses `BRP_EXTRAS_PORT` env var or default port.
pub struct Unconfigured;

/// HTTP transport configured with an explicit port.
#[cfg(not(target_arch = "wasm32"))]
pub struct PortConfigured(u16);

/// HTTP transport configured with a user-provided `RemoteHttpPlugin`.
#[cfg(not(target_arch = "wasm32"))]
pub struct HttpPluginConfigured(Mutex<Option<RemoteHttpPlugin>>);

// ---------------------------------------------------------------------------
// Port resolution trait
// ---------------------------------------------------------------------------

/// Trait for HTTP configuration states that can resolve an effective port.
///
/// Implemented for [`Unconfigured`] and [`PortConfigured`] — both states where
/// `BrpExtrasPlugin` manages the HTTP transport and the port is knowable.
///
/// Not implemented for [`HttpPluginConfigured`] because the user provides their
/// own `RemoteHttpPlugin` and already knows the port they configured.
#[cfg(not(target_arch = "wasm32"))]
pub trait HasEffectivePort {
    /// The fallback port when `BRP_EXTRAS_PORT` env var is not set.
    fn fallback_port(&self) -> u16;

    /// Whether the port was explicitly configured via `with_port()`.
    fn is_explicit(&self) -> bool;
}

#[cfg(not(target_arch = "wasm32"))]
impl HasEffectivePort for Unconfigured {
    fn fallback_port(&self) -> u16 { DEFAULT_REMOTE_PORT }
    fn is_explicit(&self) -> bool { false }
}

#[cfg(not(target_arch = "wasm32"))]
impl HasEffectivePort for PortConfigured {
    fn fallback_port(&self) -> u16 { self.0 }
    fn is_explicit(&self) -> bool { true }
}

// ---------------------------------------------------------------------------
// Shared build logic
// ---------------------------------------------------------------------------

/// Common plugin setup shared across all HTTP configuration states.
fn build_shared(app: &mut App) {
    app.init_resource::<RegisteredAgentTools>();

    // Add `RemotePlugin` if not already present
    if !app.is_plugin_added::<RemotePlugin>() {
        app.add_plugins(RemotePlugin::default());
    }

    // Register extras methods into the existing `RemoteMethods` resource
    register_extras_methods(app.world_mut());
    remote_guard::install(app.world_mut());
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        remote_guard::install(render.world_mut());
    }

    // Defensively add `FrameTimeDiagnosticsPlugin` if not already installed
    #[cfg(feature = "diagnostics")]
    if !app.is_plugin_added::<FrameTimeDiagnosticsPlugin>() {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default());
    }

    #[cfg(feature = "gamepad")]
    app.add_plugins(GamepadPlugin);
    app.add_plugins(KeyboardPlugin);
    app.add_plugins(MousePlugin);
    app.add_plugins(ScreenshotPlugin);
    #[cfg(all(feature = "recording", not(target_arch = "wasm32")))]
    app.add_plugins(RecordingPlugin);

    // Register every reflected component so `registry.schema` reports `componentInfo.mutable`
    // for components nothing has spawned yet
    app.add_systems(
        Startup,
        component_registration::register_reflected_components,
    );

    // Add the system to handle deferred shutdown
    app.add_systems(Update, shutdown::deferred_shutdown_system);
}

/// Add managed HTTP transport, using env var / optional port / default.
#[cfg(not(target_arch = "wasm32"))]
fn add_managed_http_transport(app: &mut App, configured_port: Option<u16>) {
    if app.is_plugin_added::<RemoteHttpPlugin>() {
        warn!(
            "`RemoteHttpPlugin` is already added — `BrpExtrasPlugin` port configuration \
             (with_port / BRP_EXTRAS_PORT) will be ignored. The existing HTTP transport \
             will be used as-is."
        );
        return;
    }

    let env_port = std::env::var(BRP_EXTRAS_PORT_ENV_VAR)
        .ok()
        .and_then(|s| s.parse::<u16>().ok());

    let effective_port = env_port.unwrap_or_else(|| configured_port.unwrap_or(DEFAULT_REMOTE_PORT));

    let source_description = match (env_port, configured_port) {
        (Some(_), Some(with_port_value)) => {
            format!("environment override from with_port {with_port_value}")
        },
        (Some(_), None) => {
            format!("environment override from default {DEFAULT_REMOTE_PORT}")
        },
        (None, Some(_)) => "with_port".to_string(),
        (None, None) => "default".to_string(),
    };

    let http_plugin = RemoteHttpPlugin::default().with_port(effective_port);
    app.add_plugins(http_plugin);
    app.add_systems(Startup, move |_: &mut World| {
        log_initialization(effective_port, &source_description);
    });
}

/// Register all extras BRP methods into the world's `RemoteMethods` resource.
fn register_extras_methods(world: &mut World) {
    let methods = vec![
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_AGENT_TOOLS}"),
            RemoteMethodSystemId::Instant(world.register_system(agent_tools::catalog_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_CLICK_MOUSE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::click_mouse_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_DOUBLE_CLICK_MOUSE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::double_click_mouse_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_DOUBLE_TAP_GESTURE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::double_tap_gesture_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_DRAG_MOUSE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::drag_mouse_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_MOVE_MOUSE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::move_mouse_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_PINCH_GESTURE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::pinch_gesture_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_ROTATION_GESTURE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::rotation_gesture_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_SCREENSHOT}"),
            RemoteMethodSystemId::Watching(world.register_system(screenshot::handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_SCROLL_MOUSE}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::scroll_mouse_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_SEND_KEYS}"),
            RemoteMethodSystemId::Instant(world.register_system(keyboard::send_keys_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_SEND_MOUSE_BUTTON}"),
            RemoteMethodSystemId::Instant(world.register_system(mouse::send_mouse_button_handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_SET_WINDOW_TITLE}"),
            RemoteMethodSystemId::Instant(world.register_system(window_title::handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_SHUTDOWN}"),
            RemoteMethodSystemId::Instant(world.register_system(shutdown::handler)),
        ),
        (
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_TYPE_TEXT}"),
            RemoteMethodSystemId::Instant(world.register_system(keyboard::type_text_handler)),
        ),
    ];

    #[cfg(feature = "diagnostics")]
    let methods = {
        let mut methods = methods;
        methods.push((
            format!("{EXTRAS_COMMAND_PREFIX}{METHOD_GET_DIAGNOSTICS}"),
            RemoteMethodSystemId::Instant(world.register_system(diagnostics::handler)),
        ));
        methods
    };

    #[cfg(feature = "gamepad")]
    let methods = {
        let mut methods = methods;
        methods.extend(gamepad::remote_methods(world));
        methods
    };

    #[cfg(all(feature = "recording", not(target_arch = "wasm32")))]
    let methods = {
        let mut methods = methods;
        methods.extend(crate::recording::remote_methods(world));
        methods
    };

    let mut remote_methods = world.resource_mut::<RemoteMethods>();
    for (name, system_id) in methods {
        remote_methods.insert(name, system_id);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn log_initialization(port: u16, source_description: &str) {
    info!("BRP extras enabled on http://localhost:{port} ({source_description})");
}

/// Conditionally adds a `Startup` system that appends the port to the primary
/// window's title, based on the [`PortDisplay`] policy.
#[cfg(not(target_arch = "wasm32"))]
fn maybe_add_port_title_system(
    app: &mut App,
    http_config: &impl HasEffectivePort,
    port_display: Option<PortDisplay>,
) {
    let Some(display) = port_display else {
        return;
    };

    let fallback = http_config.fallback_port();

    let env_port = std::env::var(BRP_EXTRAS_PORT_ENV_VAR)
        .ok()
        .and_then(|s| s.parse::<u16>().ok());

    let effective_port = env_port.unwrap_or(fallback);

    let should_display = match display {
        PortDisplay::Always => true,
        PortDisplay::NonDefault => effective_port != DEFAULT_REMOTE_PORT,
    };

    if should_display {
        app.add_systems(
            Startup,
            move |mut query: Query<&mut Window, With<PrimaryWindow>>| {
                if let Ok(mut window) = query.single_mut() {
                    window.title = format!("{} (port: {effective_port})", window.title);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNEXPECTED_ENTITY_CAPTURE_METHOD: &str = "brp_extras/screenshot_entity";

    #[test]
    fn entity_capture_uses_only_the_existing_screenshot_method() {
        let mut app = App::new();
        app.add_plugins(RemotePlugin::default());
        register_extras_methods(app.world_mut());
        let methods = app.world().resource::<RemoteMethods>();
        let screenshot_method = format!("{EXTRAS_COMMAND_PREFIX}{METHOD_SCREENSHOT}");

        assert!(methods.get(&screenshot_method).is_some());
        assert!(methods.get(UNEXPECTED_ENTITY_CAPTURE_METHOD).is_none());
    }

    #[test]
    fn both_worlds_reject_incomplete_file_drops() -> Result<(), String> {
        use bevy::app::SubApp;
        use bevy::render::RenderScheduleOrder;
        use bevy::window::FileDragAndDrop;
        use bevy_remote::builtin_methods::BRP_WRITE_MESSAGE_METHOD;
        use bevy_remote::error_codes::INVALID_PARAMS;
        use serde_json::json;

        let mut app = App::new();
        app.register_type::<FileDragAndDrop>();
        let mut render = SubApp::new();
        render.init_resource::<RenderScheduleOrder>();
        render.init_resource::<AppTypeRegistry>();
        render.register_type::<FileDragAndDrop>();
        app.insert_sub_app(RenderApp, render);
        build_shared(&mut app);
        let check = |world: &mut World| -> Result<(), String> {
            let Some(RemoteMethodSystemId::Instant(id)) = world
                .resource::<RemoteMethods>()
                .get(BRP_WRITE_MESSAGE_METHOD)
                .copied()
            else {
                return Err("Missing message handler".into());
            };
            let name = FileDragAndDrop::type_path();
            let result = world
                .run_system_with(id, Some(json!({"message":name})))
                .map_err(|error| error.to_string())?;
            assert!(
                matches!(&result, Err(error) if error.code == INVALID_PARAMS
                && error.message == format!("{name} needs a complete `value`")),
                "{result:?}"
            );
            Ok(())
        };
        check(app.world_mut())?;
        check(app.sub_app_mut(RenderApp).world_mut())
    }
}
