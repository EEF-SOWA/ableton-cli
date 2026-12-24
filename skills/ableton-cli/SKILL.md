---
name: ableton-cli
description: Control and inspect Ableton Live with ableton-cli in non-interactive workflows. Use when an agent or script needs deterministic setup checks, transport control, track and clip operations, browser loading, and stable JSON command mappings.
---

# Ableton Live Control with ableton-cli

## Quick start

```bash
ableton-cli doctor
ableton-cli ping
ableton-cli song info
ableton-cli transport play
ableton-cli transport stop
```

## Commands

### Setup / Diagnostics

```bash
ableton-cli doctor
ableton-cli install-remote-script --yes
ableton-cli install-remote-script --dry-run
ableton-cli install-remote-script --yes --restart-live
ableton-cli install-skill --yes
ableton-cli install-skill --target claude --yes
ableton-cli install-skill --target cursor --yes
ableton-cli install-skill --dry-run
ableton-cli ping
ableton-cli wait-ready
```

After `install-remote-script --yes`, if behavior does not change immediately, reload the control surface in Ableton Preferences (`None` -> `AbletonCliRemote`) or restart Ableton Live.

To verify that the latest Remote Script is active, run `ableton-cli --output json ping` and confirm:
- `result.remote_script_version` is the expected version
- `result.supported_commands` includes the newly added command names

### Screenshot

```bash
ableton-cli live-dialog status      # macOS: dialog blocking Live (e.g. "recover your work?")
ableton-cli live-dialog recover     # click Recover; other dialogs are left alone
ableton-cli live-set start [--headless] [--path <als>]   # start Live, answer startup dialogs, wait for ping
ableton-cli live-set hide            # macOS: hide Live's windows in the background
ableton-cli live-set save            # macOS: File > Save Live Set (Set must have a file)
ableton-cli live-set open ~/Music/Idea.als   # --unsaved save|discard|fail (default fail; discard needs --yes)
ableton-cli live-set restart --save --yes    # quit, relaunch, reopen the Set, wait for ping; --recover, --path
ableton-cli --headless live-menu freeze 1    # global --headless (or ABLETON_CLI_HEADLESS=1): run in background without stealing focus
ableton-cli live-menu group 0 2     # macOS: Edit > Group Tracks. Brings Live forward and moves the pointer.
ableton-cli live-menu ungroup 3     # macOS: Edit > Ungroup Tracks. Moves the pointer.
ableton-cli live-menu freeze 1      # macOS: Edit > Freeze Track. Waits until frozen.
ableton-cli live-menu unfreeze 1    # macOS: Edit > Unfreeze Track. Waits until unfrozen.
ableton-cli live-menu flatten 1 --yes  # macOS: Edit > Flatten on a frozen track. Needs --yes. Live 12 has no Flatten: it bounces the frozen track and returns "via": "Bounce Track in Place".
ableton-cli live-menu bounce 1 --yes   # macOS: Edit > Bounce Track in Place. Needs --yes.
ableton-cli live-menu to-midi slice 1 0   # macOS: Create > Slice to New MIDI Track. Kinds: slice, melody, harmony, drums.
ableton-cli live-menu list [Edit]   # macOS: every Live menu item with its enabled state (read-only). Names change with state (Freeze/Unfreeze).
ableton-cli live-menu run Edit "Unfreeze Track" --track 1   # macOS: click any menu item; --track clicks that track's header first. Items that discard or replace data (Bounce, Flatten, Delete, Save As, New Live Set, Quit, Cut, Crop, Consolidate, Revert) need --yes.
ableton-cli screenshot
ableton-cli screenshot --path ~/Desktop/live.png
ableton-cli screenshot --window Live --path /tmp/live-window.png
ableton-cli screenshot --window Serum --path /tmp/serum.png
ableton-cli screenshot --region 0,0,1440,900 --path /tmp/live-region.png
```

Captures the screen with the macOS `screencapture` tool and prints the PNG path and byte size. `--window` matches a window title or owner (case-insensitive), picks the largest match, and captures that window alone, so overlapping windows stay out of the image. The terminal app needs Screen Recording permission.

`--window TEXT` captures one on-screen window whose title or owner contains the text. Use it for an open plug-in window, for example `ableton-cli screenshot --window Silk --path /tmp/silk.png`. The window must already be open: run `plugin-window toggle` below, or open it with the wrench icon in the device title bar. The command picks the largest matching window and reports its title in `result.window`. `--window` and `--region` cannot be combined.

### Plug-in window

```bash
ableton-cli plugin-window toggle --device Silk
ableton-cli plugin-window toggle --device Silk --app "Ableton Live 12 Suite"
ableton-cli plugin-window open --track-index 2 --device-index 1
```

`plugin-window open` opens a window Live has not made yet in this session (toggle cannot): it shows Detail View, selects the device, and presses the wrench (`TrackView.Device[N].TitleBar.PluginEdit`) through the accessibility tree. If the button is not reachable it fails and names the manual step: click the wrench in the device title bar.

Opens or closes the plug-in window of the device selected in Live, by sending Live's Command+Option+P shortcut. Select the device in Live first, because the shortcut acts on the selected device. The command brings Live to the front, checks the window list before and after, and fails with a hint if the state did not change. It needs Accessibility permission for the terminal app, and Screen Recording to read window titles.

### Shortcuts

```bash
ableton-cli shortcuts --query "option b" --limit 5
ableton-cli shortcuts --section "Session View"
```

Looks up the Live 12 keyboard shortcut table imported from the official manual. Each row carries both Windows and macOS keys, so read the `mac` field on this machine.

### LOM, arrangement, rack, view and record

```bash
ableton-cli lom get clip --track 0 --clip 1
ableton-cli lom set clip launch_mode trigger --track 0 --clip 1
ableton-cli lom get chain --device-track 0 --device 2 --chain 0
ableton-cli lom set song loop_length 8
ableton-cli lom get device --device-track 1 --device 0
ableton-cli lom get application
ableton-cli lom call song jump_to_next_cue
ableton-cli lom call clip audio_to_midi_clip melody_to_midi --track 2 --clip 0
ableton-cli lom call device record --device-track 1 --device 0
ableton-cli lom call simpler insert_slice 44100 --device-track 3 --device 0
ableton-cli lom call application press_current_dialog_button 0
ableton-cli lom query clip get_all_notes_extended --track 0 --clip 1
ableton-cli lom call clip duplicate_notes_by_id '[3,4]' 8 12 --track 0 --clip 1
ableton-cli lom query envelope value_at_time 2.0 --track 0 --clip 1 --device-track 0 --device 0 --parameter 4
ableton-cli lom get parameter --device-track 0 --device 0 --parameter 4
ableton-cli lom set groove timing_amount 60 --index 0
ableton-cli lom call browser preview_item query:Synths#Drift
ableton-cli lom describe device --device-track 1 --device 0
ableton-cli arrange duplicate-track 2
ableton-cli arrange duplicate-scene 3
ableton-cli arrange stop-track 1
ableton-cli arrange clip-to-arrangement 0 1 16
ableton-cli arrange cue-jump next
ableton-cli arrange jump-by -4
ableton-cli arrange reenable-automation
ableton-cli clip-edit duplicate-loop 0 1
ableton-cli clip-edit crop 0 1
ableton-cli rack chain-insert 1 0 --index 0
ableton-cli rack variation 1 0 store
ableton-cli rack randomize 1 0
ableton-cli rack param-reset 1 0 3
ableton-cli view select --track 0 --scene 2
ableton-cli view show arranger
ableton-cli view follow false
ableton-cli record status
ableton-cli record set --session-record
ableton-cli record capture-midi
```

`lom get` and `lom set` read or write whitelisted properties of a song, the Live application, a track, scene, clip, chain, drum pad, Simpler or any device. `lom get device` returns only the properties that device type has, such as Looper record length, EQ Eight modes, Wavetable oscillator choices or Drift modulation sources. `lom set` parses the value as JSON first, so `true`, `120.5` and `"trigger"` keep their type. Quote a value that must stay text, such as a track name that looks like a number. `--device-track` and `--device` select a device, and `--chain` or `--note` narrow it further.

