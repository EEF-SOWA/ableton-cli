//! The `remix` and manifest-backed `audio` command groups, as in
//! `commands/remix.py`, `commands/_remix_generate_commands.py`, and `commands/audio.py`.

use std::process::ExitCode;

use serde_json::{Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;
use crate::remix::{
    analyze, arranger, assets, generators, manifest, mastering, qa, stems, unsupported, vocal_chop,
};
use crate::remote::{self, executed, parse_int_arg, parse_signed_float_arg};
use crate::runtime::{Runtime, execute_command};

pub enum RemixCmd {
    Init {
        source: String,
        project: String,
        rights_status: String,
    },
    Inspect {
        project: String,
    },
    SetTarget {
        project: String,
        bpm: Option<f64>,
        key: Option<String>,
    },
    Plan {
        project: String,
        style: String,
        bars: Option<String>,
        length: String,
    },
    Arrange {
        project: String,
        form: String,
        length: String,
        bars: Option<String>,
    },
    Apply {
        project: String,
        dry_run: bool,
        yes: bool,
    },
    ImportAssets {
        project: String,
        to_arrangement: bool,
    },
    GenerateDrums {
        project: String,
        style: String,
        section: Option<String>,
        bars: Option<i64>,
        humanize: f64,
        seed: Option<i64>,
        apply: bool,
        track: Option<i64>,
        clip: Option<i64>,
    },
    GenerateBass {
        project: String,
        pattern: String,
        key: Option<String>,
        section: Option<String>,
        bars: Option<i64>,
        follow_chords: bool,
        humanize: f64,
        seed: Option<i64>,
        apply: bool,
        track: Option<i64>,
        clip: Option<i64>,
    },
    GenerateChords {
        project: String,
        progression: String,
        key: Option<String>,
        section: Option<String>,
        bars_per_chord: f64,
        voicing: String,
        base_pitch: i64,
        voice_leading: bool,
        apply: bool,
        track: Option<i64>,
        clip: Option<i64>,
    },
    VocalChop {
        project: String,
        source: String,
        section: String,
        slice: String,
        target_track: Option<String>,
        create_trigger: bool,
    },
    Qa {
        project: String,
        include_mastering: bool,
        render: Option<String>,
    },
    ExportPlan {
        project: String,
        target: String,
    },
    SetupSound {
        project: String,
        kit: Option<String>,
        bass: Option<String>,
        lead: Option<String>,
    },
    MixMacro {
        project: String,
        preset: String,
    },
    SetupMix {
        project: String,
    },
    SetupReturns {
        project: String,
    },
    SetupSidechain {
        project: String,
    },
    DeviceChainApply {
        project: String,
        chain: String,
    },
    MasteringProfileList,
    MasteringTargetSet {
        project: String,
        profile: String,
        integrated_lufs: Option<f64>,
        true_peak_dbtp_max: Option<f64>,
        lra_lu_min: Option<f64>,
        lra_lu_max: Option<f64>,
        crest_db_min: Option<f64>,
        spectrum_profile: Option<String>,
        notes: Option<String>,
    },
    MasteringReferenceAdd {
        project: String,
        path: String,
        role: String,
        id: String,
        notes: String,
    },
    MasteringReferenceList {
        project: String,
    },
    MasteringReferenceRemove {
        project: String,
        id: String,
    },
    MasteringReportAdd {
        project: String,
        kind: String,
        report: String,
    },
    MasteringPlan {
        project: String,
        target: Option<String>,
        chain: String,
    },
    MasteringApply {
        project: String,
        dry_run: bool,
        yes: bool,
    },
    MasteringQa {
        project: String,
        render: Option<String>,
        strict: bool,
    },
}

pub enum AudioManifestCmd {
    AssetAdd {
        project: String,
        role: String,
        path: String,
    },
    AssetList {
        project: String,
    },
    AssetRemove {
        project: String,
        role: String,
        path: String,
    },
    SectionsImport {
        project: String,
        sections: String,
    },
    BeatgridImport {
        project: String,
        downbeats: String,
    },
    Analyze {
        project: String,
        detect: String,
        manual_bpm: Option<f64>,
        manual_key: Option<String>,
    },
    StemsSplit {
        project: String,
        provider: String,
        out: Option<String>,
    },
    StemsList {
        project: String,
    },
}

fn split_option(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

struct OptParser<'a> {
    iter: std::slice::Iter<'a, String>,
}

impl<'a> OptParser<'a> {
    fn new(args: &'a [String]) -> Self {
        Self { iter: args.iter() }
    }

    fn next_token(&mut self) -> Option<(&'a str, Option<&'a str>)> {
        self.iter.next().map(|tok| split_option(tok))
    }

    fn take_val(&mut self, inline: Option<&'a str>) -> Option<&'a str> {
        match inline {
            Some(v) => Some(v),
            None => self.iter.next().map(String::as_str),
        }
    }
}

fn set_str(slot: &mut Option<String>, val: &str) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(val.to_string());
    Some(())
}

fn set_flag(slot: &mut bool, inline: Option<&str>) -> Option<()> {
    if inline.is_some() || *slot {
        return None;
    }
    *slot = true;
    Some(())
}

fn set_paired_flag(slot: &mut Option<bool>, value: bool, inline: Option<&str>) -> Option<()> {
    if inline.is_some() || slot.is_some() {
        return None;
    }
    *slot = Some(value);
    Some(())
}

fn set_float(slot: &mut Option<f64>, val: &str) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(parse_signed_float_arg(val)?);
    Some(())
}

fn set_int(slot: &mut Option<i64>, val: &str) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(parse_int_arg(val, true)?);
    Some(())
}

