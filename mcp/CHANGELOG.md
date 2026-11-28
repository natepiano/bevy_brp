# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed
- Requires Bevy 0.20.1.

### Added
- `brp_extras_click_mouse` and `brp_extras_drag_mouse` expose optional `modifiers`: `Shift`, `Control`, `Alt`, `Super`. Overlapping requests across windows share each modifier hold.
- `brp_launch` adds the features listed in the workspace root `Cargo.toml` under `[workspace.metadata.dev] features` to every non-release build, so a launch can share the workspace's `bevy/dynamic_linking` dev builds; release builds never get them, and a workspace without the key builds as before; an app binary skips the rebuild only when its last `brp_launch` build used the same feature list, so a binary from a plain `cargo build` is rebuilt with them

### Fixed
- With the updated extras plugin, simulated moves and drag frames no longer mark `Window` changed. Each move alone no longer causes an OS cursor warp or Wayland error. Another per-frame `Window` writer, such as Bevy 0.20.1's `TextInputPlugin` in `bevy_ui_widgets`, still causes warps and `could not set cursor position` errors.
- The click help now describes the default 100 ms button hold. The drag help describes startup positioning before this drag presses its modifiers and button.
- Fix the `brp_extras_type_text` description saying it types one character per frame; each character is pressed on one frame and released on the next, so text goes in at one character every two frames

## [0.23.0] - 2026-10-09