Other kinds are `return_track`, `master_track` (track properties), `arrangement_clip` (clip properties, `--clip` is the arrangement clip index), `clip_slot` (also empty slots), `take_lane`, `groove` (a groove pool index) and `cue_point` (each selected with `--index`, plus `--track` for take lanes), `tuning_system`, `browser`, `parameter` (`--parameter`) and `envelope` (a session clip's automation envelope for one device parameter). Live objects in results come back as `{class, name}`, and value objects such as notes or beat times come back as their fields.

`lom query KIND METHOD [ARGS]...` runs only read-only methods, so it works under `--read-only`. `lom describe KIND` lists the whitelist for that object, the public Live names it does not cover (`unlisted`) and the whitelisted names this object lacks (`missing`).

`lom call KIND METHOD [ARGS]...` calls one whitelisted Live method, with arguments parsed like `lom set` values. An unknown method returns `INVALID_ARGUMENT` with the list of methods for that kind. A method missing from this Live version or device type returns `not_supported_by_live_api`. Live's `Live.Conversions` functions run through the clip, Simpler, drum pad and song kinds: `audio_to_midi_clip` (`harmony_to_midi`, `melody_to_midi` or `drums_to_midi`), `create_midi_track_with_simpler`, `create_drum_rack_from_audio_clip`, `sliced_simpler_to_drum_rack`, `create_midi_track_from_drum_pad` and `move_devices_on_track_to_new_drum_rack_pad`. `lom get application` reports open dialogs and CPU load, and `lom call application press_current_dialog_button N` answers the current dialog.

Only flags you pass are changed by `record set`. Live's count-in is read-only, so `record set --count-in` fails with `not_supported_by_live_api` and changes nothing. `clip-edit duplicate-loop` works on MIDI clips only, and `clip-edit crop` on a session audio clip fails with `not_supported_by_live_api`. `lom call`, `arrange reenable-automation`, `clip-edit crop` and `rack variation` can discard data. Use `--require-confirmation --yes` to guard them.

### Song / Session

```bash
ableton-cli song info
ableton-cli song new
ableton-cli song undo
ableton-cli song redo
ableton-cli song undo-step begin
ableton-cli song undo-step end
ableton-cli song save --path /tmp/demo.als
ableton-cli song export audio --path /tmp/demo.wav
```

Live's API has no new, save or export. On macOS without `--headless`, `song new`,
`song save --path` and `song export audio --path` use Live's File menu instead and return
`"via": "gui"`. With `--headless`, or on another OS, they fail with `not_supported_by_live_api`.
`song new` cancels Live's "save changes?" dialog and fails with `CONFIRMATION_REQUIRED`.
`song save --path` is Save As: the path must be absolute, end in `.als`, be in an existing
folder and not exist yet. The open Set becomes that file. Outside a Live project folder, Live
saves it in a new `<name> Project` folder, and `result.path` gives the real path.
`live-set save` saves in place.
`song export audio --path` uses the Export dialog's current settings, with the same path
rules minus the suffix. `result.files` lists every new file with the path's name stem.

```bash
ableton-cli song scale get
ableton-cli song scale set --root A --name Minor --mode
ableton-cli song build ./song.toml --plan
ableton-cli song capture
ableton-cli session info
ableton-cli session snapshot
ableton-cli session diff --from ./snapshot-before.json --to ./snapshot-after.json
ableton-cli session watch --interval-ms 500 --scope all --count 5
ableton-cli session events --events tempo,is_playing --count 5
ableton-cli session events --idle-timeout-ms 5000
ableton-cli session capture --track-index 0 --slot 0 --bars 8 --start 32 --set-routing
ableton-cli session capture-tracks --track-index 0 --track-index 3 --start 304 --bars 8 --bypass-main-devices
ableton-cli session capture-mix --start 4 --bars 8
ableton-cli session capture-direct --track-index 3 --tap post-fx --start 96 --bars 8
ableton-cli session stop-all-clips
```

### Tracks

```bash
ableton-cli tracks list
ableton-cli tracks create midi
ableton-cli tracks create midi --index 1
ableton-cli tracks create audio
ableton-cli tracks create audio --index 1
ableton-cli tracks delete 2
```

### Transport

```bash
ableton-cli transport play
ableton-cli transport stop
ableton-cli transport toggle
ableton-cli transport continue
ableton-cli transport tempo get
ableton-cli transport tempo set 128
ableton-cli transport tap-tempo
ableton-cli transport metronome get
ableton-cli transport metronome set true
ableton-cli transport position get
ableton-cli transport position set 32
ableton-cli transport rewind
```

### Arrangement

```bash
ableton-cli arrangement locator list
ableton-cli arrangement locator add 32 Chorus
ableton-cli arrangement locator delete 0
ableton-cli arrangement record start
ableton-cli arrangement record stop
ableton-cli arrangement clip create 0 --start 8 --length 4
ableton-cli arrangement clip create 0 --start 8 --length 4 --notes-json '[{"pitch":60,"start_time":0.0,"duration":0.5,"velocity":100,"mute":false}]'
ableton-cli arrangement clip create 1 --start 16 --length 8 --audio-path /tmp/loop.wav
ableton-cli arrangement clip list
ableton-cli arrangement clip list --track 0
ableton-cli arrangement clip notes add 0 0 --notes-file ./notes.json
ableton-cli arrangement clip notes get 0 0 --start-time 0.0 --end-time 4.0 --pitch 60
ableton-cli arrangement clip notes clear 0 0 --pitch 60
ableton-cli arrangement clip notes replace 0 0 --notes-json '[{"pitch":65,"start_time":0.25,"duration":0.5,"velocity":100,"mute":false}]'
ableton-cli arrangement clip notes import-browser 0 0 sounds/Bass\ Loop.alc --mode replace --import-length --import-groove
ableton-cli arrangement clip delete 0 0
ableton-cli arrangement clip delete 0 --start 8 --end 16
ableton-cli arrangement clip delete 0 --all
ableton-cli arrangement clip props get 0 0
ableton-cli arrangement clip loop set 0 0 --start 0 --end 16 --enabled true
ableton-cli arrangement clip marker set 0 0 --start-marker 0 --end-marker 16
ableton-cli arrangement clip warp get 0 0
ableton-cli arrangement clip warp set 0 0 --enabled true --mode beats
ableton-cli arrangement clip gain set 0 0 --db -6
ableton-cli arrangement clip transpose set 0 0 --semitones -1
ableton-cli arrangement clip file replace 0 0 --audio-path /tmp/replacement.wav
ableton-cli arrangement from-session --scenes "0:24,1:48"
```

To chop a slice out of an audio file, create the clip, then `loop set` the slice range
(the arrangement clip length follows the loop), then `marker set` the same range. Live
ignores a start marker past the loop end, so `marker set` before `loop set` fails with
`INVALID_ARGUMENT`; `marker set` and `loop set` read their values back and fail the same
way whenever Live does not apply the requested range.

### Remix / Audio Workflow

```bash
ableton-cli remix init --source /abs/anime_song.wav --project ./proj --rights-status private_test
ableton-cli remix inspect --project ./proj/remix_project.json
ableton-cli audio asset add --project ./proj/remix_project.json --role vocal --path /abs/vocal.wav
ableton-cli audio asset add --project ./proj/remix_project.json --role instrumental --path /abs/instrumental.wav
ableton-cli audio asset list --project ./proj/remix_project.json
ableton-cli audio asset remove --project ./proj/remix_project.json --role vocal --path /abs/vocal.wav
ableton-cli audio sections import --project ./proj/remix_project.json --sections "intro:1-8,verse:9-24,pre:25-32,chorus:33-48"
ableton-cli audio beatgrid import --project ./proj/remix_project.json --downbeats "0.0,1.395,2.790"
ableton-cli audio analyze --project ./proj/remix_project.json --detect bpm,key --manual-bpm 172 --manual-key "A minor"
ableton-cli remix set-target --project ./proj/remix_project.json --bpm 174 --key "F minor"
ableton-cli remix plan --project ./proj/remix_project.json --style anime-club
ableton-cli remix arrange --project ./proj/remix_project.json --form anime-dnb
ableton-cli remix import-assets --project ./proj/remix_project.json --to-arrangement
ableton-cli remix apply --project ./proj/remix_project.json --dry-run
ableton-cli remix apply --project ./proj/remix_project.json --yes
ableton-cli remix generate drums --project ./proj/remix_project.json --style dnb --section chorus_drop --humanize 0.3 --seed 42
ableton-cli remix generate bass --project ./proj/remix_project.json --pattern offbeat --key "F minor" --follow-chords
ableton-cli remix generate chords --project ./proj/remix_project.json --progression "i-VI-III-VII" --key "F minor" --voicing drop2
ableton-cli remix generate chords --project ./proj/remix_project.json --progression "Cmaj7 A7 Dm7 G7" --apply --track 2 --clip 0
ableton-cli remix vocal-chop --project ./proj/remix_project.json --source vocal --section chorus --slice 1/8 --create-trigger
ableton-cli remix mastering profile list
ableton-cli remix mastering target set --project ./proj/remix_project.json --profile anime-club-demo --true-peak-dbtp-max -1.0
ableton-cli remix mastering reference add --project ./proj/remix_project.json --path ./refs/reference.wav --role commercial-reference --id ref-main
ableton-cli remix mastering reference list --project ./proj/remix_project.json
ableton-cli remix mastering reference remove --project ./proj/remix_project.json --id ref-main
ableton-cli remix mastering report add --project ./proj/remix_project.json --kind loudness --report ./proj/reports/remix_loudness.json
ableton-cli remix mastering plan --project ./proj/remix_project.json --target anime-club-demo --chain utility,eq8,compressor,limiter
ableton-cli remix mastering apply --project ./proj/remix_project.json --dry-run
ableton-cli remix mastering apply --project ./proj/remix_project.json --yes
ableton-cli remix mastering qa --project ./proj/remix_project.json --render ./renders/remix.wav --strict
ableton-cli audio stems list --project ./proj/remix_project.json
ableton-cli audio render --spec ./kick.toml --out /tmp/kick.wav --seed 42
ableton-cli remix qa --project ./proj/remix_project.json --include-mastering --render ./renders/remix.wav
ableton-cli remix export-plan --project ./proj/remix_project.json --target /abs/out/remix.wav
```

Remix commands are manifest-first. Use `remix plan` and `remix apply --dry-run` before writing to Live. Store only cleared, private-test, or original material in remix manifests.

Mastering workflow is measurement-first:
- Loudness, spectrum, band-share and reference measurement come from the `analysis` plugin
  (needs `ffmpeg` and `ffprobe`). It is not published yet, so if `plugins list` does not show
  `analysis`, do not try to install it. Measure with external `ffmpeg`/`ffprobe` instead, or
  register JSON reports the user supplies with `remix mastering report add`.
- After every render, write `analysis loudness analyze` and `analysis spectrum analyze`
  reports with `--report-out`, register each with `remix mastering report add --kind
  loudness|spectrum|reference_compare --report <json>`, then run `remix mastering qa`.
  `report add` rejects a report missing a field QA reads.
- Do not chase LUFS by increasing limiter pressure when true peak is close to ceiling.
- Treat large spectrum deltas as mix/stem issues before using master EQ compensation.
- `session capture-tracks` records the MAIN output with each track soloed, so returns
  (reverb, delay), the main fader and main devices are in each file. For a track's own
  signal use `session capture-direct --track-index N --tap pre-fx|post-fx|post-mixer`; its
  `start_beat` is the bar the recording actually began on.
- To find which track owns a band, run `session capture-tracks` per section (it solos each
  track into a temporary capture track and restores solos, the temporary track, and any
  bypassed main devices even on failure), then pass each `captures[].label` and
  `captures[].file_path` to `analysis spectrum shares --stem LABEL=PATH`.
- `session capture` and `session capture-tracks` need `--start` (in beats) at least one bar
  in: playback starts first, the playhead moves one bar before `--start`, and launch
  quantization begins the recording at `--start`. The result reports `recorded_start_beat`;
  a recording that began elsewhere (launch quantization other than 1 Bar) fails with
  `step: verify_recorded_start`.
- Run `remix mastering apply --dry-run` before `--yes`.
- Pick device/preset targets from `browser search`; do not assume fixed URI availability.
- If a standard effect wrapper fails on locale/device-variant parameter names, switch to generic parameter list/set commands.

### Offline Live Set Files

```bash
ableton-cli set inspect --path ./Song\ Project/Song.als
ableton-cli set lint --path ./Song\ Project/Song.als
ableton-cli set diff --from ./Song\ Project/Song.als --to ./Song\ Project/Song-v2.als
ableton-cli set automation write --path ./Song\ Project/Song.als --out ./Song\ Project/Song-auto.als --track-index 0 --target device.1.Frequency --points-json '[{"time":0,"value":500},{"time":64,"value":8000}]'
ableton-cli set tempo set --path ./Song\ Project/Song.als --out ./Song\ Project/Song-128.als --bpm 128
ableton-cli set tempo set --path ./Song\ Project/Song.als --out ./Song\ Project/Song-124.als --bpm 124 --keep-seconds --anchor-beat 64
ableton-cli set plugins list --format vst3
ableton-cli set plugins params --path ./Song\ Project/Song.als --track-index 0 --device-index 0 --available
ableton-cli set plugins configure --path ./Song\ Project/Song.als --out ./Song\ Project/Song-cfg.als --track-index 0 --device-index 0 --parameter MasterVol --parameter "Fil Cutoff"
ableton-cli set automation write --path ./Song\ Project/Song-cfg.als --out ./Song\ Project/Song-cut.als --track-index 0 --target device.0.param.45 --points-json '[{"time":0,"value":0.2},{"time":32,"value":0.9}]'
ableton-cli set plugins preset --path ./Song\ Project/Song.als --out ./Song\ Project/Song-preset.als --track-index 0 --device-index 0 --preset ./Presets/Lead.fxp
ableton-cli set modulator map --path ./Song\ Project/Song.als --out ./Song\ Project/Song-lfo.als --track-index 0 --device-index 1 --slot 1 --target device.0.param.45
ableton-cli set automation write --path ./Song\ Project/Song.als --out ./Song\ Project/Song-sends.als --track-name Keys --target send.0 --points-json '[{"time":0,"value":0.1},{"time":32,"value":0.6}]'
ableton-cli set automation write --path ./Song\ Project/Song.als --out ./Song\ Project/Song-tempo.als --main --target mixer.tempo --points-json '[{"time":0,"value":120},{"time":128,"value":132}]'
ableton-cli set automation shape --path ./Song\ Project/Song.als --out ./Song\ Project/Song-curve.als --main --target mixer.tempo --shape scurve --from 120 --to 132 --start 0 --length 32 --resolution 8
ableton-cli set locators replace --path ./Song\ Project/Song.als --out ./Song\ Project/Song-loc.als --locators-json '[{"time":0,"name":"Intro"},{"time":32,"name":"Drop"}]'
ableton-cli set group create --path ./Song\ Project/Song.als --out ./Song\ Project/Song-grp.als --name Drums --track-index 0 --track-index 1
ableton-cli set clip replace-audio --path ./Song\ Project/Song.als --out ./Song\ Project/Song-swap.als --track-index 0 --scene 0 --audio-path ./Samples/Vocal-v2.wav
ableton-cli set follow-action --path ./Song\ Project/Song.als --out ./Song\ Project/Song-fa.als --track-name Keys --scene 0 --action-a stop --chance-a 50
```

`set` commands read `.als` files directly and never contact Live. They accept Live 12
sets only (`SET_SCHEMA_UNSUPPORTED` otherwise) and fail with `SET_FILE_INVALID` for
files that are not gzip-compressed Live Set XML. `set lint` exits `20` with
`SET_INTEGRITY_FAILED` when the set has integrity errors (duplicate or dangling global
IDs, bad `NextPointeeId`); missing project samples are warnings, and library samples
are counted in `result.media` as unchecked, not verified. `set inspect` reports the
effective tempo, which follows arrangement tempo automation over the manual value.

`set automation write` is the way to write arrangement automation; the Remote Script can
only write session clip envelopes.

Automation in a composition workflow:

- Clip-level changes (a filter sweep inside one clip): `clip envelope set|shape` on a
  session clip. Live 12 refuses clip envelopes on arrangement clips
  (`create_automation_envelope` raises "Not a session clip"), and
  `arrangement from-session` copies notes into new clips, so session envelopes do not
  carry over to the arrangement.
- Arrangement automation: save the Set first (`live-set save`, or `song save --path` on
  macOS), then `set automation write`.

`set automation write` writes a new set (`--out` must not exist and its
directory must exist; save the open set in Live first, then open the output in Live).
Pass exactly one of `--track-index`, `--track-name`, `--return-track-index`, `--main`.
Targets: `mixer.volume`, `mixer.pan`, `mixer.tempo` (`--main` only), `send.<return index>`,
`device.<device index>.<parameter XML tag>`. Values are Live's internal parameter values,
not the normalized values `track volume set` / `track send set` take: volume and sends are
linear gain (1.0 = 0 dB, 0.5 = about -6 dB) and device frequencies are in Hz. They are
validated against the parameter's range; on/off and choice parameters are rejected, and
an unknown device tag fails with `details.available_parameters`. It replaces any lane for
the same parameter and is blocked by `--read-only`.

### Track

```bash
ableton-cli track info --track-index 0
ableton-cli track volume get --track-index 0
ableton-cli track volume set 0.7 --track-index 0
ableton-cli track name set "Lead Synth" --track-index 0
ableton-cli track mute get --track-index 0
ableton-cli track mute set true --track-index 0
ableton-cli track solo get --track-index 0
ableton-cli track solo set true --track-index 0
ableton-cli track arm get --track-index 0
ableton-cli track arm set false --track-index 0
ableton-cli track panning get --track-index 0
ableton-cli track panning set --track-index 0 -- -0.25
ableton-cli track meter get --track-index 0 --samples 20 --interval-ms 50
ableton-cli track send get 1 --track-index 0
ableton-cli track send set 1 0.6 --track-index 0
ableton-cli track routing input get --selected-track
ableton-cli track routing input set --type Ext.\ In --channel 1/2 --track-index 0
ableton-cli track routing output get --track-index 0
ableton-cli track routing output set --type Master --channel 3/4 --track-index 0
```

Ref-aware commands use selector flags, not positional indexes.
Track selectors: `--track-index`, `--track-name`, `--selected-track`, `--track-query`, `--track-ref`
(`device` commands also accept `--return-track-index`, `--return-track-name`).
Device selectors: `--device-index`, `--device-name`, `--selected-device`, `--device-query`, `--device-ref`.
Parameter selectors: `--parameter-index`, `--parameter-name`, `--parameter-query`, `--parameter-key`, `--parameter-ref`.
Reuse `stable_ref` values emitted by `tracks list`, `track info`, synth/effect finds, and parameter listings when you need an exact session-local target.

### Return Track

```bash
ableton-cli return-tracks rename 0 "Vocal Reverb"
ableton-cli return-tracks list
ableton-cli return-tracks create
ableton-cli return-tracks delete 2
ableton-cli return-track volume get 0
ableton-cli return-track volume set 0 0.5
ableton-cli return-track mute get 0
ableton-cli return-track mute set 0 true
ableton-cli return-track solo get 0
ableton-cli return-track solo set 0 false
ableton-cli return-track meter get 0 --samples 20 --interval-ms 50
```

### Master / Mixer

```bash
ableton-cli master info
ableton-cli master volume get
ableton-cli master volume set 0.85
ableton-cli master panning get
ableton-cli master panning set -- 0.0
ableton-cli master meter get --samples 20 --interval-ms 50
ableton-cli master devices list
ableton-cli device insert Limiter --main
ableton-cli device parameters list --main --device-name "Glue Compressor"
ableton-cli device learn --track-index 0 --device-index 0 --name cutoff --duration-ms 5000
ableton-cli device parameter set 0.4 --track-index 0 --device-index 0 --parameter-name alias:cutoff

`device learn` refuses to replace an alias bound to a different parameter unless `--force` is
given. `--parameter-name alias:<name>` fails when the target device is not the one the alias was
learned on.
ableton-cli device parameter set-display --main --device-name "Glue Compressor" --parameter-name Threshold -- -10
ableton-cli device parameter select 4 --main --device-name "Glue Compressor" --parameter-name Ratio
ableton-cli device move --to-index 0 --main --device-index 2
ableton-cli device delete --main --device-index 3
ableton-cli master effect eq8 keys
ableton-cli master effect eq8 set 0.42 --device-query "EQ Eight" --parameter-key band1_gain
ableton-cli master effect eq8 observe --device-query "EQ Eight"
ableton-cli master effect limiter keys
ableton-cli master effect limiter set 0.4 --device-query "Limiter" --parameter-key ceiling
ableton-cli master effect limiter observe --device-query "Limiter"
ableton-cli master effect compressor keys
ableton-cli master effect compressor set 0.3 --device-query "Compressor" --parameter-key ratio
ableton-cli master effect compressor observe --device-query "Compressor"
ableton-cli master effect utility keys
ableton-cli master effect utility set 0.5 --device-query "Utility" --parameter-key gain
ableton-cli master effect utility observe --device-query "Utility"
ableton-cli mixer audit
ableton-cli mixer crossfader get
ableton-cli mixer crossfader set -- -0.2
ableton-cli mixer cue-volume get
ableton-cli mixer cue-volume set 0.75
ableton-cli mixer cue-routing get
ableton-cli mixer cue-routing set Ext.\ Out
```

On macOS without `--headless`, `mixer cue-routing get|set` read and set Live's Cue Out
chooser, and `available_routings` is null. An unknown name fails, lists the names seen, and
leaves the routing as it was. With `--headless`, or on another OS, they fail with
`not_supported_by_live_api`.

### Clip

```bash
ableton-cli clip create 0 0 --length 4
ableton-cli clip notes add 0 0 --notes-json '[{"pitch":60,"start_time":0.0,"duration":0.5,"velocity":100,"mute":false}]'
ableton-cli clip notes add 0 0 --notes-file ./notes.json
ableton-cli clip notes add 0 0 --pattern "c3 ~ [e3 g3] c4*2" --pattern-length 4
ableton-cli clip notes get 0 0 --start-time 0.0 --end-time 4.0 --pitch 60
ableton-cli clip notes clear 0 0 --start-time 0.0 --end-time 1.0
ableton-cli clip notes replace 0 0 --notes-json '[{"pitch":65,"start_time":0.25,"duration":0.5,"velocity":100,"mute":false}]' --start-time 0.0 --end-time 1.0
ableton-cli clip notes update 0 0 --notes-json '[{"note_id":3,"velocity":90,"probability":0.75}]'
ableton-cli clip notes import-browser 0 1 sounds/Bass\ Loop.alc --mode replace --import-length --import-groove
ableton-cli clip notes import-midi 0 0 --file ./riff.mid --mode replace
ableton-cli clip notes export-midi 0 0 --out /tmp/riff.mid
ableton-cli clip notes groove extract 0 0 --grid 1/16 --out groove.json
ableton-cli clip chords set 0 0 --key "A minor" --progression "i | VI | III | VII" --voicing close --rhythm "x~x~"
ableton-cli clip melody set 0 0 --notation compact --text "c3:8 e3:8 g3:4. r:8 c4:4"
ableton-cli clip notes quantize 0 0 --grid 1/16 --strength 0.8 --start-time 0.0 --end-time 4.0
ableton-cli clip notes humanize 0 0 --timing 0.05 --velocity 5
ableton-cli clip notes velocity-scale 0 0 --scale 1.1 --offset -3
ableton-cli clip notes transpose 0 0 --semitones 2 --start-time 0.0 --end-time 4.0
ableton-cli clip notes transpose-in-scale 0 0 --root C --scale major --degrees 1
ableton-cli clip notes arpeggiate 0 0 --mode up --rate 1/16 --gate 0.9
ableton-cli clip notes arpeggiate 0 0 --mode random --seed 42
ableton-cli clip notes euclidean 0 0 --pitch 36 --steps 16 --pulses 5 --length 4 --mode replace
ableton-cli clip notes ratchet 0 0 --division 2 --probability 1.0
ableton-cli clip notes ratchet 0 0 --division 4 --probability 0.6 --seed 42
ableton-cli clip notes retrograde 0 0 --loop-length 4
ableton-cli clip notes apply-groove 0 0 --groove-file groove.json --timing-amount 1.0 --velocity-amount 0.5
ableton-cli clip notes analyze 0 0 --key "C major" --window-beats 4
ableton-cli clip envelope set 0 0 --points-json '[{"time":0.0,"value":0.1},{"time":4.0,"value":0.9}]' --device-index 0 --parameter-key filter_cutoff
ableton-cli clip envelope shape 0 0 --device-index 0 --parameter-key filter_cutoff --shape ramp --from 0.1 --to 0.9 --start 0 --length 4 --resolution 16
ableton-cli clip envelope clear 0 0 --device-index 0 --parameter-key filter_cutoff
ableton-cli clip envelope clear 0 0 --all
ableton-cli clip groove get 0 0
ableton-cli clip groove set 0 0 grooves/Hip\ Hop\ Boom\ Bap\ 16ths\ 90\ bpm.agr
ableton-cli clip groove amount set 0 0 0.6
ableton-cli clip groove clear 0 0
ableton-cli clip name set 0 0 "Hook"
ableton-cli clip name set-many 0 --map "1:Main,2:Var,5:Peak"
ableton-cli clip fire 0 0
ableton-cli clip stop 0 0
ableton-cli clip active get 0 0
ableton-cli clip active set 0 0 false
ableton-cli clip color get 0 0
ableton-cli clip color set 0 0 16711680
ableton-cli clip duplicate 0 0 1
ableton-cli clip duplicate-many 0 0 --to 2,4,5,6
ableton-cli clip place-pattern 0 --clip 0 --scenes Intro,Drop,Peak
ableton-cli audio transient analyze --path ./loops/drum-break.wav --bpm 174 --max-slices 16
ableton-cli audio groove extract --path ./loops/drum-break.wav --bpm 174 --grid 1/16 --out groove.json
ableton-cli clip cut-to-drum-rack --source-file ./loops/drum-break.wav --transient --bpm 174 --max-slices 16 --create-trigger-clip --trigger-clip-slot 1
ableton-cli clip cut-to-drum-rack --source-track 1 --source-clip 0 --slice-count 8 --create-trigger-clip --trigger-clip-slot 1
ableton-cli clip props get 0 0
ableton-cli clip loop set 0 0 --start 0 --end 16 --enabled true
ableton-cli clip marker set 0 0 --start-marker 0 --end-marker 16
ableton-cli clip warp get 0 0
ableton-cli clip warp set 0 0 --enabled true --mode complex-pro
ableton-cli clip warp conform 0 0 --source-bpm 174 --target-bpm 168 --profile full-mix --verify
ableton-cli clip warp-marker list 0 0
ableton-cli clip warp-marker add 0 0 --beat-time 33.0
ableton-cli clip warp-marker add 0 0 --beat-time 33.0 --sample-time 12.345
ableton-cli clip warp-marker move 0 0 --beat-time 33.0 --distance -0.5
ableton-cli clip warp-marker remove 0 0 --beat-time 33.0
ableton-cli clip gain set 0 0 --db -3.0
ableton-cli clip transpose set 0 0 --semitones 2
ableton-cli clip file replace 0 0 --audio-path /tmp/replacement.wav
ableton-cli clip file path get 0 0
ableton-cli clip delete 0 0
```

`clip file replace` and `arrangement clip file replace` delete the clip, create an audio clip
from the new file, and restore the clip's properties in one undo step. The result lists
`restored`, `not_restored` and `lost` (for example `warp_markers`, `envelopes`, and for an
arrangement clip `neighbour_clips`). On macOS without `--headless`, `clip groove clear` sets
the clip's Groove chooser to None. With `--headless`, or on another OS, it fails with
`not_supported_by_live_api`.

### Scenes

```bash
ableton-cli scenes list
ableton-cli scenes create
ableton-cli scenes create --index 1
ableton-cli scenes name set 1 "Build"
ableton-cli scenes fire 1
ableton-cli scenes move 1 2
ableton-cli scenes delete 1
```

`scenes move` inserts a scene, duplicates each clip into it, copies the scene properties and
deletes the old scene, all in one undo step. If it stops partway, one undo in Live reverts it.

### Browser

```bash
ableton-cli browser tree all
ableton-cli browser rescan
ableton-cli browser items-at-path drums/Kits
ableton-cli browser item drums/Kits
ableton-cli browser item query:Synths#Operator
ableton-cli browser categories all
ableton-cli browser items drums/Kits --item-type loadable --limit 100 --offset 0
ableton-cli browser search drift --item-type loadable
ableton-cli browser search "Drum Rack" --path drums --item-type loadable --limit 10
ableton-cli browser search "Kit" --path drums --item-type loadable --limit 10
ableton-cli browser load 0 query:Synths#Operator
ableton-cli browser load 0 instruments/Drift
ableton-cli browser load return:0 <effect-uri-from-search>
ableton-cli browser load-main "query:Plugins#VST3:<vendor>:<plugin>"
ableton-cli browser load-drum-kit 0 <rack-uri-from-search> --kit-uri <kit-uri-from-search>
ableton-cli browser load-drum-kit 0 <rack-uri-from-search> --kit-path <kit-path-from-search>
```

For composition workflows, do not hard-code Drum Rack or kit targets. First run
`ableton-cli --timeout-ms 15000 --output json wait-ready`, then use `browser search`
to select exact `uri` or `path` values from the active Live browser catalog before calling
`browser load-drum-kit` or `browser load`.
After Live rescans plug-ins in Preferences, run `browser rescan` so cached
`browser search` results include the new devices without restarting Live.

### Batch

```bash
ableton-cli batch run --steps-file ./steps.json
ableton-cli batch run --continue-on-error --steps-file ./steps.json
ableton-cli batch run --steps-json '{"steps":[{"name":"song_info","args":{}}]}'
echo '{"steps":[{"name":"song_info","args":{}}]}' | ableton-cli batch run --steps-stdin
ableton-cli batch stream
echo '{"id":"req-1","steps":[{"name":"song_info","args":{}}]}' | ableton-cli batch stream
```

### Device

```bash
ableton-cli device parameter set 0.25 --track-index 0 --device-index 0 --parameter-index 0
ableton-cli device chains list --track-index 0 --device-index 0
ableton-cli device macro list --track-index 0 --device-index 0
ableton-cli device macro set 0 64.0 --track-index 0 --device-index 0
ableton-cli device parameter set 0.5 --track-index 0 --device-ref device:12 --parameter-index 0
ableton-cli device parameters list --track-name Vox --device-name "Auto Shift"
ableton-cli device parameter set-display --track-name Bass --device-name Compressor --parameter-name Threshold -- -18
ableton-cli device parameter select RMS --track-name Bass --device-name Compressor --parameter-name Model
ableton-cli device parameter select 1/32 --track-name Drums --device-name "Beat Repeat" --parameter-name Grid
ableton-cli device active get --track-index 0 --device-index 1
ableton-cli device active set false --track-index 0 --device-index 1
ableton-cli device preset list --track-name Vox --device-index 0
ableton-cli device preset set 2 --track-name Vox --device-index 0
ableton-cli device sidechain get --track-name Bass --device-name Compressor
ableton-cli device sidechain set --type "1-Kick" --channel "Post FX" --track-name Bass --device-name Compressor
ableton-cli device insert Compressor --track-name Bass
ableton-cli device insert "Auto Shift" --index 0 --track-name Vox
ableton-cli device move --to-index 0 --track-index 0 --device-index 2
ableton-cli device delete --track-index 0 --device-index 2
ableton-cli device insert "Hybrid Reverb" --return-track-index 0
ableton-cli device parameters list --return-track-name A-Reverb --device-index 0
ableton-cli device parameter set-display 4.5 --return-track-index 0 --device-index 0 --parameter-name Decay
```

Every `device` command also takes `--return-track-index` or `--return-track-name` in place of
the track selector, to reach devices on return tracks, or `--main` for the main (master) track.
Results then report `"track": {"kind": "return", "index": N}` or `"track": {"kind": "main"}`
instead of an integer. Main-track devices have no separate `master device ...` commands: use
`device ... --main` (plus `master devices list` and the typed `master effect <type>` wrappers).

`device parameters list` works on any device, including VST/AU plug-ins and Max for Live
devices: it reports each parameter's `display` string, `value_items` for choice parameters
(`is_quantized: true`), and `step_labels` for stepped parameters. Pick the write command by
what the listing reports:

- `value_items` or `step_labels` present -> `device parameter select <label>`. Stepped
  parameters (Beat Repeat Grid/Interval/Gate, Glue Compressor Ratio/Attack/Release, Auto Pan
  Rate) are not quantized in Live, but every integer raw value has its own label (`1/32`, `4`);
  Live rejects `set-display` for them, which fails with `INVALID_ARGUMENT`.
- Otherwise (continuous) -> `device parameter set-display` in display units (dB, Hz, ms, %).
- `device parameter set` writes the raw value; every write result reports the new `display`.
`device sidechain` works on Compressor only, because Live exposes sidechain routing to
scripts for that device alone; take `--type`/`--channel` exactly from `device sidechain get`.
`device insert` needs Live 12.3+ and accepts native Live device names only; use
`browser load` for plug-ins and Max for Live devices. For pitch correction, insert
Auto Shift and set `song scale set` so it can follow the Set's scale.
`device move --to-index` is the device's final index on its track (`0..device_count-1`), in
either direction: on `[A, B, C]`, moving `A` with `--to-index 2` gives `[B, C, A]`.

### Synth

```bash
ableton-cli synth find
ableton-cli synth find --track 0 --type wavetable
ableton-cli synth parameters list --track-index 0 --device-index 0
ableton-cli synth parameter set 0.5 --track-index 0 --device-index 0 --parameter-index 0
ableton-cli synth observe --track-index 0 --device-index 0
ableton-cli synth wavetable keys
ableton-cli synth wavetable set 0.6 --track-index 0 --device-index 0 --parameter-key filter_cutoff
ableton-cli synth wavetable observe --track-index 0 --device-index 0
ableton-cli synth drift keys
ableton-cli synth drift set 0.4 --track-index 0 --device-index 0 --parameter-key drift_amount
ableton-cli synth drift observe --track-index 0 --device-index 0
ableton-cli synth meld keys
ableton-cli synth meld set 0.3 --track-index 0 --device-index 0 --parameter-key spread_amount
ableton-cli synth meld observe --track-index 0 --device-index 0
```

### Effect

```bash
ableton-cli effect find
ableton-cli effect find --track 0 --type eq8
ableton-cli effect parameters list --track-index 0 --device-index 0
ableton-cli effect parameter set 0.5 --track-index 0 --device-index 0 --parameter-index 0
ableton-cli effect parameter set --track-index 0 --device-index 0 --parameter-index 7 -- -2.0
ableton-cli effect observe --track-index 0 --device-index 0
ableton-cli effect eq8 keys
ableton-cli effect eq8 set 0.6 --track-index 0 --device-index 0 --parameter-key band1_freq
ableton-cli effect eq8 observe --track-index 0 --device-index 0
ableton-cli effect limiter keys
ableton-cli effect limiter set 0.4 --track-index 0 --device-index 0 --parameter-key ceiling
ableton-cli effect limiter observe --track-index 0 --device-index 0
ableton-cli effect compressor keys
ableton-cli effect compressor set 0 0 ratio 0.5
ableton-cli effect compressor observe 0 0
ableton-cli effect auto-filter keys
ableton-cli effect auto-filter set 0 0 lfo_rate 0.25
ableton-cli effect auto-filter observe 0 0
ableton-cli effect reverb keys
ableton-cli effect reverb set 0 0 size 0.55
ableton-cli effect reverb observe 0 0
ableton-cli effect utility keys
ableton-cli effect utility set 0 0 width 0.75
ableton-cli effect utility observe 0 0
ableton-cli effect roar keys
ableton-cli effect roar set 0.5 --track-index 0 --device-index 0 --parameter-key drive
ableton-cli effect roar observe --track-index 0 --device-index 0
ableton-cli effect hybrid-reverb keys
ableton-cli effect hybrid-reverb set 0.4 --track-index 0 --device-index 0 --parameter-key decay
ableton-cli effect hybrid-reverb observe --track-index 0 --device-index 0
ableton-cli effect shifter keys
ableton-cli effect shifter set 0.5 --track-index 0 --device-index 0 --parameter-key dry_wet
ableton-cli effect shifter observe --track-index 0 --device-index 0
```

### Config / Completion

```bash
ableton-cli config init
ableton-cli config init --dry-run
ableton-cli config show
ableton-cli config set protocol_version 3
ableton-cli completion
ableton-cli --install-completion
ableton-cli --show-completion
```

### Plugins

```bash
ableton-cli plugins list
ableton-cli plugins info <name>
ableton-cli --plan plugins install https://github.com/<owner>/<repo>
ableton-cli plugins install https://github.com/<owner>/<repo> --ref v1.2.0
ableton-cli plugins update <name> --ref <branch|tag|sha>
ableton-cli plugins uninstall <name>
ableton-cli plugins sync
```

- Installed plugins add top-level groups (`ableton-cli <plugin> ...`); `plugins list`
  shows their commands and declared side effects. Plugin commands use the same envelope,
  exit codes, `--plan`, `--read-only` and `--require-confirmation` rules as core commands.
- Plugin error codes are prefixed with the plugin name (`ACE_STEP_GENERATION_FAILED`). A plugin
  that fails to load answers every call with `PLUGIN_LOAD_FAILED`; core commands keep working.
- Installing runs third-party code. Run `--plan plugins install` first: it shows the commit the
  ref resolves to without installing. Installs are pinned to that commit.
- When `doctor` reports plugins `out_of_sync` (the environment lost them, e.g. after reinstalling
  ableton-cli), run `plugins sync`.

## Operational notes

- `track|return-track|master meter get` read output meters on Live's 0.0-1.0 meter scale (not dB),
  `--samples` times `--interval-ms` apart, and report `peak`/`mean` per channel. Meters read 0.0
  while stopped, so check `is_playing` in the result before treating a reading as silence.
  Tracks with MIDI output have only `level`; their `left` and `right` are `null`.

- For positional numeric arguments that begin with `-`, put all options first and insert `--` right before the value (options after `--` are read as positional arguments).
  - Example: `ableton-cli track panning set --track-index 0 -- -0.25`
  - Example: `ableton-cli effect parameter set --track-index 0 --device-index 0 --parameter-index 7 -- -2.0`
- For low-latency repeated automation operations, prefer `ableton-cli batch stream`.
- Capability and compatibility checks are explicit through `ableton-cli ping` and `ableton-cli doctor`.
- Batch steps run once unless the step declares `retry`. `retry.on` defaults to `["REMOTE_BUSY"]`.
  - A retrying step carries one `meta.idempotency_key` across every attempt, so the Remote Script replays its stored response instead of applying the command twice. Adding `TIMEOUT` to `retry.on` is therefore safe for write commands too.
  - A replayed response is marked with `idempotent_replay: true` in `result` (or in `error.details` for a replayed failure).
  - A `TIMEOUT` step failure that is not retried reports `error.details.may_have_executed` (`true` / `false` / `null` when unknown). Inspect the set with a read command before resending anything other than `false`.
- A failing batch step keeps its own error code and adds `error.details.step_index`, `step_name`, `completed_steps`, and `results` (completed steps are not rolled back).
  - `batch run --continue-on-error` / `batch stream --continue-on-error` execute every step; each `results[]` entry has `ok` plus `result` or `error`. Any failure still fails the batch with `BATCH_STEP_FAILED` (exit 20) and the entries move to `error.details.results` with `failed_step_indices`.
  - Assertion failures count as step failures: a failing `previous` assert skips the step, a failing `current` assert marks the executed step failed, and the step after a failure has no `previous` payload.
- Protocol version 3 is required. On `PROTOCOL_VERSION_MISMATCH`, run `ableton-cli install-remote-script --yes`, restart Ableton Live, and re-select `AbletonCliRemote`.
- `device delete` (including `--main`) is destructive. Live API unsupported operations fail explicitly with `not_supported_by_live_api`.
- Standard wrapper commands (`synth <type> ...`, `effect <type> ...`) are strict and intentionally fail if required parameter names are missing.
  - If you get `Missing required standard ... keys`, use generic commands instead:
    - `ableton-cli --output json effect parameters list --track-index <track> --device-index <device>`
    - `ableton-cli --output json effect parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>`
  - Use this path for locale/device-variant differences to avoid workflow stalls.

## Computer Use fallback

Some results cannot be produced through the CLI because Live does not expose them to scripts:

- plug-in presets and sound design (Serum and other VST/AU plug-ins list only `Device On` until configured)
- Configure (exposing plug-in parameters to Live)
- modulator mapping (`Map` on LFO / Shaper)
- arrangement automation in the open set
- saving the set

For these steps, use Computer Use following `docs/computer-use/README.md` in the ableton-cli
repository, then return to the CLI. After a plug-in parameter has been exposed with Configure,
it appears in `device parameters list` and accepts `device parameter set`. Use the CLI first, fall
back only for documented gaps, and report each step that ran through the GUI.

Keyboard shortcuts for those GUI steps are listed per section in
`docs/shortcuts.md`, imported from the official Ableton Reference Manual 12 page
(`https://www.ableton.com/en/manual/live-keyboard-shortcuts/`). Read the macOS column there
before pressing keys.

## Global options

- `--host`
- `--port`
- `--timeout-ms`
- `--protocol-version`
- `--output [human|json]`
- `--verbose`
- `--log-file`
- `--config <path>`
- `--no-color`
- `--quiet`
- `--version`

Global options must appear before subcommands, e.g. `ableton-cli --output json doctor`.

## JSON output envelope

Use `--output json` for machine-readable responses.

```bash
ableton-cli --output json ping
```

```json
{
  "ok": true,
  "command": "ping",
  "args": {},
    "result": {
      "host": "127.0.0.1",
      "port": 8765,
      "protocol_version": 3,
      "remote_script_version": "0.6.0",
      "rtt_ms": 2.31
    },
  "error": null
}
```

## Exit codes

- `0` success
- `2` invalid arguments
- `3` invalid configuration
- `10` Ableton not connected
- `11` Remote Script not installed or not detected
- `12` timeout
- `13` protocol mismatch
- `20` execution failure
- `99` internal error

## Stable action names and mappings

- `ping` -> `ableton-cli --output json ping`
- `wait_ready` -> `ableton-cli --output json wait-ready`
- `get_song_info` -> `ableton-cli --output json song info`
- `song_new` -> `ableton-cli --output json song new`
- `song_undo` -> `ableton-cli --output json song undo`
- `song_redo` -> `ableton-cli --output json song redo`
- `song_undo_step` -> `ableton-cli --output json song undo-step <begin|end>`
- `song_save` -> `ableton-cli --output json song save --path <als>`
- `song_export_audio` -> `ableton-cli --output json song export audio --path <wav>`
- `get_session_info` -> `ableton-cli --output json session info`
- `get_track_info` -> `ableton-cli --output json track info --track-index <track>`
- `play` -> `ableton-cli --output json transport play`
- `stop` -> `ableton-cli --output json transport stop`
- `set_tempo` -> `ableton-cli --output json transport tempo set <bpm>`
- `transport_position_get` -> `ableton-cli --output json transport position get`
- `transport_position_set` -> `ableton-cli --output json transport position set <beats>`
- `transport_rewind` -> `ableton-cli --output json transport rewind`
- `arrangement_record_start` -> `ableton-cli --output json arrangement record start`
- `arrangement_record_stop` -> `ableton-cli --output json arrangement record stop`
- `locators_list` -> `ableton-cli --output json arrangement locator list`
- `locator_add` -> `ableton-cli --output json arrangement locator add <time> <name>`
- `locator_delete` -> `ableton-cli --output json arrangement locator delete <index>`
- `list_tracks` -> `ableton-cli --output json tracks list`
- `create_midi_track` -> `ableton-cli --output json tracks create midi [--index <index>]`
- `create_audio_track` -> `ableton-cli --output json tracks create audio [--index <index>]`
- `tracks_delete` -> `ableton-cli --output json tracks delete <track>`
- `set_track_name` -> `ableton-cli --output json track name set <name> --track-index <track>`
- `set_track_volume` -> `ableton-cli --output json track volume set <value> --track-index <track>`
- `get_track_mute` -> `ableton-cli --output json track mute get --track-index <track>`
- `set_track_mute` -> `ableton-cli --output json track mute set <value> --track-index <track>`
- `get_track_solo` -> `ableton-cli --output json track solo get --track-index <track>`
- `set_track_solo` -> `ableton-cli --output json track solo set <value> --track-index <track>`
- `get_track_arm` -> `ableton-cli --output json track arm get --track-index <track>`
- `set_track_arm` -> `ableton-cli --output json track arm set <value> --track-index <track>`
- `get_track_panning` -> `ableton-cli --output json track panning get --track-index <track>`
- `set_track_panning` -> `ableton-cli --output json track panning set <value> --track-index <track>`
- `get_track_meter` -> `ableton-cli --output json track meter get --track-index <track> --samples <n> --interval-ms <ms>`
- `get_track_send` -> `ableton-cli --output json track send get <send> --track-index <track>`
- `set_track_send` -> `ableton-cli --output json track send set <send> <value> --track-index <track>`
- `rename_return_track` -> `ableton-cli --output json return-tracks rename <return-track> <name>`
- `list_return_tracks` -> `ableton-cli --output json return-tracks list`
- `set_return_track_volume` -> `ableton-cli --output json return-track volume set <return-track> <value>`
- `get_master_info` -> `ableton-cli --output json master info`
- `get_master_meter` -> `ableton-cli --output json master meter get --samples <n> --interval-ms <ms>`
- `list_master_devices` -> `ableton-cli --output json master devices list`
- `set_set_tempo` -> `ableton-cli --output json set tempo set --path <als> --out <new-als> --bpm <bpm>`
- `analyze_clip_notes` -> `ableton-cli --output json clip notes analyze <track> <clip> [--key <key>] [--window-beats <beats>]`
- `audit_mixer` -> `ableton-cli --output json mixer audit [--unity-volume <value>] [--tolerance <value>]`
- `set_mixer_crossfader` -> `ableton-cli --output json mixer crossfader set <value>`
- `set_mixer_cue_routing` -> `ableton-cli --output json mixer cue-routing set <routing>`
- `get_track_routing_input` -> `ableton-cli --output json track routing input get --track-index <track>`
- `set_track_routing_output` -> `ableton-cli --output json track routing output set --track-index <track> --type <routing-type> [--channel <routing-channel>]`
- `create_clip` -> `ableton-cli --output json clip create <track> <clip> --length <beats>`
- `add_notes_to_clip` -> `ableton-cli --output json clip notes add <track> <clip> (--notes-json '<json-array>' | --notes-file <path>)`
- `get_clip_notes` -> `ableton-cli --output json clip notes get <track> <clip> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]`
- `clear_clip_notes` -> `ableton-cli --output json clip notes clear <track> <clip> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]`
- `replace_clip_notes` -> `ableton-cli --output json clip notes replace <track> <clip> (--notes-json '<json-array>' | --notes-file <path>) [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]`
- `update_clip_notes` -> `ableton-cli --output json clip notes update <track> <clip> (--notes-json '<json-array>' | --notes-file <path>)`
- `arrangement_clip_notes_add` -> `ableton-cli --output json arrangement clip notes add <track> <index> (--notes-json '<json-array>' | --notes-file <path>)`
- `arrangement_clip_notes_get` -> `ableton-cli --output json arrangement clip notes get <track> <index> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]`
- `arrangement_clip_notes_clear` -> `ableton-cli --output json arrangement clip notes clear <track> <index> [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]`
- `arrangement_clip_notes_replace` -> `ableton-cli --output json arrangement clip notes replace <track> <index> (--notes-json '<json-array>' | --notes-file <path>) [--start-time <beats>] [--end-time <beats>] [--pitch <midi>]`
- `arrangement_clip_notes_import_browser` -> `ableton-cli --output json arrangement clip notes import-browser <track> <index> <target> [--mode <replace|append>] [--import-length] [--import-groove]`
- `arrangement_clip_delete` -> `ableton-cli --output json arrangement clip delete <track> [index] [--start <beat> --end <beat>] [--all]`
- `arrangement_from_session` -> `ableton-cli --output json arrangement from-session --scenes "0:24,1:48"`
- `clip_duplicate` -> `ableton-cli --output json clip duplicate <track> <src_clip> <dst_clip>`
- `set_clip_name` -> `ableton-cli --output json clip name set <track> <clip> <name>`
- `fire_clip` -> `ableton-cli --output json clip fire <track> <clip>`
- `stop_clip` -> `ableton-cli --output json clip stop <track> <clip>`
- `list_scenes` -> `ableton-cli --output json scenes list`
- `create_scene` -> `ableton-cli --output json scenes create [--index <index>]`
- `set_scene_name` -> `ableton-cli --output json scenes name set <scene> <name>`
- `fire_scene` -> `ableton-cli --output json scenes fire <scene>`
- `scenes_move` -> `ableton-cli --output json scenes move <from> <to>`
- `stop_all_clips` -> `ableton-cli --output json session stop-all-clips`
- `get_browser_tree` -> `ableton-cli --output json browser tree [category_type]`
- `get_browser_items_at_path` -> `ableton-cli --output json browser items-at-path <path>`
- `get_browser_item` -> `ableton-cli --output json browser item <target>`
- `get_browser_categories` -> `ableton-cli --output json browser categories [category_type]`
- `get_browser_items` -> `ableton-cli --output json browser items <path> [--item-type <all,folder,device,loadable>] [--limit <n>] [--offset <n>]`
- `search_browser_items` -> `ableton-cli --output json browser search <query> [--path <path>] [--item-type <all,folder,device,loadable>] [--limit <n>] [--offset <n>] [--exact] [--case-sensitive]`
- `load_instrument_or_effect` -> `ableton-cli --output json browser load <track> <target>`
- `load_drum_kit` -> `ableton-cli --output json browser load-drum-kit <track> <rack_uri> (--kit-uri <uri> | --kit-path <path>)`
- `set_device_parameter` -> `ableton-cli --output json device parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>`
- `find_synth_devices` -> `ableton-cli --output json synth find [--track <track>] [--type <wavetable|drift|meld>]`
- `list_synth_parameters` -> `ableton-cli --output json synth parameters list --track-index <track> --device-index <device>`
- `set_synth_parameter_safe` -> `ableton-cli --output json synth parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>`
- `observe_synth_parameters` -> `ableton-cli --output json synth observe --track-index <track> --device-index <device>`
- `list_standard_synth_keys` -> `ableton-cli --output json synth <wavetable|drift|meld> keys`
- `set_standard_synth_parameter_safe` -> `ableton-cli --output json synth <wavetable|drift|meld> set <value> --track-index <track> --device-index <device> --parameter-key <key>`
- `observe_standard_synth_state` -> `ableton-cli --output json synth <wavetable|drift|meld> observe --track-index <track> --device-index <device>`
- `find_effect_devices` -> `ableton-cli --output json effect find [--track <track>] [--type <eq8|limiter|compressor|auto_filter|reverb|utility|roar|hybrid_reverb|shifter>]`
- `list_effect_parameters` -> `ableton-cli --output json effect parameters list --track-index <track> --device-index <device>`
- `set_effect_parameter_safe` -> `ableton-cli --output json effect parameter set <value> --track-index <track> --device-index <device> --parameter-index <parameter>`
- `observe_effect_parameters` -> `ableton-cli --output json effect observe --track-index <track> --device-index <device>`
- `list_standard_effect_keys` -> `ableton-cli --output json effect <eq8|limiter|compressor|auto-filter|reverb|utility|roar|hybrid-reverb|shifter> keys`
- `set_standard_effect_parameter_safe` -> `ableton-cli --output json effect <eq8|limiter|compressor|auto-filter|reverb|utility|roar|hybrid-reverb|shifter> set <value> --track-index <track> --device-index <device> --parameter-key <key>`
- `observe_standard_effect_state` -> `ableton-cli --output json effect <eq8|limiter|compressor|auto-filter|reverb|utility|roar|hybrid-reverb|shifter> observe --track-index <track> --device-index <device>`
- `remix_mastering_plan` -> `ableton-cli --output json remix mastering plan --project <remix_project.json>`
- `remix_mastering_qa` -> `ableton-cli --output json remix mastering qa --project <remix_project.json> --render <wav>`
- `inspect_live_set` -> `ableton-cli --output json set inspect --path <set.als>`
- `lint_live_set` -> `ableton-cli --output json set lint --path <set.als>`
- `diff_live_set` -> `ableton-cli --output json set diff --from <a.als> --to <b.als>`
- `write_live_set_automation` -> `ableton-cli --output json set automation write --path <set.als> --out <new.als> --track-index <track> --target <target> --points-json '<json>'`
- `list_live_set_plugin_parameters` -> `ableton-cli --output json set plugins params --path <set.als> --track-index <track> --device-index <device> --available`
- `configure_live_set_plugin_parameters` -> `ableton-cli --output json set plugins configure --path <set.als> --out <new.als> --track-index <track> --device-index <device> --parameter <id-or-name>`
- `load_live_set_plugin_preset` -> `ableton-cli --output json set plugins preset --path <set.als> --out <new.als> --track-index <track> --device-index <device> --preset <preset-file>`
- `map_live_set_lfo` -> `ableton-cli --output json set modulator map --path <set.als> --out <new.als> --track-index <track> --device-index <lfo> --slot <1-8> --target <target>`
- `execute_batch` -> `ableton-cli --output json batch run (--steps-file <path> | --steps-json '<json>' | --steps-stdin) [--continue-on-error]`

## Examples

- `ping`: `docs/skills/examples/ping.json`
- `song info`: `docs/skills/examples/song-info.json`
- `tempo set`: `docs/skills/examples/set-tempo.json`
- `tracks list`: `docs/skills/examples/list-tracks.json`
- `track volume set`: `docs/skills/examples/set-track-volume.json`
- `browser search`: `docs/skills/examples/browser-search.json`
- `remix mastering plan`: `docs/skills/examples/remix-mastering-plan.json`
- `remix mastering qa`: `docs/skills/examples/remix-mastering-qa.json`

## Not implemented

These commands exist in the surface but always fail with `error.code=NOT_IMPLEMENTED`
(exit code `20`). Do not call them expecting a mix to be set up; the error hint names the
commands that actually do the work.

```bash
ableton-cli remix setup-sound     # use: browser search + browser load / load-drum-kit
ableton-cli remix mix-macro       # use: create buses in Live, then track/return volume + send set
ableton-cli remix setup-mix       # same as mix-macro
ableton-cli remix setup-returns   # use: return-tracks create, then add effects in Live
ableton-cli remix setup-sidechain # use: device sidechain set on a Compressor
ableton-cli remix device-chain apply  # use: browser search + browser load + device parameter set
ableton-cli audio stems split     # use: an external separator, then audio asset add
```