/// Parses `remix ...` subcommands. Returns `None` for help, unknown flags/subcommands,
/// missing required options, duplicate options, or unexpected positional arguments.
pub fn parse(args: &[String]) -> Option<RemixCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "init" => parse_init(rest),
        "inspect" => parse_project_only(rest).map(|project| RemixCmd::Inspect { project }),
        "set-target" => parse_set_target(rest),
        "plan" => parse_plan(rest),
        "arrange" => parse_arrange(rest),
        "apply" => parse_apply(rest).map(|(project, dry_run, yes)| RemixCmd::Apply {
            project,
            dry_run,
            yes,
        }),
        "import-assets" => parse_import_assets(rest),
        "generate" => parse_generate(rest),
        "vocal-chop" => parse_vocal_chop(rest),
        "qa" => parse_qa(rest),
        "export-plan" => parse_export_plan(rest),
        "setup-sound" => parse_setup_sound(rest),
        "mix-macro" => parse_mix_macro(rest),
        "setup-mix" => parse_project_only(rest).map(|project| RemixCmd::SetupMix { project }),
        "setup-returns" => {
            parse_project_only(rest).map(|project| RemixCmd::SetupReturns { project })
        }
        "setup-sidechain" => {
            parse_project_only(rest).map(|project| RemixCmd::SetupSidechain { project })
        }
        "device-chain" => match rest.split_first() {
            Some((s, tail)) if s == "apply" => parse_device_chain_apply(tail),
            _ => None,
        },
        "mastering" => parse_mastering(rest),
        _ => None,
    }
}

fn parse_project_only(args: &[String]) -> Option<String> {
    let mut project = None;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            _ => return None,
        }
    }
    project
}

fn parse_init(args: &[String]) -> Option<RemixCmd> {
    let (mut source, mut project, mut rights_status) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--source" => {
                let v = p.take_val(inline)?;
                set_str(&mut source, v)?;
            }
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--rights-status" => {
                let v = p.take_val(inline)?;
                set_str(&mut rights_status, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::Init {
        source: source?,
        project: project?,
        rights_status: rights_status.unwrap_or_else(|| "unspecified".to_string()),
    })
}

fn parse_set_target(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut bpm, mut key) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--bpm" => {
                let v = p.take_val(inline)?;
                set_float(&mut bpm, v)?;
            }
            "--key" => {
                let v = p.take_val(inline)?;
                set_str(&mut key, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::SetTarget {
        project: project?,
        bpm,
        key,
    })
}

fn parse_plan(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut style, mut bars, mut length) = (None, None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--style" => {
                let v = p.take_val(inline)?;
                set_str(&mut style, v)?;
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_str(&mut bars, v)?;
            }
            "--length" => {
                let v = p.take_val(inline)?;
                set_str(&mut length, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::Plan {
        project: project?,
        style: style.unwrap_or_else(|| "anime-club".to_string()),
        bars,
        length: length.unwrap_or_else(|| "full".to_string()),
    })
}

fn parse_arrange(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut form, mut length, mut bars) = (None, None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--form" => {
                let v = p.take_val(inline)?;
                set_str(&mut form, v)?;
            }
            "--length" => {
                let v = p.take_val(inline)?;
                set_str(&mut length, v)?;
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_str(&mut bars, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::Arrange {
        project: project?,
        form: form.unwrap_or_else(|| "anime-club".to_string()),
        length: length.unwrap_or_else(|| "full".to_string()),
        bars,
    })
}

fn parse_apply(args: &[String]) -> Option<(String, bool, bool)> {
    let mut project = None;
    let mut dry_run = false;
    let mut yes = false;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--dry-run" => set_flag(&mut dry_run, inline)?,
            "--yes" => set_flag(&mut yes, inline)?,
            _ => return None,
        }
    }
    Some((project?, dry_run, yes))
}

fn parse_import_assets(args: &[String]) -> Option<RemixCmd> {
    let mut project = None;
    let mut to_arrangement = false;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--to-arrangement" => set_flag(&mut to_arrangement, inline)?,
            _ => return None,
        }
    }
    Some(RemixCmd::ImportAssets {
        project: project?,
        to_arrangement,
    })
}

fn parse_generate(args: &[String]) -> Option<RemixCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "drums" => parse_generate_drums(rest),
        "bass" => parse_generate_bass(rest),
        "chords" => parse_generate_chords(rest),
        _ => None,
    }
}

fn parse_generate_drums(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut style, mut section) = (None, None, None);
    let (mut bars, mut humanize, mut seed) = (None, None, None);
    let (mut apply, mut track, mut clip) = (false, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--style" => {
                let v = p.take_val(inline)?;
                set_str(&mut style, v)?;
            }
            "--section" => {
                let v = p.take_val(inline)?;
                set_str(&mut section, v)?;
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_int(&mut bars, v)?;
            }
            "--humanize" => {
                let v = p.take_val(inline)?;
                set_float(&mut humanize, v)?;
            }
            "--seed" => {
                let v = p.take_val(inline)?;
                set_int(&mut seed, v)?;
            }
            "--apply" => set_flag(&mut apply, inline)?,
            "--track" => {
                let v = p.take_val(inline)?;
                set_int(&mut track, v)?;
            }
            "--clip" => {
                let v = p.take_val(inline)?;
                set_int(&mut clip, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::GenerateDrums {
        project: project?,
        style: style.unwrap_or_else(|| "dnb".to_string()),
        section,
        bars,
        humanize: humanize.unwrap_or(0.0),
        seed,
        apply,
        track,
        clip,
    })
}

