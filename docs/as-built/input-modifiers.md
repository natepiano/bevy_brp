# Input Modifiers and No Cursor Warp

## What it is

`brp_extras/click_mouse` and `brp_extras/drag_mouse` take an optional `modifiers` list: `Shift`,
`Control`, `Alt` and `Super`. The extras hold these keys for the click or for every drag frame. An
agent can send a Shift+click or a Control+drag in one call. `bevy_brp_mcp` exposes the same field on
the `brp_extras_click_mouse` and `brp_extras_drag_mouse` tools.

Simulated pointer moves from the extras also do not move the OS cursor. Before this change, each
`move_mouse` and each drag frame marked `Window` changed. bevy_winit then warped the OS cursor. On
Wayland a warp is refused unless the cursor is locked, so each move logged
`could not set cursor position`.

## How it works

**Modifiers in extras** (`extras/src/mouse/modifier.rs`)
- `Modifier { Shift, Control, Alt, Super }` derives `Hash`. `Modifier::key() -> KeyCodeWrapper`
  gives the left key, for example `ShiftLeft`.
- `deserialize_modifiers` drops duplicates and keeps the first-occurrence order. An unknown name
  gives INVALID_PARAMS that names `modifiers` and the value.
- `HeldModifiers(HashMap<Modifier, u32>)` keeps one holder count for each modifier, across all
  windows. A press goes out on 0 → 1 and a release on 1 → 0, in the window of the request that
  changes the count.
- `ModifierEvents` writes the keyboard events directly, through `create_keyboard_events` and
  `write_input_event`.
- `PendingModifierRelease` releases the modifiers one frame after the button.
  `process_pending_modifier_releases` runs before `button::process_timed_button_releases`.

**Click** (`click.rs`, `button.rs`, `support.rs`)
- `send_timed_button_press(..., modifiers)` presses the modifiers with the button.
  The button is held for 100 ms (`DEFAULT_MOUSE_DURATION_MS`) on `Time<Real>`.
- `TimedButtonRelease.modifiers` carries the list. Its release spawns a `PendingModifierRelease`.

**Drag** (`drag.rs`)
- `DragState` runs `PositionStart` → `Pressed` → `Dragging` → `Released` → `ReleaseModifiers`.
- `PositionStart` moves the cursor to `start` on its own frame. The next frame presses the modifiers
  and the button. So the jump from the old cursor point is never motion with the button held.
- The `DragInput` SystemParam writes the button and motion events and the `Window` cursor position
  in one system. `DragOperation.window` is the resolved `Entity`. The optional window id exists only
  on the wire, in `DragMouseRequest.window`.

**No warp** (`support.rs`)
- `record_cursor_position(Mut<Window>, Vec2)` writes the cursor position through
  `bypass_change_detection`. `send_motion_events` and `DragInput::motion` use it.
- So the extras' own cursor writes do not mark `Window` changed. `window.cursor_position()` still
  returns each simulated position.

**Responses.** A response echoes `modifiers` only when the list is not empty. Requests without
`modifiers` behave as before.

**MCP** (`mcp/src/brp_tools/`)
- `Modifier` in `mouse.rs` derives `Serialize`, `Deserialize` and `JsonSchema`.
- `ClickMouseParams` and `DragMouseParams` carry `modifiers: Vec<Modifier>` with
  `#[serde(default, skip_serializing_if = "Vec::is_empty")]`. An empty list sends no field.
- MCP sends the list as given. The extras remove duplicates and echo the list in the raw result.
- An unknown name fails the MCP decode with the four valid names.
- `mcp/src/tool/parameters.rs` keeps array item `enum` values from inline enums and resolved item
  `$ref`s. So the registered `modifiers` items list `Shift`, `Control`, `Alt` and `Super`.
- `mcp/help_text/brp_extras_click_mouse.txt`, `brp_extras_drag_mouse.txt` and
  `brp_extras_move_mouse.txt` state the hold times, the drag start frame and the no-warp rule.

**Live checks**
- `.claude/integration_tests/input_modifiers.md` runs against the `extras_plugin` example.
- `.claude/scripts/integration_tests/mouse_test.sh` runs against the `mouse_test` example.

## Invariants

- A request without `modifiers` behaves exactly as before. The field is optional on the wire.
- Timed holds run on `Time<Real>`.
- `window.cursor_position()` returns the simulated position after a simulated move, focused or not.
- A modifier stays held until its last holder releases it. A drag does not release a button or a
  modifier that another request holds.
- Drag motion, `CursorMoved` and the `Window` position are written in one system with no deferred
  flush. Deferred writes reorder them against `sync_cursor_position`.
  `drag_motion_deltas_match_cursor_positions_in_both_system_orders` guards this.
- The extras never mark `Window` changed for a cursor write.

## Calibration and gotchas

- The modifiers release one frame after the button of the last holder.
- The mouse tests allow 6 frames past the drag frames for a drag to finish
  (`DRAG_COMPLETION_OVERHEAD_FRAMES` in `extras/src/mouse/tests.rs`).
- bevy_winit's `CachedWindow` is `pub(crate)` and keeps the old cursor position. Any later `Window`
  change can warp the OS cursor once, to the last simulated position.
- Bevy 0.20.1 `TextInputPlugin` (in `DefaultPlugins` through `UiWidgetsPlugins`) writes
  `ime_enabled` every PreUpdate with no compare. In an app with it, `Window` changes every frame.
  So the warp and the Wayland error still occur on each simulated move. The `extras_plugin` example
  logs about one error for each drag frame (31 for a 30-frame drag).
- `ButtonInput<KeyCode>` has no window. So the holder counts are for each modifier, not for each
  window.
- `ClickMouseResult.result` and `DragMouseResult.result` stay `Option<Value>`. The `ResultStruct`
  macro sets the result shape of every tool.
- macOS is not tested yet. A Mac test of `bevy_brp_extras` is still open.
- X11 is not tested. A warp there moves the user's real pointer.

## Why

- An agent needed two BRP calls sent together for a Shift+click, and could not time a drag with a
  modifier held at all. One field on the existing requests closes this gap with no new method.
- The holder count stops one request from releasing a key that an overlapping request still holds.
- The warp came from change detection, not from the move itself. bevy_winit warps when `Window`
  is changed and its cached cursor position differs. Real winit moves do not warp, because
  bevy_winit refreshes its cache after its own events. A write that bypasses change detection gives
  the simulated move the same result.
