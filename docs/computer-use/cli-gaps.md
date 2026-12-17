# CLI Gaps and Routes Around Them

Verified with Ableton Live 12.4, Remote Script 0.5.0, and Serum 2 (VST3).

Routes, cheapest first: a CLI command, a Live menu item through `live-menu run`, an offline `.als`
edit, then GUI only. `live-menu list [MENU]` prints every menu item and whether it is enabled; item
names change with state (`Freeze Track` becomes `Unfreeze Track`). Menu routes need macOS and
Accessibility permission; by default they bring Live to the front and move the pointer briefly.
Pass global `--headless` (or `ABLETON_CLI_HEADLESS=1`) to run `live-set` (`start`/`open`/`restart`/`hide`)
and single-track `live-menu` commands in the background without stealing focus or moving the pointer. `--track N` clicks
that track's header first, so the menu acts on it. Items with Bounce, Flatten or Delete in the name
need `--yes`.

If the terminal lacks the Accessibility grant for `osascript`, the dialog read and click, the menu clicks, and the `live-set open` check that the Set is loaded fall back to `agent-desktop`. Dialogs and menus are found by name or ref. `live-set open` can only compare the window title with the file name. agent-desktop does not expose Live's track headers, so `--track` and `live-menu freeze`, `bounce` and `ungroup` select the track with `view select` alone and skip the header click. In Live 12.4 (2026-12-05, Session view) the Edit menu followed `view select`: selecting an unfrozen track changed the item from Unfreeze Track to Freeze Track, and selecting the frozen track changed it back. In an earlier session it acted on the previously highlighted track, so check the result of destructive items such as Bounce. `live-menu group` needs the grant, because selecting a range takes two header clicks. `live-set save` and `restart --save` still need `osascript`.