fn parse_generate_bass(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut pattern, mut key, mut section) = (None, None, None, None);
    let (mut bars, mut follow_chords, mut humanize, mut seed) = (None, None, None, None);
    let (mut apply, mut track, mut clip) = (false, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--pattern" => {
                let v = p.take_val(inline)?;
                set_str(&mut pattern, v)?;
            }
            "--key" => {
                let v = p.take_val(inline)?;
                set_str(&mut key, v)?;
            }
            "--section" => {
                let v = p.take_val(inline)?;
                set_str(&mut section, v)?;
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_int(&mut bars, v)?;
            }
            "--follow-chords" => set_paired_flag(&mut follow_chords, true, inline)?,
            "--no-follow-chords" => set_paired_flag(&mut follow_chords, false, inline)?,
            "--humanize" => {
                let v = p.take_val(inline)?;
                set_float(&mut humanize, v)?;
            }
            "--seed" => {
                let v = p.take_val(inline)?;
                set_int(&mut seed, v)?;
            }
            "--apply" => set_flag(&mut apply, inline)?,
            "--track" => {
                let v = p.take_val(inline)?;
                set_int(&mut track, v)?;
            }
            "--clip" => {
                let v = p.take_val(inline)?;
                set_int(&mut clip, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::GenerateBass {
        project: project?,
        pattern: pattern.unwrap_or_else(|| "offbeat".to_string()),
        key,
        section,
        bars,
        follow_chords: follow_chords.unwrap_or(true),
        humanize: humanize.unwrap_or(0.0),
        seed,
        apply,
        track,
        clip,
    })
}

fn parse_generate_chords(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut progression, mut key, mut section) = (None, None, None, None);
    let (mut bars_per_chord, mut voicing, mut base_pitch, mut voice_leading) =
        (None, None, None, None);
    let (mut apply, mut track, mut clip) = (false, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--progression" => {
                let v = p.take_val(inline)?;
                set_str(&mut progression, v)?;
            }
            "--key" => {
                let v = p.take_val(inline)?;
                set_str(&mut key, v)?;
            }
            "--section" => {
                let v = p.take_val(inline)?;
                set_str(&mut section, v)?;
            }
            "--bars-per-chord" => {
                let v = p.take_val(inline)?;
                set_float(&mut bars_per_chord, v)?;
            }
            "--voicing" => {
                let v = p.take_val(inline)?;
                set_str(&mut voicing, v)?;
            }
            "--base-pitch" => {
                let v = p.take_val(inline)?;
                set_int(&mut base_pitch, v)?;
            }
            "--voice-leading" => set_paired_flag(&mut voice_leading, true, inline)?,
            "--no-voice-leading" => set_paired_flag(&mut voice_leading, false, inline)?,
            "--apply" => set_flag(&mut apply, inline)?,
            "--track" => {
                let v = p.take_val(inline)?;
                set_int(&mut track, v)?;
            }
            "--clip" => {
                let v = p.take_val(inline)?;
                set_int(&mut clip, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::GenerateChords {
        project: project?,
        progression: progression?,
        key,
        section,
        bars_per_chord: bars_per_chord.unwrap_or(1.0),
        voicing: voicing.unwrap_or_else(|| "close".to_string()),
        base_pitch: base_pitch.unwrap_or(generators::DEFAULT_CHORD_BASE_PITCH),
        voice_leading: voice_leading.unwrap_or(true),
        apply,
        track,
        clip,
    })
}

fn parse_vocal_chop(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut source, mut section, mut slice, mut target_track) =
        (None, None, None, None, None);
    let mut create_trigger = false;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--source" => {
                let v = p.take_val(inline)?;
                set_str(&mut source, v)?;
            }
            "--section" => {
                let v = p.take_val(inline)?;
                set_str(&mut section, v)?;
            }
            "--slice" => {
                let v = p.take_val(inline)?;
                set_str(&mut slice, v)?;
            }
            "--target-track" => {
                let v = p.take_val(inline)?;
                set_str(&mut target_track, v)?;
            }
            "--create-trigger" => set_flag(&mut create_trigger, inline)?,
            _ => return None,
        }
    }
    Some(RemixCmd::VocalChop {
        project: project?,
        source: source.unwrap_or_else(|| "vocal".to_string()),
        section: section.unwrap_or_else(|| "chorus".to_string()),
        slice: slice.unwrap_or_else(|| "1/8".to_string()),
        target_track,
        create_trigger,
    })
}

fn parse_qa(args: &[String]) -> Option<RemixCmd> {
    let mut project = None;
    let mut include_mastering = false;
    let mut render = None;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--include-mastering" => set_flag(&mut include_mastering, inline)?,
            "--render" => {
                let v = p.take_val(inline)?;
                set_str(&mut render, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::Qa {
        project: project?,
        include_mastering,
        render,
    })
}

fn parse_export_plan(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut target) = (None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--target" => {
                let v = p.take_val(inline)?;
                set_str(&mut target, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::ExportPlan {
        project: project?,
        target: target?,
    })
}

fn parse_setup_sound(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut kit, mut bass, mut lead) = (None, None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--kit" => {
                let v = p.take_val(inline)?;
                set_str(&mut kit, v)?;
            }
            "--bass" => {
                let v = p.take_val(inline)?;
                set_str(&mut bass, v)?;
            }
            "--lead" => {
                let v = p.take_val(inline)?;
                set_str(&mut lead, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::SetupSound {
        project: project?,
        kit,
        bass,
        lead,
    })
}

fn parse_mix_macro(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut preset) = (None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--preset" => {
                let v = p.take_val(inline)?;
                set_str(&mut preset, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::MixMacro {
        project: project?,
        preset: preset.unwrap_or_else(|| "anime-club-basic".to_string()),
    })
}

fn parse_device_chain_apply(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut chain) = (None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--chain" => {
                let v = p.take_val(inline)?;
                set_str(&mut chain, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::DeviceChainApply {
        project: project?,
        chain: chain?,
    })
}

fn parse_mastering(args: &[String]) -> Option<RemixCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "profile" => match rest {
            [leaf] if leaf == "list" => Some(RemixCmd::MasteringProfileList),
            _ => None,
        },
        "target" => match rest.split_first() {
            Some((leaf, tail)) if leaf == "set" => parse_mastering_target_set(tail),
            _ => None,
        },
        "reference" => {
            let (leaf, tail) = rest.split_first()?;
            match leaf.as_str() {
                "add" => parse_mastering_reference_add(tail),
                "list" => parse_project_only(tail)
                    .map(|project| RemixCmd::MasteringReferenceList { project }),
                "remove" => parse_mastering_reference_remove(tail),
                _ => None,
            }
        }
        "report" => match rest.split_first() {
            Some((leaf, tail)) if leaf == "add" => parse_mastering_report_add(tail),
            _ => None,
        },
        "plan" => parse_mastering_plan(rest),
        "apply" => parse_apply(rest).map(|(project, dry_run, yes)| RemixCmd::MasteringApply {
            project,
            dry_run,
            yes,
        }),
        "qa" => parse_mastering_qa(rest),
        _ => None,
    }
}

