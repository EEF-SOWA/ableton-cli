# Remix Commands

## Manifest

```bash
ableton-cli remix init --source /abs/source.wav --project ./proj [--rights-status private_test]
ableton-cli remix inspect --project ./proj/remix_project.json
ableton-cli remix set-target --project ./proj/remix_project.json --bpm 174 --key "F minor"
```

## Assets and Stems

```bash
ableton-cli audio asset add --project ./proj/remix_project.json --role vocal --path /abs/vocal.wav
ableton-cli audio asset list --project ./proj/remix_project.json
ableton-cli audio asset remove --project ./proj/remix_project.json --role vocal --path /abs/vocal.wav
ableton-cli audio stems list --project ./proj/remix_project.json
```

## Analysis

```bash
ableton-cli audio analyze --project ./proj/remix_project.json --detect bpm,key,downbeats,sections --manual-bpm 172 --manual-key "A minor"
ableton-cli audio sections import --project ./proj/remix_project.json --sections "intro:1-8,chorus:33-48"
ableton-cli audio beatgrid import --project ./proj/remix_project.json --downbeats "0.0,1.395,2.790"
```

## Arrangement and Generation

```bash
ableton-cli remix plan --project ./proj/remix_project.json --style anime-club
ableton-cli remix arrange --project ./proj/remix_project.json --form anime-dnb
ableton-cli remix apply --project ./proj/remix_project.json --dry-run
ableton-cli remix apply --project ./proj/remix_project.json --yes
ableton-cli remix generate drums --project ./proj/remix_project.json --style dnb --section chorus_drop --humanize 0.3 --seed 42
ableton-cli remix generate bass --project ./proj/remix_project.json --pattern offbeat --key "F minor" --follow-chords
ableton-cli remix generate chords --project ./proj/remix_project.json --progression "i-VI-III-VII" --key "F minor" --voicing drop2
ableton-cli remix generate chords --project ./proj/remix_project.json --progression "Cmaj7 A7 Dm7 G7" --apply --track 2 --clip 0
ableton-cli remix vocal-chop --project ./proj/remix_project.json --source vocal --section chorus --slice 1/8 --create-trigger
```

## QA and Export

```bash
ableton-cli remix qa --project ./proj/remix_project.json
ableton-cli remix export-plan --project ./proj/remix_project.json --target /abs/out/remix.wav
```

## Clip Primitives

```bash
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
ableton-cli clip file replace 0 0 --audio-path /abs/replacement.wav
```

```bash
ableton-cli arrangement clip props get 0 0
ableton-cli arrangement clip loop set 0 0 --start 0 --end 16 --enabled true
ableton-cli arrangement clip marker set 0 0 --start-marker 0 --end-marker 16
ableton-cli arrangement clip warp get 0 0
ableton-cli arrangement clip warp set 0 0 --enabled true --mode beats
ableton-cli arrangement clip gain set 0 0 --db -6
ableton-cli arrangement clip transpose set 0 0 --semitones -1
ableton-cli arrangement clip file replace 0 0 --audio-path /abs/replacement.wav
```

## Not implemented

These commands exist in the surface but always fail with `error.code=NOT_IMPLEMENTED`
(exit code `20`). Do not call them expecting a mix to be set up; the error hint names the
commands that actually do the work.

```bash
ableton-cli remix setup-sound     # use: browser search + browser load / load-drum-kit
ableton-cli remix mix-macro       # use: create buses in Live, then track/return volume + send set
ableton-cli remix setup-mix       # same as mix-macro
ableton-cli remix setup-returns   # use: add returns in Live, then return-tracks list
ableton-cli remix setup-sidechain # use: route in Live, then device parameter set
ableton-cli remix device-chain apply  # use: browser search + browser load + device parameter set
ableton-cli audio stems split     # use: an external separator, then audio asset add
```