### Added
- `brp_extras_connect_gamepad`, `brp_extras_send_gamepad_button`, `brp_extras_set_gamepad_button`, `brp_extras_set_gamepad_axis` and `brp_extras_disconnect_gamepad` drive a simulated gamepad (requires bevy_brp_extras with its `gamepad` feature). Send taps by default; set holds its value. Button and axis parameters list their named variants. Thanks [johanhelsing](https://github.com/johanhelsing)!

### Changed
- Update to Bevy 0.20.0

## [0.22.10] - 2026-10-06

### Added
- `brp_extras_connect_gamepad`, `brp_extras_send_gamepad_button`, `brp_extras_set_gamepad_button`, `brp_extras_set_gamepad_axis` and `brp_extras_disconnect_gamepad` drive a simulated gamepad (requires bevy_brp_extras with its `gamepad` feature). Send taps by default; set holds its value. Button and axis parameters list their named variants.

### Fixed
- Tool schemas keep the allowed values of enum parameters (such as mouse and gamepad buttons) instead of showing a bare string

## [0.22.9] - 2026-10-06

### Changed
- The `brp_extras_screenshot` description now says an entity without its own `Aabb` crops to the union of its visible descendants' AABBs, which `bevy_brp_extras` 0.22.9 adds

## [0.22.8] - 2026-09-27

### Changed
- Version bump to 0.22.8 to maintain workspace version synchronization

## [0.23.0-rc.1] - 2026-09-26

### Changed
- Update to Bevy 0.20.0-rc.1
- Update `rmcp` to 3.4.1
- `brp_status` reports an app that is running on a different port with a new error that lists each running instance's PID and port, instead of suggesting a missing `RemotePlugin`
- Error details now always arrive in `error_info`, as structured errors already did. Errors that carried details in `metadata` move them to `error_info`: format errors (`original_error`, `type_guide`), `brp_execute`, `brp_list_agent_tools`, `rpc_discover`, `brp_extras_screenshot`, `world_find_entities_by_name` and `brp_launch`

### Fixed
- Fix `world_query` `component_count` counting each entity row's keys instead of its components
- Fix `brp_status` reporting a thread ID as the process ID on Linux
- Fix `brp_launch` reporting the MCP server's directory as `working_directory` instead of the package directory the app runs in
- Fix `brp_type_guide` mutation path descriptions naming the wrong type kind, e.g. calling a tuple struct field an enum
- Fix `brp_type_guide` giving resources entity spawn guidance; resources now get a `resource` entry that points to `world_insert_resources`
- Fix errors for a type missing from the app's type registry calling it a format error. The message now names the unregistered type, and its type guide says to check the type path instead of pointing at mutation paths it does not have
- Fix `brp_type_guide` offering mutation paths for immutable components (`#[component(immutable)]`, e.g. `ChildOf`, `Hovered`, `SliderValue`), which panicked the app when used. The registry's `componentInfo.mutable` now collapses them to one `not_mutable` root that points to `world_insert_components` (or `world_insert_resources`); the spawn/insert example is kept. Bevy's `registry.schema` reports `componentInfo` only for components already registered with the `World`, which usually means something has spawned one. In an app without `BrpExtrasPlugin`, an immutable component that nothing has spawned yet still gets mutation paths, and mutating it still panics the app. `BrpExtrasPlugin` registers every reflected component at startup, so all immutable components are detected
- Fix `brp_type_guide` examples for `glam::BVec2`/`BVec3`/`BVec4`/`BVec3A`/`BVec4A`, which BRP expects as bool arrays such as `[true, true]`, not `{"x": true, "y": true}`
- Fix `brp_type_guide` marking `&str` fields mutable and putting them in spawn examples. `&'static str` lacks `ReflectDeserialize`, so those fields are now `not_mutable` with the reason, e.g. `SceneComponentInfo.component_name`
- Fix `brp_type_guide` offering element paths such as `.recorded_changes[0]` for `InputFocus.recorded_changes`, a list Bevy drains every frame. The field is mutated whole, with example `[]`
- Fix enum variant names with tuple, array or reference generic arguments showing as `UnknownType::Some`; they now read e.g. `Option<(Entity, FocusCause)>::Some`
- Fix `brp_type_guide` giving `{}` as the insert example for `DefaultCursor` and `OverrideCursor`, which BRP rejects; both now get `{"System":"Default"}`. A partially mutable type or enum variant now gets a full example when every field has one (e.g. a field holding an enum with a mutable variant, such as a `Handle` through its `Uuid` variant), so `EntityCursor::Custom`, `CursorIcon::Custom` and `Option<EntityCursor>::Some` are constructible and `Sprite`/`ImageNode` get full spawn examples. `{}` is offered only for named-field structs with `Default`, and descriptions no longer say "No example is provided." when one is
- Fix help text examples for `world_query`, `world_remove_components`, `world_get_resources` and `world_list_resources` using type paths missing from Bevy's type registry, e.g. `bevy_render::camera::camera::Camera` is now `bevy_camera::camera::Camera`
- Fix a missing resource being reported as a format error. A resource the app never initialized (`Resource is not registered` from `world_insert_resources`, `Resource not registered` from get, mutate and remove) now says to add the plugin that owns it or call `init_resource`/`insert_resource` in the app, since BRP cannot insert it. A resource no entity holds (`Resource entity does not exist.`) says to insert it with `world_insert_resources` first

## [0.22.7] - 2026-09-23

### Changed
- `brp_launch` runs examples from their built binary instead of `cargo run --example`, so arguments are passed straight to the binary with no `--` separator
- Update `rmcp` to 3.3.0 and `rustls` to 0.23.45 (RUSTSEC-2026-0285)

### Fixed
- Fix `brp_launch` rebuilding the workspace's dependencies. Cargo ran from the package directory, which enabled a different set of bevy features than a workspace build, so a launch recompiled about 86 crates that were already built. Launches now build from the workspace root with `--workspace`, and fall back to a package-scoped build when two members define a target with the same name
- Fix `brp_launch` build failures naming the manifest directory instead of the directory cargo actually ran in
- Fix `brp_launch` leaving `binary_path` out of the response for examples

## [0.22.6] - 2026-09-09

### Changed
- Update `rmcp` to 3.2.0 and `reqwest` to 0.13.5

## [0.22.5] - 2026-08-27

### Fixed
- Fix error and result messages rendering a list of values as a bare count. Any array interpolated into a message template printed as `2 items` instead of naming its elements, so launching an ambiguous target with an unknown package reported ``example `extras_plugin_duplicate` not found in package `nonexistent-package`. Available in: 2 items`` and left the caller to go read `error_info` for the package names. Arrays now render as a comma-separated list of their values.
- Fix `brp_shutdown` telling you to install `bevy_brp_extras` on apps that already have it. A `process_kill` result carried one hardcoded warning for two unrelated conditions: extras genuinely absent, and extras present but unreachable because the app never answered BRP. The warning now names the condition observed, and the unresponsive case explains that `bevy_remote` drains its request mailbox once per frame, so a stalled frame loop (a minimized or occluded window is enough on macOS) leaves requests unanswered until the 30s timeout.

## [0.22.4] - 2026-08-27

### Fixed
- Fix the `app_name` filter on `brp_list_logs` and `brp_delete_logs` never matching a launched app. The log filename parser expected a trailing field that the launch writer does not emit, so every app log fell through to a generic parser that folded the port into the parsed name (`test_app` became `test_app_port20202`). `brp_list_logs` returned no logs for a valid app name, and `brp_delete_logs` silently deleted nothing.

## [0.22.3] - 2026-08-17

### Fixed
- Fix `tools/list` omitting the `ttlMs` and `cacheScope` fields required by MCP protocol 2026-07-28, which caused schema-validating clients to reject the response and load no tools.

## [0.22.2] - 2026-07-29

### Changed
- Drop the `bevy_kana` dependency, which was used for a single `u64` to `f64` cast in log size formatting. This also stops `bevy_kana` from adding the `reflect_auto_register` and `bevy_log` Bevy features to this crate's otherwise minimal Bevy build.
- Upgrade `rmcp` from 2.2.0 to 3.0.1 for MCP 2026-07-28 support. The negotiated protocol version follows whatever the client requests, so clients that ask for 2026-07-28 now receive it instead of 2025-11-25; the new stateless lifecycle, `server/discover`, and multi-round-trip results are opt-in. Requires Rust 1.88 or later. (Corrected after release: the original entry claimed the negotiated version was unchanged. It was not, and the resulting `tools/list` regression is fixed in [Unreleased].)

## [0.22.1] - 2026-07-15

### Added
- Add the fixed read-only `brp_list_agent_tools` discovery tool for fetching developer-published descriptions and raw JSON parameter/result schemas from `brp_extras/agent_tools`.

## [0.22.0] - 2026-07-14

### Added
- Add the MCP-local `world_find_entities_by_name` tool, which discovers canonical entity IDs through standard BRP `world.query` with exact, prefix, suffix, or contains matching and does not require `bevy_brp_extras`.
- Extend the existing `brp_extras_screenshot` tool to capture the full primary window, an active camera's viewport, or an entity crop by canonical ID or unique case-sensitive exact name. Name capture composes standard `world.query` discovery locally, sends only the resolved ID to extras, and preserves the terminal PNG result with resolved entity/name metadata.

## [0.21.0] - 2026-07-10

### Breaking Changes
- Target discovery for `brp_launch` and `brp_list_bevy` no longer queries the MCP client for workspace roots (MCP Roots). The server now searches only its current working directory, or the explicit `path` parameter when supplied. Automatic discovery across multiple client-provided workspace folders is removed — pass `path` to target projects outside the server's working directory.

### Changed
- Upgrade `rmcp` from 1.7.0 to 2.2.0, removing the deprecated `roots/list` (`peer.list_roots()`) call that rmcp 2.x deprecates following the MCP Roots deprecation (SEP-2577).
- Allow `brp_execute` to invoke application-defined methods reported by `rpc.discover`, with live method-name validation on the selected port.
- Correct `rpc_discover` guidance for Bevy 0.19, which reports registered method names without parameter or result schemas.

## [0.20.1] - 2026-06-20

### Changed
- Update `bevy_kana` to 0.1.0 so the crate resolves against Bevy 0.19.0 instead of Bevy 0.19 release candidates.

## [0.20.0] - 2026-06-19

### Added
- Add Bevy ECS component metadata to BRP type guide schema information, following Bevy PR [#23102](https://github.com/bevyengine/bevy/pull/23102)

### Changed
- Increase the large-response file spill threshold from 15,000 to 25,000 estimated tokens

## [0.20.0-rc.1] - 2026-05-24

### Breaking Changes
- Renamed JSON fields inside `RootExample` entries in `brp_type_guide` mutation-path responses: `root_example` → `example` and `root_example_unavailable_reason` → `unavailable_reason`. Clients parsing these inner fields must update to the new names; the outer `root_example: { ... }` field on a mutation path is unchanged.
- Renamed the flattened spawn/resource-example keys in `brp_type_guide` responses: `spawn_example` → `spawn` and `resource_example` → `resource`. The inner payload (`agent_guidance`, `example`) is unchanged.
- Numeric parameters (e.g. `port`, `instance_count`, `entity`) no longer accept stringified numbers. Send JSON numbers (`15702`), not strings (`"15702"`). Clients sending numeric strings will receive a serde type error. This removes a compatibility coercion that has existed since July 2025 to work around limitations in older MCP clients that have since been resolved.

### Changed
- Update to Bevy 0.19

### Fixed
- Fix `brp_list_active_watches` returning the literal placeholder `{{watch_count}}` in its message instead of the actual count; the count is now also included in the response metadata as `watch_count`

## [0.19.0] - 2026-03-22

### Breaking Changes
- **Removed** `brp_launch_bevy_app` and `brp_launch_bevy_example` in favor of unified `brp_launch` tool
- The new `brp_launch` tool searches both apps and examples automatically, controlled by `search_order` parameter ("app" default, or "example")
- Response includes `launched_as` field ("app" or "example") indicating how the target was resolved
- Not-found errors now list all available targets (apps and examples) with names, kinds, and paths
- **Removed** `brp_list_bevy_apps`, `brp_list_bevy_examples`, and `brp_list_brp_apps` in favor of unified `brp_list_bevy` tool
- The new `brp_list_bevy` tool returns all Bevy targets (apps and examples) in a single response
- Each item includes a `kind` field ("app" or "example") and `brp_level` field ("extras", "brp_only", or "none") replacing the old boolean `brp_enabled`
- `brp_launch` parameter `path` renamed to `package_name` — matches the `package_name` field from `brp_list_bevy` (exact match). Old partial/suffix path matching removed.

### Added
- Add optional `path` parameter to `brp_list_bevy` for overriding the search root directory (defaults to MCP workspace roots / cwd)
- Add optional `path` parameter to `brp_launch` for overriding the search root directory (defaults to MCP workspace roots / cwd)
- Add optional `args` parameter to `brp_launch` for passing command-line arguments to the launched process. For apps, args are appended directly; for examples, args are passed after a `--` separator.

### Changed
- App launches use a lock-free freshness check before invoking Cargo. If the app binary appears up to date, it launches directly; if the binary is missing, stale, or freshness is inconclusive, it falls back to `cargo build`.

### Fixed
- Fix port and instance_count parameters to accept both numbers and strings from MCP clients

## [0.18.7] - 2026-03-03

### Added
- Add environment variable passthrough for launched Bevy processes via optional `env` parameter

### Changed
- Update `rmcp` dependency from 0.16.0 to 0.17.0

## [0.18.6] - 2026-02-25

### Fixed
- Fix JSON schema output to use `anyOf` with `items` on array branches for Copilot compatibility. Thanks [darkautism](https://github.com/darkautism)!
- Fix `brp_status` failing to detect running processes on macOS when the process name exceeds 16 characters (macOS kernel truncation). Now falls back to checking the full binary path from command arguments.

## [0.18.5] - 2026-02-22

### Fixed
- `list_bevy_apps`, `list_bevy_examples`, and `list_brp_apps` now work in clients that don't provide file roots (e.g., OpenAI Codex). Previously, workspace discovery failed silently when the client returned empty roots; it now falls back to the current working directory.

## [0.18.4] - 2026-02-20

### Added
- **`brp_extras_get_diagnostics` tool**: New MCP tool for querying FPS and frame time diagnostics from a running Bevy app. Returns current, average, and smoothed FPS/frame time values, total frame count, and history buffer metadata via `brp_extras/get_diagnostics`.

## [0.18.3] - 2026-02-17

### Changed
- Version bump to 0.18.3 to maintain workspace version synchronization

## [0.18.2] - 2026-02-17

### Added
- **Mouse input tools**: Nine new MCP tools for mouse control via `bevy_brp_extras`
  - `brp_extras_click_mouse` - Click mouse button (Left, Right, Middle, Back, Forward)
  - `brp_extras_double_click_mouse` - Double click with configurable delay
  - `brp_extras_send_mouse_button` - Press and hold mouse button for duration
  - `brp_extras_move_mouse` - Move cursor (delta or absolute positioning)
  - `brp_extras_drag_mouse` - Drag with smooth interpolated movement
  - `brp_extras_scroll_mouse` - Scroll wheel (line/pixel, horizontal/vertical)
  - `brp_extras_double_tap_gesture` - Trackpad double tap (macOS)
  - `brp_extras_pinch_gesture` - Trackpad pinch-to-zoom (macOS)
  - `brp_extras_rotation_gesture` - Trackpad rotation (macOS)

### Fixed
- `world_trigger_event` now correctly sends struct payloads as JSON objects instead of stringified JSON
- Parameter handling for MCP clients that stringify JSON objects/arrays for `Any`-typed parameters (affects `world_insert_resources`, `world_mutate_resources`, `world_mutate_components`, `registry_schema`)
- Gracefully fall back to current directory when MCP client doesn't support `roots/list` instead of returning a hard error. Thanks [kasbah](https://github.com/kasbah)!

## [0.18.1] - 2026-02-10

### Added
- **`brp_extras_type_text` tool**: New MCP tool for typing text sequentially via `brp_extras/type_text` method. Returns number of characters queued and any skipped unmappable characters. Thanks [tobert](https://github.com/tobert)!

## [0.18.0] - 2026-01-15

### Changed
- Updated dependency to Bevy 0.18.0 stable release

## [0.18.0-rc.1] - 2025-12-21

### Added

- **`world_trigger_event` tool**: Trigger Bevy events remotely via the new `world.trigger_event` BRP method (Bevy 0.18+). Events must derive `Reflect` with `#[reflect(Event)]` to be triggerable. Example: "Trigger the SpawnEnemy event with enemy_type goblin at position 10, 0, 5"

### Changed
- **Upgraded to Bevy 0.18.0-rc.1**: Updated bevy dependency from 0.17.x to 0.18.0-rc.1
- **BREAKING**: `brp_type_guide` and `brp_all_type_guides` responses now return `spawn_example` (for Components) or `resource_example` (for Resources) instead of `spawn_format`. Each example now includes an `agent_guidance` field alongside the `example` value.

## [0.17.2] - 2025-11-20

### Fixed
- Corrected workspace dependency versioning to ensure proper crates.io dependency resolution

## [0.17.1] - 2025-11-20

### Changed
- Improved mutation path descriptions for non-mutable paths to clarify when examples are unavailable

### Fixed
- `world_query` tool description now correctly specifies `filter` parameter as object type, preventing some MCP clients from passing it as a JSON string instead of a structured object
- Fixed "Invalid input" and "did not return structured content" errors in some MCP clients (e.g., Gemini) by:
    - Upgrading `rmcp` to 0.9.0 to support structured content responses via `CallToolResult::structured()` instead of text-wrapped JSON
    - Correcting JSON Schema generation for optional response fields (`metadata`, `result`, etc.) to properly signal optionality and use compatible schema definitions
    - **Note**: This changes the response structure returned to coding agents from `{tool_response: [{text: "..."}]}` to `{tool_response: [{...}]}` (structured data). While coding agents handle both formats transparently, custom code that inspects the raw agent response structure (e.g., hooks, testing infrastructure) may require updates. The actual response content remains identical.
    - Thanks to [tobert](https://github.com/tobert) for identifying and fixing this issue!

## [0.17.0] - 2025-10-31

### Changed
- Version numbering now tracks Bevy releases for clearer compatibility signaling

### Added
- Support for Bevy 0.17.0 through 0.17.2
- `brp_type_guide` tool for type discovery using registry schema introspection
- Multi-instance launch support via `instance_count` parameter for `brp_launch_bevy_app` and `brp_launch_bevy_example`
  - Launch multiple instances on sequential ports for parallel testing and load simulation
- 'brp_extras_set_window_title` tool, allowing agent to change the running apps window title
- `brp_extras_send_keys` tool for simulating keyboard input
- Optional `path` parameter to `brp_launch_bevy_app` and `brp_launch_bevy_example` for disambiguation when multiple apps/examples have the same name
- Optional Feature for mcp development: File-based tracing system with dynamic level control (error, warn, info, debug, trace)
  - `brp_set_tracing_level` tool for runtime diagnostic level management
  - `brp_get_trace_log_path` tool to locate trace log files
  - Implements "do no harm" principle - no trace log files created until explicitly enabled via `brp_set_tracing_level` tool
- Optional `port` parameter to `brp_launch_bevy_app` and `brp_launch_bevy_example` for custom BRP port support (requires bevy_brp_extras)
- Configurable timeouts for watch operations (`world_get_components_watch` and `world_list_components_watch`) with `timeout_seconds` parameter
- Timeout status tracking in `brp_list_active_watches` output
- Optional `verbose` parameter to `brp_list_logs` (default: false) for minimal output
- Tool annotations: All tools now display semantic annotations (read-only vs destructive) with human-readable titles
- Tool call response includes a `call_info` field with the tool name andthe brp method used if it was a brp tool call.
- Tool responses now include a `parameters` field showing the parameters that were passed to the tool
- Some Tool responses now include a `error_info` field showing structured error details

### Changed
- Added comprehensive output schemas to all tools using automatic schema generation from `ToolCallJsonResponse` struct
- Improved error messages when duplicate app/example names are found across workspaces
- All tools will return a pointer to a file in the local temp directory if the response is too large to return to coding agent. Hard coded using heuristics to fit within claude code limits.
- `world_get_components_watch` parameter: Renamed parameter from `components` to `types` for consistency with other BRP tools
- Substantial tool call response changes. If you have any prompts that depend on the response returned from a tool call, please review the response carefully.
- All BRP tool `port` parameters are now optional with default value 15702

## [0.1.4] - Initial Release

### Added
- Initial release with core BRP tools
- Support for entity and resource operations
- Watch functionality for monitoring changes
- Application and log management tools

[0.2.1]: https://github.com/natepiano/bevy_brp/mcp/compare/v0.1.4...v0.2.1
[0.1.4]: https://github.com/natepiano/bevy_brp/mcp/releases/tag/v0.1.4