fn parse_mastering_target_set(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut profile) = (None, None);
    let (mut integrated_lufs, mut true_peak_dbtp_max, mut lra_lu_min, mut lra_lu_max) =
        (None, None, None, None);
    let (mut crest_db_min, mut spectrum_profile, mut notes) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--profile" => {
                let v = p.take_val(inline)?;
                set_str(&mut profile, v)?;
            }
            "--integrated-lufs" => {
                let v = p.take_val(inline)?;
                set_float(&mut integrated_lufs, v)?;
            }
            "--true-peak-dbtp-max" => {
                let v = p.take_val(inline)?;
                set_float(&mut true_peak_dbtp_max, v)?;
            }
            "--lra-lu-min" => {
                let v = p.take_val(inline)?;
                set_float(&mut lra_lu_min, v)?;
            }
            "--lra-lu-max" => {
                let v = p.take_val(inline)?;
                set_float(&mut lra_lu_max, v)?;
            }
            "--crest-db-min" => {
                let v = p.take_val(inline)?;
                set_float(&mut crest_db_min, v)?;
            }
            "--spectrum-profile" => {
                let v = p.take_val(inline)?;
                set_str(&mut spectrum_profile, v)?;
            }
            "--notes" => {
                let v = p.take_val(inline)?;
                set_str(&mut notes, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::MasteringTargetSet {
        project: project?,
        profile: profile?,
        integrated_lufs,
        true_peak_dbtp_max,
        lra_lu_min,
        lra_lu_max,
        crest_db_min,
        spectrum_profile,
        notes,
    })
}

fn parse_mastering_reference_add(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut path, mut role, mut id, mut notes) = (None, None, None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--path" => {
                let v = p.take_val(inline)?;
                set_str(&mut path, v)?;
            }
            "--role" => {
                let v = p.take_val(inline)?;
                set_str(&mut role, v)?;
            }
            "--id" => {
                let v = p.take_val(inline)?;
                set_str(&mut id, v)?;
            }
            "--notes" => {
                let v = p.take_val(inline)?;
                set_str(&mut notes, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::MasteringReferenceAdd {
        project: project?,
        path: path?,
        role: role?,
        id: id?,
        notes: notes.unwrap_or_default(),
    })
}

fn parse_mastering_reference_remove(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut id) = (None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--id" => {
                let v = p.take_val(inline)?;
                set_str(&mut id, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::MasteringReferenceRemove {
        project: project?,
        id: id?,
    })
}

fn parse_mastering_report_add(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut kind, mut report) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--kind" => {
                let v = p.take_val(inline)?;
                set_str(&mut kind, v)?;
            }
            "--report" => {
                let v = p.take_val(inline)?;
                set_str(&mut report, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::MasteringReportAdd {
        project: project?,
        kind: kind?,
        report: report?,
    })
}

fn parse_mastering_plan(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut target, mut chain) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--target" => {
                let v = p.take_val(inline)?;
                set_str(&mut target, v)?;
            }
            "--chain" => {
                let v = p.take_val(inline)?;
                set_str(&mut chain, v)?;
            }
            _ => return None,
        }
    }
    Some(RemixCmd::MasteringPlan {
        project: project?,
        target,
        chain: chain.unwrap_or_else(|| "utility,eq8,compressor,limiter".to_string()),
    })
}

fn parse_mastering_qa(args: &[String]) -> Option<RemixCmd> {
    let (mut project, mut render) = (None, None);
    let mut strict = false;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--render" => {
                let v = p.take_val(inline)?;
                set_str(&mut render, v)?;
            }
            "--strict" => set_flag(&mut strict, inline)?,
            _ => return None,
        }
    }
    Some(RemixCmd::MasteringQa {
        project: project?,
        render,
        strict,
    })
}

/// Parses manifest-backed `audio` subcommands (`asset`, `sections`, `beatgrid`, `analyze`, `stems`).
/// Non-manifest subcommands (`render`, `transient`, `groove`) and usage/help cases return `None`.
pub fn parse_audio(args: &[String]) -> Option<AudioManifestCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "asset" => {
            let (leaf, tail) = rest.split_first()?;
            match leaf.as_str() {
                "add" => parse_audio_asset_pair(tail).map(|(project, role, path)| {
                    AudioManifestCmd::AssetAdd {
                        project,
                        role,
                        path,
                    }
                }),
                "list" => {
                    parse_project_only(tail).map(|project| AudioManifestCmd::AssetList { project })
                }
                "remove" => parse_audio_asset_pair(tail).map(|(project, role, path)| {
                    AudioManifestCmd::AssetRemove {
                        project,
                        role,
                        path,
                    }
                }),
                _ => None,
            }
        }
        "sections" => match rest.split_first() {
            Some((leaf, tail)) if leaf == "import" => parse_audio_sections_import(tail),
            _ => None,
        },
        "beatgrid" => match rest.split_first() {
            Some((leaf, tail)) if leaf == "import" => parse_audio_beatgrid_import(tail),
            _ => None,
        },
        "analyze" => parse_audio_analyze(rest),
        "stems" => {
            let (leaf, tail) = rest.split_first()?;
            match leaf.as_str() {
                "split" => parse_audio_stems_split(tail),
                "list" => {
                    parse_project_only(tail).map(|project| AudioManifestCmd::StemsList { project })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn parse_audio_asset_pair(args: &[String]) -> Option<(String, String, String)> {
    let (mut project, mut role, mut path) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--role" => {
                let v = p.take_val(inline)?;
                set_str(&mut role, v)?;
            }
            "--path" => {
                let v = p.take_val(inline)?;
                set_str(&mut path, v)?;
            }
            _ => return None,
        }
    }
    Some((project?, role?, path?))
}

