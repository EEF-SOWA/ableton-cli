//! Static command descriptor table, mirroring `src/ableton_cli/command_registry.py`.

use std::collections::BTreeSet;

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideEffectKind {
    Read,
    Write,
    Destructive,
}

impl SideEffectKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Destructive => "destructive",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideEffectSpec {
    pub kind: SideEffectKind,
    pub idempotent: bool,
    pub requires_confirmation: bool,
}

impl SideEffectSpec {
    pub fn to_contract_metadata(self) -> Value {
        json!({
            "kind": self.kind.as_str(),
            "idempotent": self.idempotent,
            "requires_confirmation": self.requires_confirmation,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandDescriptor {
    pub command_name: &'static str,
    pub remote_command: Option<&'static str>,
    pub side_effect: SideEffectSpec,
}

const READ: SideEffectSpec = SideEffectSpec {
    kind: SideEffectKind::Read,
    idempotent: true,
    requires_confirmation: false,
};
const WRITE: SideEffectSpec = SideEffectSpec {
    kind: SideEffectKind::Write,
    idempotent: false,
    requires_confirmation: false,
};
const DESTRUCTIVE: SideEffectSpec = SideEffectSpec {
    kind: SideEffectKind::Destructive,
    idempotent: false,
    requires_confirmation: true,
};

const fn d(
    command_name: &'static str,
    remote_command: Option<&'static str>,
    side_effect: SideEffectSpec,
) -> CommandDescriptor {
    CommandDescriptor {
        command_name,
        remote_command,
        side_effect,
    }
}

pub const COMMAND_DESCRIPTORS: &[CommandDescriptor] = &[
    d(
        "arrange clip-to-arrangement",
        Some("track_clip_to_arrangement"),
        WRITE,
    ),
    d("arrange cue-jump", Some("cue_jump"), WRITE),
    d("arrange duplicate-scene", Some("scenes_duplicate"), WRITE),
    d("arrange duplicate-track", Some("tracks_duplicate"), WRITE),
    d("arrange jump-by", Some("song_jump_by"), WRITE),
    d(
        "arrange reenable-automation",
        Some("song_reenable_automation"),
        DESTRUCTIVE,
    ),
    d("arrange stop-track", Some("track_stop_clips"), WRITE),
    d(
        "arrangement clip create",
        Some("arrangement_clip_create"),
        WRITE,
    ),
    d(
        "arrangement clip delete",
        Some("arrangement_clip_delete"),
        DESTRUCTIVE,
    ),
    d(
        "arrangement clip file replace",
        Some("arrangement_clip_file_replace"),
        WRITE,
    ),
    d(
        "arrangement clip gain set",
        Some("arrangement_clip_gain_set"),
        WRITE,
    ),
    d("arrangement clip list", Some("arrangement_clip_list"), READ),
    d(
        "arrangement clip loop set",
        Some("arrangement_clip_loop_set"),
        WRITE,
    ),
    d(
        "arrangement clip marker set",
        Some("arrangement_clip_marker_set"),
        WRITE,
    ),
    d(
        "arrangement clip notes add",
        Some("arrangement_clip_notes_add"),
        WRITE,
    ),
    d(
        "arrangement clip notes clear",
        Some("arrangement_clip_notes_clear"),
        DESTRUCTIVE,
    ),
    d(
        "arrangement clip notes get",
        Some("arrangement_clip_notes_get"),
        READ,
    ),
    d(
        "arrangement clip notes import-browser",
        Some("arrangement_clip_notes_import_browser"),
        DESTRUCTIVE,
    ),
    d(
        "arrangement clip notes replace",
        Some("arrangement_clip_notes_replace"),
        DESTRUCTIVE,
    ),
    d(
        "arrangement clip props get",
        Some("arrangement_clip_props_get"),
        READ,
    ),
    d(
        "arrangement clip transpose set",
        Some("arrangement_clip_transpose_set"),
        WRITE,
    ),
    d(
        "arrangement clip warp get",
        Some("arrangement_clip_warp_get"),
        READ,
    ),
    d(
        "arrangement clip warp set",
        Some("arrangement_clip_warp_set"),
        WRITE,
    ),
    d(
        "arrangement from-session",
        Some("arrangement_from_session"),
        WRITE,
    ),
    d("arrangement locator add", Some("locator_add"), WRITE),
    d(
        "arrangement locator delete",
        Some("locator_delete"),
        DESTRUCTIVE,
    ),
    d("arrangement locator list", Some("locators_list"), READ),
    d(
        "arrangement record start",
        Some("arrangement_record_start"),
        WRITE,
    ),
    d(
        "arrangement record stop",
        Some("arrangement_record_stop"),
        WRITE,
    ),
    d("audio analyze", None, WRITE),
    d("audio asset add", None, WRITE),
    d("audio asset list", None, READ),
    d("audio asset remove", None, WRITE),
    d("audio beatgrid import", None, WRITE),
    d("audio groove extract", None, WRITE),
    d("audio render", None, WRITE),
    d("audio sections import", None, WRITE),
    d("audio stems list", None, READ),
    d("audio stems split", None, WRITE),
    d("audio transient analyze", None, WRITE),
    d("batch run", Some("execute_batch"), DESTRUCTIVE),
    d("batch stream", None, DESTRUCTIVE),
    d("browser categories", Some("get_browser_categories"), READ),
    d("browser item", Some("get_browser_item"), READ),
    d("browser items", Some("get_browser_items"), READ),
    d(
        "browser items-at-path",
        Some("get_browser_items_at_path"),
        READ,
    ),
    d("browser load", Some("load_instrument_or_effect"), WRITE),
    d("browser load-drum-kit", Some("load_drum_kit"), WRITE),
    d(
        "browser load-main",
        Some("load_instrument_or_effect"),
        WRITE,
    ),
    d("browser rescan", Some("invalidate_browser_cache"), READ),
    d("browser search", Some("search_browser_items"), READ),
    d("browser tree", Some("get_browser_tree"), READ),
    d("clip active get", Some("clip_active_get"), READ),
    d("clip active set", Some("clip_active_set"), WRITE),
    d("clip chords set", None, WRITE),
    d("clip color get", Some("clip_color_get"), READ),
    d("clip color set", Some("clip_color_set"), WRITE),
    d("clip create", Some("create_clip"), WRITE),
    d(
        "clip cut-to-drum-rack",
        Some("clip_cut_to_drum_rack"),
        DESTRUCTIVE,
    ),
    d("clip delete", Some("clip_delete"), DESTRUCTIVE),
    d("clip duplicate", Some("clip_duplicate"), WRITE),
    d("clip duplicate-many", Some("clip_duplicate"), WRITE),
    d(
        "clip envelope clear",
        Some("clip_envelope_clear"),
        DESTRUCTIVE,
    ),
    d("clip envelope set", Some("clip_envelope_set"), DESTRUCTIVE),
    d("clip envelope shape", None, WRITE),
    d("clip file path get", Some("clip_file_path_get"), READ),
    d("clip file replace", Some("clip_file_replace"), DESTRUCTIVE),
    d("clip fire", Some("fire_clip"), WRITE),
    d("clip gain set", Some("clip_gain_set"), WRITE),
    d(
        "clip groove amount set",
        Some("clip_groove_amount_set"),
        WRITE,
    ),
    d("clip groove clear", Some("clip_groove_clear"), DESTRUCTIVE),
    d("clip groove get", Some("clip_groove_get"), READ),
    d("clip groove set", Some("clip_groove_set"), WRITE),
    d("clip loop set", Some("clip_loop_set"), WRITE),
    d("clip marker set", Some("clip_marker_set"), WRITE),
    d("clip melody set", None, WRITE),
    d("clip name set", Some("set_clip_name"), WRITE),
    d("clip name set-many", None, WRITE),
    d("clip notes add", Some("add_notes_to_clip"), WRITE),
    d("clip notes analyze", Some("get_clip_notes"), READ),
    d("clip notes apply-groove", None, WRITE),
    d("clip notes arpeggiate", None, WRITE),
    d("clip notes clear", Some("clear_clip_notes"), DESTRUCTIVE),
    d("clip notes euclidean", None, WRITE),
    d("clip notes export-midi", None, WRITE),
    d("clip notes get", Some("get_clip_notes"), READ),
    d("clip notes groove extract", None, WRITE),
    d("clip notes humanize", Some("clip_notes_humanize"), WRITE),
    d(
        "clip notes import-browser",
        Some("load_instrument_or_effect"),
        DESTRUCTIVE,
    ),
    d("clip notes import-midi", None, WRITE),
    d("clip notes quantize", Some("clip_notes_quantize"), WRITE),
    d("clip notes ratchet", None, WRITE),
    d(
        "clip notes replace",
        Some("replace_clip_notes"),
        DESTRUCTIVE,
    ),
    d("clip notes retrograde", None, WRITE),
    d("clip notes transpose", Some("clip_notes_transpose"), WRITE),
    d("clip notes transpose-in-scale", None, WRITE),
    d("clip notes update", Some("update_clip_notes"), WRITE),
    d(
        "clip notes velocity-scale",
        Some("clip_notes_velocity_scale"),
        WRITE,
    ),
    d("clip place-pattern", None, WRITE),
    d("clip props get", Some("clip_props_get"), READ),
    d("clip stop", Some("stop_clip"), WRITE),
    d("clip transpose set", Some("clip_transpose_set"), WRITE),
    d("clip warp conform", None, WRITE),
    d("clip warp get", Some("clip_warp_get"), READ),
    d("clip warp set", Some("clip_warp_set"), WRITE),
    d(
        "clip warp-marker add",
        Some("clip_warp_marker_add"),
        DESTRUCTIVE,
    ),
    d("clip warp-marker list", Some("clip_warp_marker_list"), READ),
    d(
        "clip warp-marker move",
        Some("clip_warp_marker_move"),
        DESTRUCTIVE,
    ),
    d(
        "clip warp-marker remove",
        Some("clip_warp_marker_remove"),
        DESTRUCTIVE,
    ),
    d("clip-edit crop", Some("clip_crop"), DESTRUCTIVE),
    d(
        "clip-edit duplicate-loop",
        Some("clip_duplicate_loop"),
        WRITE,
    ),
    d("completion", None, READ),
    d("config init", None, DESTRUCTIVE),
    d("config set", None, DESTRUCTIVE),
    d("config show", None, READ),
    d("device active get", Some("device_active_get"), READ),
    d("device active set", Some("device_active_set"), WRITE),
    d("device chains list", Some("device_chains_list"), READ),
    d("device delete", Some("device_delete"), DESTRUCTIVE),
    d("device insert", Some("device_insert"), WRITE),
    d("device learn", None, WRITE),
    d("device macro list", Some("device_macro_list"), READ),
    d("device macro set", Some("device_macro_set"), WRITE),
    d("device move", Some("device_move"), WRITE),
    d(
        "device parameter select",
        Some("device_parameter_select"),
        WRITE,
    ),
    d("device parameter set", Some("set_device_parameter"), WRITE),
    d(
        "device parameter set-display",
        Some("device_parameter_display_set"),
        WRITE,
    ),
    d(
        "device parameters list",
        Some("device_parameters_list"),
        READ,
    ),
    d("device preset list", Some("device_preset_list"), READ),
    d("device preset set", Some("device_preset_set"), WRITE),
    d("device sidechain get", Some("device_sidechain_get"), READ),
    d("device sidechain set", Some("device_sidechain_set"), WRITE),
    d("doctor", None, READ),
    d(
        "effect auto-filter keys",
        Some("list_standard_effect_keys"),
        READ,
    ),
    d(
        "effect auto-filter observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect auto-filter set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d(
        "effect compressor keys",
        Some("list_standard_effect_keys"),
        READ,
    ),
    d(
        "effect compressor observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect compressor set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d("effect eq8 keys", Some("list_standard_effect_keys"), READ),
    d(
        "effect eq8 observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect eq8 set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d("effect find", Some("find_effect_devices"), READ),
    d(
        "effect hybrid-reverb keys",
        Some("list_standard_effect_keys"),
        READ,
    ),
    d(
        "effect hybrid-reverb observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect hybrid-reverb set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d(
        "effect limiter keys",
        Some("list_standard_effect_keys"),
        READ,
    ),
    d(
        "effect limiter observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect limiter set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d("effect observe", Some("observe_effect_parameters"), READ),
    d(
        "effect parameter set",
        Some("set_effect_parameter_safe"),
        WRITE,
    ),
    d(
        "effect parameters list",
        Some("list_effect_parameters"),
        READ,
    ),
    d(
        "effect reverb keys",
        Some("list_standard_effect_keys"),
        READ,
    ),
    d(
        "effect reverb observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect reverb set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d("effect roar keys", Some("list_standard_effect_keys"), READ),
    d(
        "effect roar observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect roar set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d(
        "effect shifter keys",
        Some("list_standard_effect_keys"),
        READ,
    ),
    d(
        "effect shifter observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect shifter set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d(
        "effect utility keys",
        Some("list_standard_effect_keys"),
        READ,
    ),
    d(
        "effect utility observe",
        Some("observe_standard_effect_state"),
        READ,
    ),
    d(
        "effect utility set",
        Some("set_standard_effect_parameter_safe"),
        WRITE,
    ),
    d("install-remote-script", None, DESTRUCTIVE),
    d("install-skill", None, DESTRUCTIVE),
    d("live-dialog recover", None, WRITE),
    d("live-dialog status", None, READ),
    d("live-menu bounce", None, DESTRUCTIVE),
    d("live-menu flatten", None, DESTRUCTIVE),
    d("live-menu freeze", None, WRITE),
    d("live-menu group", None, WRITE),
    d("live-menu list", None, READ),
    d("live-menu run", None, DESTRUCTIVE),
    d("live-menu to-midi", None, WRITE),
    d("live-menu unfreeze", None, WRITE),
    d("live-menu ungroup", None, WRITE),
    d("live-set hide", None, WRITE),
    d("live-set open", None, DESTRUCTIVE),
    d("live-set restart", None, DESTRUCTIVE),
    d("live-set save", None, WRITE),
    d("live-set start", None, DESTRUCTIVE),
    d("lom call", Some("lom_call"), DESTRUCTIVE),
    d("lom describe", Some("lom_describe"), READ),
    d("lom get", Some("lom_get"), READ),
    d("lom query", Some("lom_query"), READ),
    d("lom set", Some("lom_set"), WRITE),
    d("master devices list", Some("master_devices_list"), READ),
    d(
        "master effect compressor keys",
        Some("master_effect_keys"),
        READ,
    ),
    d(
        "master effect compressor observe",
        Some("master_effect_observe"),
        READ,
    ),
    d(
        "master effect compressor set",
        Some("master_effect_set"),
        WRITE,
    ),
    d("master effect eq8 keys", Some("master_effect_keys"), READ),
    d(
        "master effect eq8 observe",
        Some("master_effect_observe"),
        READ,
    ),
    d("master effect eq8 set", Some("master_effect_set"), WRITE),
    d(
        "master effect limiter keys",
        Some("master_effect_keys"),
        READ,
    ),
    d(
        "master effect limiter observe",
        Some("master_effect_observe"),
        READ,
    ),
    d(
        "master effect limiter set",
        Some("master_effect_set"),
        WRITE,
    ),
    d(
        "master effect utility keys",
        Some("master_effect_keys"),
        READ,
    ),
    d(
        "master effect utility observe",
        Some("master_effect_observe"),
        READ,
    ),
    d(
        "master effect utility set",
        Some("master_effect_set"),
        WRITE,
    ),
    d("master info", Some("master_info"), READ),
    d("master meter get", Some("master_meter_get"), READ),
    d("master panning get", Some("master_panning_get"), READ),
    d("master panning set", Some("master_panning_set"), WRITE),
    d("master volume get", Some("master_volume_get"), READ),
    d("master volume set", Some("master_volume_set"), WRITE),
    d("mixer audit", Some("mixer_audit"), READ),
    d("mixer crossfader get", Some("mixer_crossfader_get"), READ),
    d("mixer crossfader set", Some("mixer_crossfader_set"), WRITE),
    d("mixer cue-routing get", Some("mixer_cue_routing_get"), READ),
    d(
        "mixer cue-routing set",
        Some("mixer_cue_routing_set"),
        WRITE,
    ),
    d("mixer cue-volume get", Some("mixer_cue_volume_get"), READ),
    d("mixer cue-volume set", Some("mixer_cue_volume_set"), WRITE),
    d("ping", Some("ping"), READ),
    d("plugin-window open", None, WRITE),
    d("plugin-window toggle", None, WRITE),
    d("plugins info", None, READ),
    d("plugins install", None, DESTRUCTIVE),
    d("plugins list", None, READ),
    d("plugins sync", None, DESTRUCTIVE),
    d("plugins uninstall", None, DESTRUCTIVE),
    d("plugins update", None, DESTRUCTIVE),
    d("rack chain-insert", Some("chain_insert"), WRITE),
    d("rack param-reset", Some("device_parameter_reset"), WRITE),
    d("rack randomize", Some("rack_macros_randomize"), WRITE),
    d("rack variation", Some("rack_variation"), DESTRUCTIVE),
    d("record capture-midi", Some("capture_midi"), WRITE),
    d("record set", Some("record_set"), WRITE),
    d("record status", Some("record_state_get"), READ),
    d("remix apply", None, WRITE),
    d("remix arrange", None, WRITE),
    d("remix device-chain apply", None, WRITE),
    d("remix export-plan", None, WRITE),
    d("remix generate bass", None, WRITE),
    d("remix generate chords", None, WRITE),
    d("remix generate drums", None, WRITE),
    d("remix import-assets", None, WRITE),
    d("remix init", None, WRITE),
    d("remix inspect", None, READ),
    d("remix mastering apply", None, WRITE),
    d("remix mastering plan", None, WRITE),
    d("remix mastering profile list", None, READ),
    d("remix mastering qa", None, READ),
    d("remix mastering reference add", None, WRITE),
    d("remix mastering reference list", None, READ),
    d("remix mastering reference remove", None, WRITE),
    d("remix mastering report add", None, WRITE),
    d("remix mastering target set", None, WRITE),
    d("remix mix-macro", None, WRITE),
    d("remix plan", None, WRITE),
    d("remix qa", None, READ),
    d("remix set-target", None, WRITE),
    d("remix setup-mix", None, WRITE),
    d("remix setup-returns", None, WRITE),
    d("remix setup-sidechain", None, WRITE),
    d("remix setup-sound", None, WRITE),
    d("remix vocal-chop", None, WRITE),
    d(
        "return-track meter get",
        Some("return_track_meter_get"),
        READ,
    ),
    d("return-track mute get", Some("return_track_mute_get"), READ),
    d(
        "return-track mute set",
        Some("return_track_mute_set"),
        WRITE,
    ),
    d("return-track solo get", Some("return_track_solo_get"), READ),
    d(
        "return-track solo set",
        Some("return_track_solo_set"),
        WRITE,
    ),
    d(
        "return-track volume get",
        Some("return_track_volume_get"),
        READ,
    ),
    d(
        "return-track volume set",
        Some("return_track_volume_set"),
        WRITE,
    ),
    d("return-tracks create", Some("return_track_create"), WRITE),
    d(
        "return-tracks delete",
        Some("return_track_delete"),
        DESTRUCTIVE,
    ),
    d("return-tracks list", Some("return_tracks_list"), READ),
    d("return-tracks rename", Some("return_track_rename"), WRITE),
    d("scenes create", Some("create_scene"), WRITE),
    d("scenes delete", Some("scenes_delete"), DESTRUCTIVE),
    d("scenes fire", Some("fire_scene"), WRITE),
    d("scenes list", Some("scenes_list"), READ),
    d("scenes move", Some("scenes_move"), WRITE),
    d("scenes name set", Some("set_scene_name"), WRITE),
    d("screenshot", None, WRITE),
    d("session capture", None, WRITE),
    d("session capture-direct", None, WRITE),
    d("session capture-mix", None, WRITE),
    d("session capture-tracks", None, WRITE),
    d("session diff", None, READ),
    d("session events", None, READ),
    d("session info", Some("get_session_info"), READ),
    d("session snapshot", Some("session_snapshot"), READ),
    d("session stop-all-clips", Some("stop_all_clips"), WRITE),
    d("session watch", None, READ),
    d("set automation shape", None, WRITE),
    d("set automation write", None, WRITE),
    d("set clip replace-audio", None, WRITE),
    d("set diff", None, READ),
    d("set follow-action", None, WRITE),
    d("set group create", None, WRITE),
    d("set inspect", None, READ),
    d("set lint", None, READ),
    d("set locators replace", None, WRITE),
    d("set modulator map", None, WRITE),
    d("set plugins configure", None, WRITE),
    d("set plugins list", None, READ),
    d("set plugins params", None, READ),
    d("set plugins preset", None, WRITE),
    d("set tempo set", None, WRITE),
    d("shortcuts", None, READ),
    d("song build", None, WRITE),
    d("song capture", Some("capture_and_insert_scene"), WRITE),
    d("song export audio", Some("song_export_audio"), WRITE),
    d("song info", Some("song_info"), READ),
    d("song new", Some("song_new"), DESTRUCTIVE),
    d("song redo", Some("song_redo"), DESTRUCTIVE),
    d("song save", Some("song_save"), WRITE),
    d("song scale get", Some("song_scale_get"), READ),
    d("song scale set", Some("song_scale_set"), WRITE),
    d("song undo", Some("song_undo"), DESTRUCTIVE),
    d("song undo-step", Some("song_undo_step"), WRITE),
    d("synth drift keys", Some("list_standard_synth_keys"), READ),
    d(
        "synth drift observe",
        Some("observe_standard_synth_state"),
        READ,
    ),
    d(
        "synth drift set",
        Some("set_standard_synth_parameter_safe"),
        WRITE,
    ),
    d("synth find", Some("find_synth_devices"), READ),
    d("synth meld keys", Some("list_standard_synth_keys"), READ),
    d(
        "synth meld observe",
        Some("observe_standard_synth_state"),
        READ,
    ),
    d(
        "synth meld set",
        Some("set_standard_synth_parameter_safe"),
        WRITE,
    ),
    d("synth observe", Some("observe_synth_parameters"), READ),
    d(
        "synth parameter set",
        Some("set_synth_parameter_safe"),
        WRITE,
    ),
    d("synth parameters list", Some("list_synth_parameters"), READ),
    d(
        "synth wavetable keys",
        Some("list_standard_synth_keys"),
        READ,
    ),
    d(
        "synth wavetable observe",
        Some("observe_standard_synth_state"),
        READ,
    ),
    d(
        "synth wavetable set",
        Some("set_standard_synth_parameter_safe"),
        WRITE,
    ),
    d("track arm get", Some("track_arm_get"), READ),
    d("track arm set", Some("track_arm_set"), WRITE),
    d("track info", Some("get_track_info"), READ),
    d("track meter get", Some("track_meter_get"), READ),
    d("track mute get", Some("track_mute_get"), READ),
    d("track mute set", Some("track_mute_set"), WRITE),
    d("track name set", Some("set_track_name"), WRITE),
    d("track panning get", Some("track_panning_get"), READ),
    d("track panning set", Some("track_panning_set"), WRITE),
    d(
        "track routing input get",
        Some("track_routing_input_get"),
        READ,
    ),
    d(
        "track routing input set",
        Some("track_routing_input_set"),
        WRITE,
    ),
    d(
        "track routing output get",
        Some("track_routing_output_get"),
        READ,
    ),
    d(
        "track routing output set",
        Some("track_routing_output_set"),
        WRITE,
    ),
    d("track send get", Some("track_send_get"), READ),
    d("track send set", Some("track_send_set"), WRITE),
    d("track solo get", Some("track_solo_get"), READ),
    d("track solo set", Some("track_solo_set"), WRITE),
    d("track volume get", Some("track_volume_get"), READ),
    d("track volume set", Some("track_volume_set"), WRITE),
    d("tracks create audio", Some("create_audio_track"), WRITE),
    d("tracks create midi", Some("create_midi_track"), WRITE),
    d("tracks delete", Some("tracks_delete"), DESTRUCTIVE),
    d("tracks list", Some("tracks_list"), READ),
    d("transport continue", Some("transport_play"), WRITE),
    d("transport metronome get", Some("metronome_get"), READ),
    d("transport metronome set", Some("metronome_set"), WRITE),
    d("transport play", Some("transport_play"), WRITE),
    d(
        "transport position get",
        Some("transport_position_get"),
        READ,
    ),
    d(
        "transport position set",
        Some("transport_position_set"),
        WRITE,
    ),
    d("transport rewind", Some("transport_rewind"), WRITE),
    d("transport stop", Some("transport_stop"), WRITE),
    d("transport tap-tempo", Some("tap_tempo"), WRITE),
    d("transport tempo get", Some("transport_tempo_get"), READ),
    d("transport tempo set", Some("transport_tempo_set"), WRITE),
    d("transport toggle", Some("transport_toggle"), WRITE),
    d("view follow", Some("view_follow_set"), WRITE),
    d("view select", Some("view_select"), WRITE),
    d("view show", Some("view_show"), WRITE),
    d("wait-ready", None, READ),
];

pub const REMOTE_COMMAND_ALIASES: &[&str] = &[
    "master_effect_compressor_set",
    "master_effect_eq8_set",
    "master_effect_limiter_set",
    "master_effect_utility_set",
    "set_tempo",
    "start_playback",
    "stop_playback",
];

pub fn descriptor_for(command_name: &str) -> Option<CommandDescriptor> {
    COMMAND_DESCRIPTORS
        .binary_search_by_key(&command_name, |item| item.command_name)
        .ok()
        .map(|idx| COMMAND_DESCRIPTORS[idx])
}

pub fn required_remote_commands() -> BTreeSet<&'static str> {
    let mut names: BTreeSet<&'static str> = COMMAND_DESCRIPTORS
        .iter()
        .filter_map(|item| item.remote_command)
        .collect();
    names.extend(REMOTE_COMMAND_ALIASES.iter().copied());
    names
}

pub fn read_only_remote_commands() -> BTreeSet<&'static str> {
    COMMAND_DESCRIPTORS
        .iter()
        .filter(|item| item.side_effect.kind == SideEffectKind::Read)
        .filter_map(|item| item.remote_command)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_are_sorted_and_unique() {
        for pair in COMMAND_DESCRIPTORS.windows(2) {
            assert!(
                pair[0].command_name < pair[1].command_name,
                "out of order: {} >= {}",
                pair[0].command_name,
                pair[1].command_name
            );
        }
        assert_eq!(descriptor_for("ping").unwrap().remote_command, Some("ping"));
        assert!(
            descriptor_for("song new")
                .unwrap()
                .side_effect
                .requires_confirmation
        );
        assert!(required_remote_commands().contains("ping"));
        assert!(required_remote_commands().contains("set_tempo"));
        assert!(read_only_remote_commands().contains("ping"));
        assert!(!read_only_remote_commands().contains("song_new"));
    }

    #[test]
    fn commands_that_only_read_are_marked_read() {
        for name in [
            "remix inspect",
            "remix mastering qa",
            "remix qa",
            "session events",
        ] {
            let kind = descriptor_for(name).unwrap().side_effect.kind;
            assert!(kind == SideEffectKind::Read, "{name}");
        }
    }

    #[test]
    fn required_remote_commands_match_the_remote_script_handlers() {
        let served = remote_script_handler_names();
        let required: BTreeSet<String> = required_remote_commands()
            .into_iter()
            .map(str::to_string)
            .collect();
        let missing: Vec<_> = required.difference(&served).collect();
        let undeclared: Vec<_> = served.difference(&required).collect();
        assert!(
            missing.is_empty(),
            "not served by the Remote Script: {missing:?}"
        );
        assert!(
            undeclared.is_empty(),
            "not declared by the CLI: {undeclared:?}"
        );
    }

    /// The names `command_backend_registry.py` puts in `_HANDLERS`: its own entries and every
    /// `*_HANDLERS` table it merges, with the `f"..{family}.."` keys of the device families expanded.
    fn remote_script_handler_names() -> BTreeSet<String> {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../remote_script/AbletonCliRemote"
        );
        let read = |name: &str| std::fs::read_to_string(format!("{dir}/{name}.py")).unwrap();
        let registry = read("command_backend_registry");
        let mut names = BTreeSet::new();
        for line in registry.lines() {
            let entry = line
                .strip_prefix("        \"")
                .or_else(|| line.strip_prefix("    handlers[\""));
            if let Some((name, _)) = entry.and_then(|rest| rest.split_once('"')) {
                names.insert(name.to_string());
            }
            let Some(table) = line
                .strip_prefix("    handlers.update(")
                .and_then(|rest| rest.strip_suffix(')'))
            else {
                continue;
            };
            let import = registry
                .lines()
                .find(|line| line.ends_with(&format!(" import {table}")))
                .unwrap_or_else(|| panic!("no import of {table}"));
            let module = import.split_whitespace().nth(1).unwrap();
            let source = read(module.trim_start_matches('.'));
            let (_, body) = source
                .split_once(&format!("\n{table}: dict[str, Handler] = {{\n"))
                .unwrap_or_else(|| panic!("no {table} table"));
            let body = body.split("\n}").next().unwrap();
            let templates: Vec<&str> = source
                .lines()
                .filter_map(|line| line.trim_start().strip_prefix("f\""))
                .filter_map(|rest| rest.split_once("\": _").map(|(name, _)| name))
                .collect();
            let mut in_family = false;
            for line in body.lines() {
                if let Some((name, _)) = line
                    .strip_prefix("    \"")
                    .and_then(|rest| rest.split_once('"'))
                {
                    names.insert(name.to_string());
                }
                if in_family {
                    let family = line.trim().trim_end_matches(',').trim_matches('"');
                    names.extend(templates.iter().map(|t| t.replace("{family}", family)));
                }
                in_family = line == "    **_device_family_handlers(";
            }
        }
        names
    }
}
