# Input modifier integration tests

## Setup

These tests use the `extras_plugin` example and the updated MCP server from this branch.
The `mouse_test` example and `mouse.md` use a different tracker.

1. Reload the updated MCP server before these tests.
2. Launch the `test-app` package's `extras_plugin` example in debug mode on a free BRP port.
3. Record the branch, app PID, selected port, and log path.
4. Replace port `15702` in the requests below with the selected port.
5. Let each operation finish before the next request.
6. Record each request, full response, and new keyboard log lines.

The example logs `Key pressed: <KeyCode>` and `Key released: <KeyCode>` from `track_keyboard_input`.
No physical keyboard input should occur during each observation.
The response acknowledges the operation; it does not confirm completion of the button or modifier release.

## Shift click

1. Call `brp_extras_click_mouse` with these parameters.

   ```json
   {"button": "Left", "modifiers": ["Shift"], "port": 15702}
   ```

2. Confirm that the raw extras response contains `"button": "Left"` and `"modifiers": ["Shift"]`.
3. Confirm that the new log lines contain one `Key pressed: ShiftLeft` and one later `Key released: ShiftLeft`.

The button stays pressed for the default 100 ms click duration.
The modifier releases one frame after the button when no other request holds it.
Selection changes depend on the app; this example checks keyboard delivery and the response.

## Control drag

1. Call `brp_extras_drag_mouse` with these parameters.

   ```json
   {
     "button": "Left",
     "start": [100.0, 100.0],
     "end": [300.0, 200.0],
     "frames": 30,
     "modifiers": ["Control"],
     "port": 15702
   }
   ```

2. Confirm that the raw extras response contains the requested button, start, end, frames, and `"modifiers": ["Control"]`.
3. Confirm that the new log lines contain one `Key pressed: ControlLeft` and one later `Key released: ControlLeft`.

The drag moves to `start` on a separate frame before this drag presses its modifiers and button.
The keyboard log alone does not prove the frame order or the modifier hold during every drag frame.
The extras tests `drag_start_jump_is_not_motion_while_the_button_is_held` and `drag_with_control_holds_control_for_every_drag_frame` cover those assertions.

## Duplicate modifiers

1. Call `brp_extras_click_mouse` with these parameters.

   ```json
   {"button": "Left", "modifiers": ["Control", "Shift", "Control"], "port": 15702}
   ```

2. Confirm that the raw extras response contains exactly `"modifiers": ["Control", "Shift"]`, in that order.
3. Confirm that the new press log lines contain `ControlLeft`, then `ShiftLeft`, with one press for each key.
4. Confirm that the new release log lines contain one release for each key.

MCP forwards the requested list without a duplicate filter.
Extras removes duplicates and preserves the first occurrence order.

## Unknown modifier through direct BRP

The direct request checks extras validation, independently of the MCP enum decoder.

1. Set `INPUT_MODIFIERS_PORT` to the selected app port.
2. Send this request to the app.

   ```bash
   curl -sS "http://127.0.0.1:${INPUT_MODIFIERS_PORT}" \
     -H 'Content-Type: application/json' \
     --data '{"jsonrpc":"2.0","id":1,"method":"brp_extras/click_mouse","params":{"button":"Left","modifiers":["Hyper"]}}'
   ```

3. Confirm that the response has error code `-32602` (`INVALID_PARAMS`).
4. Confirm that the error message names both `modifiers` and `Hyper`.
5. Confirm that this request adds no modifier keyboard log lines.

## Cursor condition

Extras writes simulated cursor positions without marking `Window` changed.
A move alone therefore does not cause an OS cursor warp.
Another `Window` change can still cause a warp to the last simulated position.
Bevy 0.20.1's `TextInputPlugin` in `bevy_ui_widgets` writes `Window` every frame when `DefaultPlugins` includes it.
This example includes that plugin through `DefaultPlugins` when the feature is enabled.
It can still warp the cursor and log `could not set cursor position` for each move on Wayland.
The error is a known limit, not a failure of the modifier assertions above.

Overlapping requests in any window share a modifier hold.
The modifier releases one frame after the button of the last request that holds it.
The extras test `modifier_stays_held_until_the_last_window_releases_it` covers that behavior.

## Result record

1. Record each scenario as pass or fail with its request, response, and log evidence.
2. Record the platform and any cursor error lines separately from the modifier results.
3. Report any scenario that the environment prevents you from running.