fn parse_audio_sections_import(args: &[String]) -> Option<AudioManifestCmd> {
    let (mut project, mut sections) = (None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--sections" => {
                let v = p.take_val(inline)?;
                set_str(&mut sections, v)?;
            }
            _ => return None,
        }
    }
    Some(AudioManifestCmd::SectionsImport {
        project: project?,
        sections: sections?,
    })
}

fn parse_audio_beatgrid_import(args: &[String]) -> Option<AudioManifestCmd> {
    let (mut project, mut downbeats) = (None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--downbeats" => {
                let v = p.take_val(inline)?;
                set_str(&mut downbeats, v)?;
            }
            _ => return None,
        }
    }
    Some(AudioManifestCmd::BeatgridImport {
        project: project?,
        downbeats: downbeats?,
    })
}

fn parse_audio_analyze(args: &[String]) -> Option<AudioManifestCmd> {
    let (mut project, mut detect, mut manual_bpm, mut manual_key) = (None, None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--detect" => {
                let v = p.take_val(inline)?;
                set_str(&mut detect, v)?;
            }
            "--manual-bpm" => {
                let v = p.take_val(inline)?;
                set_float(&mut manual_bpm, v)?;
            }
            "--manual-key" => {
                let v = p.take_val(inline)?;
                set_str(&mut manual_key, v)?;
            }
            _ => return None,
        }
    }
    Some(AudioManifestCmd::Analyze {
        project: project?,
        detect: detect.unwrap_or_else(|| "bpm,key,downbeats,sections".to_string()),
        manual_bpm,
        manual_key,
    })
}

fn parse_audio_stems_split(args: &[String]) -> Option<AudioManifestCmd> {
    let (mut project, mut provider, mut out) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--project" => {
                let v = p.take_val(inline)?;
                set_str(&mut project, v)?;
            }
            "--provider" => {
                let v = p.take_val(inline)?;
                set_str(&mut provider, v)?;
            }
            "--out" => {
                let v = p.take_val(inline)?;
                set_str(&mut out, v)?;
            }
            _ => return None,
        }
    }
    Some(AudioManifestCmd::StemsSplit {
        project: project?,
        provider: provider.unwrap_or_else(|| "manual".to_string()),
        out,
    })
}

fn finish_generate(
    runtime: &Runtime,
    mut generated: serde_json::Map<String, Value>,
    apply: bool,
    track: Option<i64>,
    clip: Option<i64>,
) -> Result<crate::commands::Executed, Stop> {
    if !apply {
        generated.insert("applied".to_string(), json!(false));
        return executed(generated);
    }
    let (Some(track_idx), Some(clip_idx)) = (track, clip) else {
        return Err(AppError::invalid_argument(
            "--apply needs both --track and --clip",
            "Pass --track <index> --clip <slot>, or drop --apply to only return notes.",
        )
        .into());
    };
    let length_beats = generated
        .get("length_beats")
        .and_then(Value::as_f64)
        .ok_or(Stop::Fallback)?;
    let notes = generated
        .get("pattern")
        .and_then(|p| p.get("notes"))
        .and_then(Value::as_array)
        .cloned()
        .ok_or(Stop::Fallback)?;
    let label = generated.get("kind").and_then(Value::as_str).unwrap_or("");
    let steps = generators::apply_steps(track_idx, clip_idx, length_beats, notes, label);
    let mut client = runtime.client()?;
    let batch = remote::call(&mut client, "execute_batch", json!({ "steps": steps }))?;
    generated.insert("applied".to_string(), json!(true));
    generated.insert("track".to_string(), json!(track_idx));
    generated.insert("clip".to_string(), json!(clip_idx));
    generated.insert("batch".to_string(), Value::Object(batch));
    executed(generated)
}