| Operation | Route now | Why |
| --- | --- | --- |
| Freeze a track | CLI: `live-menu freeze N` | `Track.is_frozen` is read-only and Live exposes no freeze method |
| Unfreeze a track | CLI: `live-menu unfreeze N` | Same. Polls until `is_frozen` becomes false |
| Flatten a frozen track | CLI: `live-menu flatten N --yes`. Live 12.4.6 has no Edit > Flatten, so it runs Edit > Bounce Track in Place on the frozen track and returns `"via": "Bounce Track in Place"` | Live exposes no flatten method. Bounce also unfreezes the track, appends " (Bounce)" to its name and writes the audio to `Samples/Processed/Bounce` |
| Bounce a track in place | CLI: `live-menu bounce N --yes` | No API method |
| Save the set | CLI: `live-set save` saves in place. `song save --path new.als` saves as a new file through File > Save Live Set As | Live exposes no save method. `song save` uses the menu only on macOS without `--headless`. Otherwise it fails with `not_supported_by_live_api` |
| Back to arrangement | CLI: `lom set song back_to_arranger false`. Per track: `lom set track back_to_arranger false --track N` (needs a Live restart after updating the Remote Script). Menu fallback: `live-menu run Playback "Back to Arrangement"` | `session capture` lights the button and the take keeps playing over the arrangement; `session stop-all-clips` only stops the take. Setting the song property is not yet verified in Live |
| Clip follow actions | Offline: `set follow-action` on a saved set (session clip by scene, arrangement clip by start), then `live-set open`. GUI (Launch box, key `L`) for live edits | `Clip` exposes launch mode and quantization but no follow-action properties, and no menu item sets them |
| Arrangement automation in the open set | Offline: `set automation write` on a saved set, then `live-set open`. Plug-in parameters need `set plugins configure` first, then `--target device.<d>.param.<id>` | Live 12 refuses envelopes on arrangement clips, so the Remote Script writes session clip envelopes only |
| Pick a plug-in's internal preset | Offline: `set plugins preset --preset <file>` (`.fxp`/`.fxb`, `.vstpreset`, `.aupreset`), then `live-set open`. GUI for the plug-in's own browser ([plugins/serum-2.md](plugins/serum-2.md#load-a-preset)) | Preset browsers inside plug-ins are invisible to the Live API and the menu bar. VST2 presets were verified in Live; VST3 and AU preset files are not yet verified in Live |
| Edit plug-in sound parameters (oscillators, macros, internal FX, internal LFOs) | After Configure, CLI `device parameter set`. GUI for anything the plug-in does not expose as a parameter ([plugins/serum-2.md](plugins/serum-2.md#edit-macros-and-fx)) | Plug-ins with more than 128 parameters expose only `Device On` until they are configured |
| Configure (expose plug-in parameters to Live) | Offline: `set plugins params --available` for the IDs, `set plugins configure`, then `live-set open`. GUI fallback in [ableton-live.md](ableton-live.md#expose-plug-in-parameters-configure) | Configure mode is a device-title-bar button, not a menu item or API call. The set file keeps configured parameters in fixed slots |
| Map a modulator (LFO, Shaper, Envelope Follower) to a parameter | Offline for Live's LFO: `set modulator map --slot <1-8> --target <target>`, then `live-set open`. GUI for other modulators ([ableton-live.md](ableton-live.md#map-a-modulator)) | The Max for Live `Map` button cannot be pressed through the API or a menu. The LFO slot layout was recorded from Live 12.4, and other modulators use different patches |
| Export audio to a file | CLI: `song export audio --path out.wav` opens File > Export Audio/Video, presses Export with the dialog's current settings and fills the save panel. The dialog's fields stay GUI only. CLI alternatives that stay inside Live: `session capture-mix` and `session capture-tracks` record the main output in real time into clips | Live 12.4.6 has no `Application.export_audio`. `song export audio` uses the menu only on macOS without `--headless`. Otherwise it fails with `not_supported_by_live_api` |
| Replace a clip's audio file | CLI: `clip file replace` and `arrangement clip file replace` delete the clip, create an audio clip from the new file and restore its properties in one undo step. `result.lost` lists what is dropped (`warp_markers`, `envelopes`, and `neighbour_clips` in the arrangement). In the arrangement the new clip's length follows the new file, and `result.not_restored` then lists `end_time`. To keep them, go offline: `set clip replace-audio --path Set.als --out Set-v2.als --track-index N (--scene S \| --start B) --audio-path new.wav` (preserves warp markers, gain, and envelopes. Add `--clamp-markers` to cap clip and loop end markers at the replacement WAV length while preserving arrangement placement), then `live-set open` | Live 12.4.6 does not expose `Clip.replace_file`, so the Remote Script emulates it |
| Cue routing | CLI: `mixer cue-routing get\|set` read and set Live's Cue Out chooser through Accessibility. `available_routings` is null. An unknown name fails, lists the names seen and leaves the routing as it was | Live 12.4.6 does not expose the song's cue routing to scripts. The chooser route runs only on macOS without `--headless` |
| Clear a clip's groove | CLI: `clip groove clear T C` sets the clip's Groove chooser to None through Accessibility | Live's API cannot clear a groove. The chooser route runs only on macOS without `--headless` |
| Any other menu item | `live-menu list`, then `live-menu run MENU ITEM [--track N]` | Items that are greyed out or missing fail with an explicit error |

## What stays on the CLI

- Native device parameters: `device parameters list`, `device parameter set-display`, and
  `device parameter select`.
- Plug-in parameters that have been configured: they appear in `device parameters list` and accept
  `device parameter set`.
- Loading plug-ins and Max for Live devices: `browser search`, then `browser load`.
- Compressor sidechain routing: `device sidechain set`.
- Offline arrangement automation on a saved set: `set automation write`, including configured
  plug-in parameters.
- Offline Configure, preset loading and LFO mapping on a saved set: `set plugins configure`,
  `set plugins preset` and `set modulator map`.

## Limits that Computer Use does not remove

- `set automation write` reaches plug-in parameters only after they are configured.
- Offline commands edit a saved set. Changes to the open set need `live-set save` first and
  `live-set open` afterwards.
- `device sidechain` works on Compressor only.
- Live 12 modulators do not change a parameter's base value, so `device parameters list` cannot
  confirm a modulator mapping. Confirm it on screen: the modulator's `Map` slot shows the target
  name.
