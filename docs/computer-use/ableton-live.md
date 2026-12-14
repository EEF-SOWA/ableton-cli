# Ableton Live 12 GUI Playbooks

Verified with Ableton Live 12.4 on macOS.

## Open a plug-in window

- Select the track. The device view shows the plug-in.
- Preferred: `ableton-cli plugin-window toggle --device <name>` (Command+Option+P). The device must be
  selected in Live first. It cannot open a window Live has not made yet in this session.
- First open in a session: `ableton-cli plugin-window open --track-index <t> --device-index <d>`
  (Detail View, select, then press the wrench through accessibility).
- Fallback: click the wrench icon in the plug-in's device title bar. `browser load` usually opens the
  window automatically.
- To close the window, click its close button. The first click often only focuses the window, so a
  second click may be needed.

## Expose plug-in parameters (Configure)

CLI route first: `set plugins params --available` lists the plug-in's parameter IDs, and
`set plugins configure` writes them into a saved set. Use the steps below only for an unsaved set.

1. Select the track and click the fold triangle in the plug-in's title bar to show its parameter
   panel.
2. Click `Configure`.
3. Open the plug-in window and touch each knob you want to expose. Wait about 0.7 s between
   knobs: touching knobs back to back registers only the first one.
4. Close the window and click `Configure` again to leave Configure mode.
5. Verify through the CLI:

       ableton-cli --output json device parameters list --track-index <track> --device-index <device>

   The exposed parameters are listed after `Device On` and can now be set with
   `device parameter set`.

## Map a modulator

CLI route first for Live's LFO: `set modulator map --slot <1-8> --target <target>` on a saved set,
then `live-set open`. Use the steps below for other modulators.

1. Load the modulator through the CLI, for example `browser search LFO`, then `browser load`.
   Set its rate, shape, and depth with `device parameter select` and `device parameter set-display`.
2. In the device view, click `Map` until it is filled orange (armed).
3. Click the target parameter's slider or knob. Clicking its label only selects the device.
4. Confirm that the `Map` slot now shows the target parameter's name.

## Draw arrangement automation

1. Switch to Arrangement view (`Tab` with the main window focused).
2. Turn on View -> Automation Mode. Single-key shortcuts can be swallowed, so the menu is more
   reliable.
3. In the track's automation chooser, pick the device and then the parameter.
4. Click directly on the automation line to add a breakpoint. A click off the line only moves the
   insert marker.
5. Add points at the section boundaries, then drag the inner point to the target value. Drags
   overshoot easily, so hold the mouse button, zoom to read the value tooltip, adjust, then release.
6. Check feedback-type targets (delay feedback, resonance) for runaway values above 100%.

## Save the set

Use the CLI: `ableton-cli live-set save` (File > Save Live Set). A set without a file opens the Save
dialog, so save it once by hand:

1. Press `Cmd+S`.
2. Choose the folder and type a file name. Live creates a `<name> Project` folder next to it.
3. Verify the result offline:

       ableton-cli --output json set lint --path "<saved set>.als"

## Return to arrangement playback

`session capture` leaves its take in the session slot and lights Back to Arrangement, so the take
plays over the arrangement on the next play.

1. Stop the take: `ableton-cli session stop-all-clips`.
2. Clear the button: `ableton-cli lom set song back_to_arranger false`, or
   `ableton-cli live-menu run Playback "Back to Arrangement"`.
3. Confirm with `ableton-cli lom get song` (`back_to_arranger` is false) before the next playback.

## Freeze and flatten a track

Use the CLI: `ableton-cli live-menu freeze N`, then
`ableton-cli live-menu run Edit "Unfreeze Track" --track N` to undo it, or
`ableton-cli live-menu run Edit Flatten --track N --yes` to replace the devices with the rendered
audio. Each command clicks the track's header first so the menu acts on that track. Check the exact
item names with `ableton-cli live-menu list Edit`.

If a menu item is missing, do it by hand:

1. Click the target track header so Live selects that track.
2. Right-click the track header and choose `Freeze Track`. Live greys the header while it renders.
3. Right-click the frozen header and choose `Flatten`. Live replaces the track devices with the
   rendered audio clip.
4. Undo with `Cmd+Z` when the devices must stay. Flatten keeps only the newest undo step.

Read `is_frozen` with `ableton-cli lom get track --track N` to confirm each step.

## Set clip follow actions

1. Select the Session clip in the clip slot.
2. Press `L` to show the Launch box in the Clip View.
3. Set `Follow Action`, both action slots, the chance values, and `Time`.
4. Confirm the fields in a screenshot. The clip object exposes launch mode and quantization only,
   so the CLI cannot read these values back.

## Input tips

- Knobs and sliders: use `left_mouse_down`, several small `mouse_move` steps, then `left_mouse_up`.
  A single fast `left_click_drag` is often ignored.
- Screenshots report a hidden helper process for plug-in windows. They still render, and no extra
  access grant is needed.
- After a GUI change, read it back through the CLI wherever possible instead of trusting the
  screenshot alone.