pub fn execute(command: &RemixCmd, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        RemixCmd::Init {
            source,
            project,
            rights_status,
        } => {
            let s = pystr::path_str(source);
            let p = pystr::path_str(project);
            let args = json!({
                "source": s,
                "project": p,
                "rights_status": rights_status,
            });
            execute_command(runtime, "remix init", args, || {
                let manifest_path = manifest::init_manifest(&s, &p, rights_status)?;
                let mut res = output::object(json!({ "project": manifest_path }));
                for (k, v) in manifest::inspect_manifest(&manifest_path)? {
                    res.insert(k, v);
                }
                executed(res)
            })
        }
        RemixCmd::Inspect { project } => {
            let p = pystr::path_str(project);
            execute_command(runtime, "remix inspect", json!({ "project": p }), || {
                executed(manifest::inspect_manifest(&p)?)
            })
        }
        RemixCmd::SetTarget { project, bpm, key } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "bpm": bpm, "key": key });
            execute_command(runtime, "remix set-target", args, || {
                executed(manifest::set_target(&p, *bpm, key.as_deref())?)
            })
        }
        RemixCmd::Plan {
            project,
            style,
            bars,
            length,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "style": style,
                "bars": bars,
                "length": length,
            });
            execute_command(runtime, "remix plan", args, || {
                executed(arranger::generate_plan(&p, style, bars.as_deref(), length)?)
            })
        }
        RemixCmd::Arrange {
            project,
            form,
            length,
            bars,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "form": form,
                "length": length,
                "bars": bars,
            });
            execute_command(runtime, "remix arrange", args, || {
                executed(arranger::generate_plan(&p, form, bars.as_deref(), length)?)
            })
        }
        RemixCmd::Apply {
            project,
            dry_run,
            yes,
        } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "dry_run": dry_run, "yes": yes });
            execute_command(runtime, "remix apply", args, || {
                let manifest_path = manifest::resolve_manifest_path(&p)?;
                let loaded = manifest::load_manifest(&manifest_path)?;
                let mut res = arranger::planned_steps(&loaded)?;
                res.insert("dry_run".to_string(), json!(dry_run));
                if *dry_run {
                    res.insert("applied".to_string(), json!(false));
                    return executed(res);
                }
                if !*yes {
                    res.insert("applied".to_string(), json!(false));
                    res.insert(
                        "reason".to_string(),
                        json!("Pass --yes to execute the batch plan."),
                    );
                    return executed(res);
                }
                let steps = res.get("steps").cloned().unwrap_or_else(|| json!([]));
                let mut client = runtime.client()?;
                let batch_result =
                    remote::call(&mut client, "execute_batch", json!({ "steps": steps }))?;
                res.insert("applied".to_string(), json!(true));
                res.insert("batch".to_string(), Value::Object(batch_result));
                executed(res)
            })
        }
        RemixCmd::ImportAssets {
            project,
            to_arrangement,
        } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "to_arrangement": to_arrangement });
            execute_command(runtime, "remix import-assets", args, || {
                let manifest_path = manifest::resolve_manifest_path(&p)?;
                let plan = if *to_arrangement {
                    arranger::generate_plan(&p, "anime-club", None, "full")?
                } else {
                    output::object(json!({ "steps": [] }))
                };
                let mut res = output::object(json!({
                    "project": manifest_path,
                    "to_arrangement": to_arrangement,
                }));
                for (k, v) in plan {
                    res.insert(k, v);
                }
                executed(res)
            })
        }
        RemixCmd::GenerateDrums {
            project,
            style,
            section,
            bars,
            humanize,
            seed,
            apply,
            track,
            clip,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "style": style,
                "section": section,
                "bars": bars,
                "humanize": humanize,
                "seed": seed,
                "apply": apply,
                "track": track,
                "clip": clip,
            });
            execute_command(runtime, "remix generate drums", args, || {
                let generated = generators::generate_drums(
                    &p,
                    style,
                    section.as_deref(),
                    *bars,
                    *humanize,
                    *seed,
                )?;
                finish_generate(runtime, generated, *apply, *track, *clip)
            })
        }
        RemixCmd::GenerateBass {
            project,
            pattern,
            key,
            section,
            bars,
            follow_chords,
            humanize,
            seed,
            apply,
            track,
            clip,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "pattern": pattern,
                "key": key,
                "section": section,
                "bars": bars,
                "follow_chords": follow_chords,
                "humanize": humanize,
                "seed": seed,
                "apply": apply,
                "track": track,
                "clip": clip,
            });
            execute_command(runtime, "remix generate bass", args, || {
                let generated = generators::generate_bass(
                    &p,
                    pattern,
                    key.as_deref(),
                    section.as_deref(),
                    *bars,
                    *follow_chords,
                    *humanize,
                    *seed,
                )?;
                finish_generate(runtime, generated, *apply, *track, *clip)
            })
        }
        RemixCmd::GenerateChords {
            project,
            progression,
            key,
            section,
            bars_per_chord,
            voicing,
            base_pitch,
            voice_leading,
            apply,
            track,
            clip,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "progression": progression,
                "key": key,
                "section": section,
                "bars_per_chord": bars_per_chord,
                "voicing": voicing,
                "base_pitch": base_pitch,
                "voice_leading": voice_leading,
                "apply": apply,
                "track": track,
                "clip": clip,
            });
            execute_command(runtime, "remix generate chords", args, || {
                let generated = generators::generate_chords(
                    &p,
                    progression,
                    key.as_deref(),
                    section.as_deref(),
                    *bars_per_chord,
                    voicing,
                    *base_pitch,
                    *voice_leading,
                )?;
                finish_generate(runtime, generated, *apply, *track, *clip)
            })
        }
        RemixCmd::VocalChop {
            project,
            source,
            section,
            slice,
            target_track,
            create_trigger,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "source": source,
                "section": section,
                "slice": slice,
                "target_track": target_track,
                "create_trigger": create_trigger,
            });
            execute_command(runtime, "remix vocal-chop", args, || {
                executed(vocal_chop::build_vocal_chop(
                    &p,
                    source,
                    section,
                    slice,
                    target_track.as_deref(),
                    *create_trigger,
                )?)
            })
        }
        RemixCmd::Qa {
            project,
            include_mastering,
            render,
        } => {
            let p = pystr::path_str(project);
            let r = render.as_deref().map(pystr::path_str);
            let args = json!({
                "project": p,
                "include_mastering": include_mastering,
                "render": r,
            });
            execute_command(runtime, "remix qa", args, || {
                let mut res = qa::run_qa(&p)?;
                if !*include_mastering {
                    return executed(res);
                }
                let mastering_qa = mastering::run_mastering_qa(&p, r.as_deref(), false)?;
                let qa_ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let mast_ok = mastering_qa
                    .get("ok")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                res.insert("ok".to_string(), json!(qa_ok && mast_ok));
                res.insert("mastering".to_string(), Value::Object(mastering_qa));
                executed(res)
            })
        }
        RemixCmd::ExportPlan { project, target } => {
            let p = pystr::path_str(project);
            let t = pystr::path_str(target);
            let args = json!({ "project": p, "target": t });
            execute_command(runtime, "remix export-plan", args, || {
                executed(arranger::export_plan(&p, &t)?)
            })
        }
        RemixCmd::SetupSound {
            project,
            kit,
            bass,
            lead,
        } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "kit": kit, "bass": bass, "lead": lead });
            execute_command(runtime, "remix setup-sound", args, || {
                Err(unsupported::fail_unsupported(
                    "remix setup-sound",
                    &[("project", json!(p))],
                ))
            })
        }
        RemixCmd::MixMacro { project, preset } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "preset": preset });
            execute_command(runtime, "remix mix-macro", args, || {
                Err(unsupported::fail_unsupported(
                    "remix mix-macro",
                    &[("project", json!(p))],
                ))
            })
        }
        RemixCmd::SetupMix { project } => {
            let p = pystr::path_str(project);
            execute_command(runtime, "remix setup-mix", json!({ "project": p }), || {
                Err(unsupported::fail_unsupported(
                    "remix setup-mix",
                    &[("project", json!(p))],
                ))
            })
        }
        RemixCmd::SetupReturns { project } => {
            let p = pystr::path_str(project);
            execute_command(
                runtime,
                "remix setup-returns",
                json!({ "project": p }),
                || {
                    Err(unsupported::fail_unsupported(
                        "remix setup-returns",
                        &[("project", json!(p))],
                    ))
                },
            )
        }
        RemixCmd::SetupSidechain { project } => {
            let p = pystr::path_str(project);
            execute_command(
                runtime,
                "remix setup-sidechain",
                json!({ "project": p }),
                || {
                    Err(unsupported::fail_unsupported(
                        "remix setup-sidechain",
                        &[("project", json!(p))],
                    ))
                },
            )
        }
        RemixCmd::DeviceChainApply { project, chain } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "chain": chain });
            execute_command(runtime, "remix device-chain apply", args, || {
                Err(unsupported::fail_unsupported(
                    "remix device-chain apply",
                    &[("project", json!(p))],
                ))
            })
        }
        RemixCmd::MasteringProfileList => {
            execute_command(runtime, "remix mastering profile list", json!({}), || {
                executed(mastering::profiles_list())
            })
        }
        RemixCmd::MasteringTargetSet {
            project,
            profile,
            integrated_lufs,
            true_peak_dbtp_max,
            lra_lu_min,
            lra_lu_max,
            crest_db_min,
            spectrum_profile,
            notes,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "profile": profile,
                "integrated_lufs": integrated_lufs,
                "true_peak_dbtp_max": true_peak_dbtp_max,
                "lra_lu_min": lra_lu_min,
                "lra_lu_max": lra_lu_max,
                "crest_db_min": crest_db_min,
                "spectrum_profile": spectrum_profile,
                "notes": notes,
            });
            execute_command(runtime, "remix mastering target set", args, || {
                executed(mastering::set_targets(
                    &p,
                    profile,
                    *integrated_lufs,
                    *true_peak_dbtp_max,
                    *lra_lu_min,
                    *lra_lu_max,
                    *crest_db_min,
                    spectrum_profile.as_deref(),
                    notes.as_deref(),
                )?)
            })
        }
        RemixCmd::MasteringReferenceAdd {
            project,
            path,
            role,
            id,
            notes,
        } => {
            let p = pystr::path_str(project);
            let path_s = pystr::path_str(path);
            let args = json!({
                "project": p,
                "path": path_s,
                "role": role,
                "id": id,
                "notes": notes,
            });
            execute_command(runtime, "remix mastering reference add", args, || {
                executed(mastering::add_reference(&p, &path_s, role, id, notes)?)
            })
        }
        RemixCmd::MasteringReferenceList { project } => {
            let p = pystr::path_str(project);
            execute_command(
                runtime,
                "remix mastering reference list",
                json!({ "project": p }),
                || executed(mastering::list_references(&p)?),
            )
        }
        RemixCmd::MasteringReferenceRemove { project, id } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "id": id });
            execute_command(runtime, "remix mastering reference remove", args, || {
                executed(mastering::remove_reference(&p, id)?)
            })
        }
        RemixCmd::MasteringReportAdd {
            project,
            kind,
            report,
        } => {
            let p = pystr::path_str(project);
            let r = pystr::path_str(report);
            let args = json!({ "project": p, "kind": kind, "report": r });
            execute_command(runtime, "remix mastering report add", args, || {
                executed(mastering::add_report(&p, kind, &r)?)
            })
        }
        RemixCmd::MasteringPlan {
            project,
            target,
            chain,
        } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "target": target, "chain": chain });
            execute_command(runtime, "remix mastering plan", args, || {
                executed(mastering::plan_chain(&p, target.as_deref(), chain)?)
            })
        }
        RemixCmd::MasteringApply {
            project,
            dry_run,
            yes,
        } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "dry_run": dry_run, "yes": yes });
            execute_command(runtime, "remix mastering apply", args, || {
                let manifest_path = manifest::resolve_manifest_path(&p)?;
                let loaded = manifest::load_manifest(&manifest_path)?;
                let mut res = mastering::apply_chain_plan(&loaded, *dry_run)?;
                if *dry_run {
                    return executed(res);
                }
                if !*yes {
                    res.insert("applied".to_string(), json!(false));
                    res.insert(
                        "reason".to_string(),
                        json!("Pass --yes to execute the batch plan."),
                    );
                    return executed(res);
                }
                let planned = res
                    .get("steps")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut client = runtime.client()?;
                let master = remote::call(&mut client, "master_devices_list", json!({}))?;
                let existing = master
                    .get("devices")
                    .and_then(Value::as_array)
                    .ok_or(Stop::Fallback)?
                    .len();
                let steps = Value::Array(mastering::pin_steps_to_inserted_devices(
                    &planned,
                    i64::try_from(existing).unwrap_or(i64::MAX),
                ));
                res.insert("steps".to_string(), steps.clone());
                let batch_result =
                    remote::call(&mut client, "execute_batch", json!({ "steps": steps }))?;
                let applied_plan = mastering::mark_chain_applied(&p, batch_result.clone())?;
                res.insert("applied".to_string(), json!(true));
                res.insert("batch".to_string(), Value::Object(batch_result));
                res.insert("master_chain_plan".to_string(), Value::Object(applied_plan));
                executed(res)
            })
        }
        RemixCmd::MasteringQa {
            project,
            render,
            strict,
        } => {
            let p = pystr::path_str(project);
            let r = render.as_deref().map(pystr::path_str);
            let args = json!({ "project": p, "render": r, "strict": strict });
            execute_command(runtime, "remix mastering qa", args, || {
                executed(mastering::run_mastering_qa(&p, r.as_deref(), *strict)?)
            })
        }
    }
}

pub fn execute_audio(command: &AudioManifestCmd, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        AudioManifestCmd::AssetAdd {
            project,
            role,
            path,
        } => {
            let p = pystr::path_str(project);
            let path_s = pystr::path_str(path);
            let args = json!({ "project": p, "role": role, "path": path_s });
            execute_command(runtime, "audio asset add", args, || {
                let manifest_path = manifest::resolve_manifest_path(&p)?;
                let asset = assets::add_asset(&p, role, &path_s)?;
                let count = assets::list_assets(&p)?.len();
                executed(output::object(json!({
                    "project": manifest_path,
                    "asset": Value::Object(asset),
                    "asset_count": count,
                })))
            })
        }
        AudioManifestCmd::AssetList { project } => {
            let p = pystr::path_str(project);
            execute_command(runtime, "audio asset list", json!({ "project": p }), || {
                let manifest_path = manifest::resolve_manifest_path(&p)?;
                let list = assets::list_assets(&p)?;
                executed(output::object(json!({
                    "project": manifest_path,
                    "asset_count": list.len(),
                    "assets": list,
                })))
            })
        }
        AudioManifestCmd::AssetRemove {
            project,
            role,
            path,
        } => {
            let p = pystr::path_str(project);
            let path_s = pystr::path_str(path);
            let args = json!({ "project": p, "role": role, "path": path_s });
            execute_command(runtime, "audio asset remove", args, || {
                executed(assets::remove_asset(&p, role, &path_s)?)
            })
        }
        AudioManifestCmd::SectionsImport { project, sections } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "sections": sections });
            execute_command(runtime, "audio sections import", args, || {
                executed(analyze::import_sections(&p, sections)?)
            })
        }
        AudioManifestCmd::BeatgridImport { project, downbeats } => {
            let p = pystr::path_str(project);
            let args = json!({ "project": p, "downbeats": downbeats });
            execute_command(runtime, "audio beatgrid import", args, || {
                executed(analyze::import_beatgrid(&p, downbeats)?)
            })
        }
        AudioManifestCmd::Analyze {
            project,
            detect,
            manual_bpm,
            manual_key,
        } => {
            let p = pystr::path_str(project);
            let args = json!({
                "project": p,
                "detect": detect,
                "manual_bpm": manual_bpm,
                "manual_key": manual_key,
            });
            execute_command(runtime, "audio analyze", args, || {
                executed(analyze::analyze_audio(
                    &p,
                    detect,
                    *manual_bpm,
                    manual_key.as_deref(),
                )?)
            })
        }
        AudioManifestCmd::StemsSplit {
            project,
            provider,
            out,
        } => {
            let p = pystr::path_str(project);
            let out_path = match out {
                Some(o) => pystr::path_str(o),
                None => std::env::current_dir()
                    .ok()
                    .and_then(|d| d.to_str().map(pystr::path_str))?,
            };
            let args = json!({
                "project": p,
                "provider": provider,
                "out": out_path,
            });
            execute_command(runtime, "audio stems split", args, || {
                executed(stems::split_stems(&p, provider, &out_path)?)
            })
        }
        AudioManifestCmd::StemsList { project } => {
            let p = pystr::path_str(project);
            execute_command(runtime, "audio stems list", json!({ "project": p }), || {
                executed(stems::list_stems(&p)?)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_accepts_remix_and_audio_subcommands() {
        assert!(matches!(
            parse(&words(
                "init --source /abs/a.wav --project ./proj --rights-status private_test"
            )),
            Some(RemixCmd::Init { .. })
        ));
        assert!(matches!(
            parse(&words("arrange --project ./p --form anime-dnb")),
            Some(RemixCmd::Arrange { .. })
        ));
        assert!(matches!(
            parse(&words("generate bass --project ./p --no-follow-chords")),
            Some(RemixCmd::GenerateBass {
                follow_chords: false,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("mastering target set --project ./p --profile anime-club-demo --true-peak-dbtp-max -1.0")),
            Some(RemixCmd::MasteringTargetSet {
                true_peak_dbtp_max: Some(v),
                ..
            }) if (v + 1.0).abs() < 1e-12
        ));
        assert!(matches!(
            parse(&words("mastering profile list")),
            Some(RemixCmd::MasteringProfileList)
        ));
        assert!(matches!(
            parse_audio(&words(
                "asset add --project ./p --role vocal --path /abs/v.wav"
            )),
            Some(AudioManifestCmd::AssetAdd { .. })
        ));
        assert!(matches!(
            parse_audio(&words("stems split --project ./p")),
            Some(AudioManifestCmd::StemsSplit { out: None, .. })
        ));
    }

    #[test]
    fn parse_rejects_usage_errors_traps_and_unported_audio() {
        for line in [
            "",
            "--help",
            "init --help",
            "init --source /abs/a.wav --project ./proj [--rights-status private_test]",
            "setup-sound",
            "device-chain apply --project ./p",
            "mastering profile list extra",
            "héllo wörld",
            "generate drums --project ./p --bars=abc",
            "generate bass --project ./p --follow-chords=true",
        ] {
            assert!(parse(&words(line)).is_none(), "remix {line}");
        }
        for line in [
            "",
            "stems split",
            "render --spec s.json --out o.wav",
            "transient analyze --input x.wav",
            "groove extract --input x.wav",
        ] {
            assert!(parse_audio(&words(line)).is_none(), "audio {line}");
        }
    }
}
