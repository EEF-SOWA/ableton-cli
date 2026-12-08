//! The `browser` command group, as in `commands/browser.py` and `client/_client_browser_scenes.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::pystr::{self, IntParse};
use crate::remote::{
    call, executed, parse_int_arg, require_non_empty_string, require_non_negative,
    resolve_uri_or_path_target,
};
use crate::runtime::{Runtime, execute_command};

pub enum Browser {
    Tree {
        category_type: String,
    },
    ItemsAtPath {
        path: String,
    },
    Item {
        target: String,
    },
    Categories {
        category_type: String,
    },
    Items {
        path: String,
        item_type: String,
        limit: i64,
        offset: i64,
    },
    Search {
        query: String,
        path: Option<String>,
        item_type: String,
        limit: i64,
        offset: i64,
        exact: bool,
        case_sensitive: bool,
    },
    Load {
        track: String,
        target: String,
        target_track_mode: String,
        clip_slot: Option<i64>,
        notes_mode: Option<String>,
        preserve_track_name: bool,
        import_length: bool,
        import_groove: bool,
    },
    LoadMain {
        target: String,
    },
    LoadDrumKit {
        track: i64,
        rack_uri: String,
        kit_uri: Option<String>,
        kit_path: Option<String>,
    },
    Rescan,
}

fn split_flag(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((n, v)) if n.starts_with("--") => (n, Some(v)),
        _ => (token, None),
    }
}

fn take_val<'a>(
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<&'a str> {
    match inline {
        Some(v) => Some(v),
        None => iter.next().map(String::as_str),
    }
}

fn parse_pos_only(rest: &[String], expected: usize) -> Option<Vec<String>> {
    let mut positionals = Vec::new();
    let mut after_double_dash = false;
    for token in rest {
        if after_double_dash {
            positionals.push(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        if token.starts_with('-') && token != "-" {
            return None;
        }
        positionals.push(token.clone());
    }
    (positionals.len() == expected).then_some(positionals)
}

fn parse_optional_category(rest: &[String]) -> Option<String> {
    let mut positionals = Vec::new();
    let mut after_double_dash = false;
    for token in rest {
        if after_double_dash {
            positionals.push(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        if token.starts_with('-') && token != "-" {
            return None;
        }
        positionals.push(token.clone());
    }
    match positionals.len() {
        0 => Some("all".to_string()),
        1 => Some(positionals.pop().expect("len == 1")),
        _ => None,
    }
}

fn parse_items(rest: &[String]) -> Option<Browser> {
    let mut path: Option<String> = None;
    let mut item_type: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut after_double_dash = false;
    let mut iter = rest.iter();

    while let Some(token) = iter.next() {
        if after_double_dash || !token.starts_with('-') || token == "-" {
            if path.is_some() {
                return None;
            }
            path = Some(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        let (name, inline) = split_flag(token);
        let val = take_val(inline, &mut iter)?;
        match name {
            "--item-type" if item_type.is_none() => item_type = Some(val.to_string()),
            "--limit" if limit.is_none() => limit = Some(parse_int_arg(val, true)?),
            "--offset" if offset.is_none() => offset = Some(parse_int_arg(val, true)?),
            _ => return None,
        }
    }

    Some(Browser::Items {
        path: path?,
        item_type: item_type.unwrap_or_else(|| "all".to_string()),
        limit: limit.unwrap_or(100),
        offset: offset.unwrap_or(0),
    })
}

fn parse_search(rest: &[String]) -> Option<Browser> {
    let mut query: Option<String> = None;
    let mut path: Option<String> = None;
    let mut item_type: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut exact = false;
    let mut case_sensitive = false;
    let mut after_double_dash = false;
    let mut iter = rest.iter();

    while let Some(token) = iter.next() {
        if after_double_dash || !token.starts_with('-') || token == "-" {
            if query.is_some() {
                return None;
            }
            query = Some(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        let (name, inline) = split_flag(token);
        match name {
            "--exact" if inline.is_none() && !exact => exact = true,
            "--case-sensitive" if inline.is_none() && !case_sensitive => case_sensitive = true,
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--item-type" if item_type.is_none() => {
                item_type = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--limit" if limit.is_none() => {
                limit = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--offset" if offset.is_none() => {
                offset = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            _ => return None,
        }
    }

    Some(Browser::Search {
        query: query?,
        path,
        item_type: item_type.unwrap_or_else(|| "loadable".to_string()),
        limit: limit.unwrap_or(50),
        offset: offset.unwrap_or(0),
        exact,
        case_sensitive,
    })
}

fn parse_load(rest: &[String]) -> Option<Browser> {
    let mut positionals = Vec::new();
    let mut target_track_mode: Option<String> = None;
    let mut clip_slot: Option<i64> = None;
    let mut notes_mode: Option<String> = None;
    let mut preserve_track_name = false;
    let mut import_length: Option<bool> = None;
    let mut import_groove: Option<bool> = None;
    let mut after_double_dash = false;
    let mut iter = rest.iter();

    while let Some(token) = iter.next() {
        if after_double_dash || !token.starts_with('-') || token == "-" {
            positionals.push(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        let (name, inline) = split_flag(token);
        match name {
            "--target-track-mode" if target_track_mode.is_none() => {
                target_track_mode = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--clip-slot" if clip_slot.is_none() => {
                clip_slot = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--notes-mode" if notes_mode.is_none() => {
                notes_mode = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--preserve-track-name" if inline.is_none() && !preserve_track_name => {
                preserve_track_name = true;
            }
            "--import-length" if inline.is_none() && import_length.is_none() => {
                import_length = Some(true);
            }
            "--no-import-length" if inline.is_none() && import_length.is_none() => {
                import_length = Some(false);
            }
            "--import-groove" if inline.is_none() && import_groove.is_none() => {
                import_groove = Some(true);
            }
            "--no-import-groove" if inline.is_none() && import_groove.is_none() => {
                import_groove = Some(false);
            }
            _ => return None,
        }
    }

    let [track, target] = <[String; 2]>::try_from(positionals).ok()?;
    Some(Browser::Load {
        track,
        target,
        target_track_mode: target_track_mode.unwrap_or_else(|| "auto".to_string()),
        clip_slot,
        notes_mode,
        preserve_track_name,
        import_length: import_length.unwrap_or(false),
        import_groove: import_groove.unwrap_or(false),
    })
}

fn parse_load_drum_kit(rest: &[String]) -> Option<Browser> {
    let mut track: Option<i64> = None;
    let mut rack_uri: Option<String> = None;
    let mut kit_uri: Option<String> = None;
    let mut kit_path: Option<String> = None;
    let mut after_double_dash = false;
    let mut iter = rest.iter();

    while let Some(token) = iter.next() {
        if after_double_dash || !token.starts_with('-') || token == "-" {
            if track.is_none() {
                track = Some(parse_int_arg(token, after_double_dash)?);
            } else if rack_uri.is_none() {
                rack_uri = Some(token.clone());
            } else {
                return None;
            }
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        let (name, inline) = split_flag(token);
        let val = take_val(inline, &mut iter)?;
        match name {
            "--kit-uri" if kit_uri.is_none() => kit_uri = Some(val.to_string()),
            "--kit-path" if kit_path.is_none() => kit_path = Some(val.to_string()),
            _ => return None,
        }
    }

    Some(Browser::LoadDrumKit {
        track: track?,
        rack_uri: rack_uri?,
        kit_uri,
        kit_path,
    })
}

pub fn parse(args: &[String]) -> Option<Browser> {
    let head = args.first()?.as_str();
    let rest = &args[1..];
    match head {
        "tree" => {
            parse_optional_category(rest).map(|category_type| Browser::Tree { category_type })
        }
        "categories" => {
            parse_optional_category(rest).map(|category_type| Browser::Categories { category_type })
        }
        "items-at-path" => {
            let [path] = <[String; 1]>::try_from(parse_pos_only(rest, 1)?).ok()?;
            Some(Browser::ItemsAtPath { path })
        }
        "item" => {
            let [target] = <[String; 1]>::try_from(parse_pos_only(rest, 1)?).ok()?;
            Some(Browser::Item { target })
        }
        "items" => parse_items(rest),
        "search" => parse_search(rest),
        "load" => parse_load(rest),
        "load-main" => {
            let [target] = <[String; 1]>::try_from(parse_pos_only(rest, 1)?).ok()?;
            Some(Browser::LoadMain { target })
        }
        "load-drum-kit" => parse_load_drum_kit(rest),
        "rescan" if rest.is_empty() => Some(Browser::Rescan),
        _ => None,
    }
}

fn validate_item_type(item_type: &str) -> Result<&str, Stop> {
    if !matches!(item_type, "all" | "folder" | "device" | "loadable") {
        return Err(AppError::invalid_argument(
            format!("item_type must be one of all/folder/device/loadable, got {item_type}"),
            "Use one of: all, folder, device, loadable.",
        )
        .into());
    }
    Ok(item_type)
}

fn validate_paging(limit: i64, offset: i64) -> Result<(i64, i64), Stop> {
    if limit <= 0 {
        return Err(AppError::invalid_argument(
            format!("limit must be > 0, got {limit}"),
            "Use a positive limit value.",
        )
        .into());
    }
    if offset < 0 {
        return Err(AppError::invalid_argument(
            format!("offset must be >= 0, got {offset}"),
            "Use a non-negative offset value.",
        )
        .into());
    }
    Ok((limit, offset))
}

fn insert_if_some(map: &mut Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(v) = value {
        map.insert(key.into(), json!(v));
    }
}

pub fn execute(command: &Browser, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        Browser::Tree { category_type } => execute_command(
            runtime,
            "browser tree",
            json!({ "category_type": category_type }),
            || {
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "get_browser_tree",
                    json!({ "category_type": category_type }),
                )?)
            },
        ),
        Browser::Categories { category_type } => execute_command(
            runtime,
            "browser categories",
            json!({ "category_type": category_type }),
            || {
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "get_browser_categories",
                    json!({ "category_type": category_type }),
                )?)
            },
        ),
        Browser::ItemsAtPath { path } => execute_command(
            runtime,
            "browser items-at-path",
            json!({ "path": path }),
            || {
                let mut client = runtime.client()?;
                let valid_path =
                    require_non_empty_string("path", path, "Pass a non-empty browser path.")?;
                executed(call(
                    &mut client,
                    "get_browser_items_at_path",
                    json!({ "path": valid_path }),
                )?)
            },
        ),
        Browser::Item { target } => {
            execute_command(runtime, "browser item", json!({ "target": target }), || {
                let mut client = runtime.client()?;
                let (valid_uri, valid_path) = resolve_uri_or_path_target(target)?;
                let mut wire = Map::new();
                insert_if_some(&mut wire, "uri", valid_uri);
                insert_if_some(&mut wire, "path", valid_path);
                executed(call(&mut client, "get_browser_item", Value::Object(wire))?)
            })
        }
        Browser::Items {
            path,
            item_type,
            limit,
            offset,
        } => execute_command(
            runtime,
            "browser items",
            json!({ "path": path, "item_type": item_type, "limit": limit, "offset": offset }),
            || {
                let mut client = runtime.client()?;
                let valid_path =
                    require_non_empty_string("path", path, "Pass a non-empty browser path.")?;
                let valid_item_type = validate_item_type(item_type)?;
                let (valid_limit, valid_offset) = validate_paging(*limit, *offset)?;
                executed(call(
                    &mut client,
                    "get_browser_items",
                    json!({
                        "path": valid_path,
                        "item_type": valid_item_type,
                        "limit": valid_limit,
                        "offset": valid_offset,
                    }),
                )?)
            },
        ),
        Browser::Search {
            query,
            path,
            item_type,
            limit,
            offset,
            exact,
            case_sensitive,
        } => execute_command(
            runtime,
            "browser search",
            json!({
                "query": query,
                "path": path,
                "item_type": item_type,
                "limit": limit,
                "offset": offset,
                "exact": exact,
                "case_sensitive": case_sensitive,
            }),
            || {
                let mut client = runtime.client()?;
                let valid_query =
                    require_non_empty_string("query", query, "Pass a non-empty query.")?;
                let valid_path = match path {
                    Some(p) => Some(require_non_empty_string(
                        "path",
                        p,
                        "Pass a non-empty browser path.",
                    )?),
                    None => None,
                };
                let valid_item_type = validate_item_type(item_type)?;
                let (valid_limit, valid_offset) = validate_paging(*limit, *offset)?;
                let mut wire = Map::new();
                wire.insert("query".into(), json!(valid_query));
                wire.insert("item_type".into(), json!(valid_item_type));
                wire.insert("limit".into(), json!(valid_limit));
                wire.insert("offset".into(), json!(valid_offset));
                wire.insert("exact".into(), json!(exact));
                wire.insert("case_sensitive".into(), json!(case_sensitive));
                insert_if_some(&mut wire, "path", valid_path);
                executed(call(
                    &mut client,
                    "search_browser_items",
                    Value::Object(wire),
                )?)
            },
        ),
        Browser::Load {
            track,
            target,
            target_track_mode,
            clip_slot,
            notes_mode,
            preserve_track_name,
            import_length,
            import_groove,
        } => {
            let is_return = track.starts_with("return:");
            let index_text = track.strip_prefix("return:").unwrap_or(track);
            let index = match pystr::parse_int(index_text) {
                IntParse::Value(n) => Some(n),
                IntParse::Invalid => None,
                IntParse::Unsupported => return None,
            };
            let args_track = match index {
                Some(n) if !is_return => json!(n),
                _ => json!(track),
            };
            execute_command(
                runtime,
                "browser load",
                json!({
                    "track": args_track,
                    "target": target,
                    "target_track_mode": target_track_mode,
                    "clip_slot": clip_slot,
                    "notes_mode": notes_mode,
                    "preserve_track_name": preserve_track_name,
                    "import_length": import_length,
                    "import_groove": import_groove,
                }),
                || {
                    let mut client = runtime.client()?;
                    let Some(idx) = index else {
                        return Err(AppError::invalid_argument(
                            format!("Invalid track selector: {track}"),
                            "Use a track index or return:<index> from 'ableton-cli return-tracks list'.",
                        )
                        .into());
                    };
                    let valid_track =
                        require_non_negative("track", idx, "Use a non-negative track index.")?;
                    if !target_track_mode.is_ascii() {
                        return Err(Stop::Fallback);
                    }
                    if is_return
                        && (target_track_mode.eq_ignore_ascii_case("new")
                            || clip_slot.is_some()
                            || notes_mode.is_some())
                    {
                        return Err(AppError::invalid_argument(
                            "Return tracks do not support new-track or clip loading options",
                            "Load an effect onto an existing return track.",
                        )
                        .into());
                    }
                    let valid_mode = require_non_empty_string(
                        "target_track_mode",
                        target_track_mode,
                        "Use one of: auto, existing, new.",
                    )?
                    .to_ascii_lowercase();
                    if !matches!(valid_mode.as_str(), "auto" | "existing" | "new") {
                        return Err(AppError::invalid_argument(
                            format!(
                                "target_track_mode must be one of auto/existing/new, got {target_track_mode}"
                            ),
                            "Use --target-track-mode auto, existing, or new.",
                        )
                        .into());
                    }
                    let valid_clip_slot = match clip_slot {
                        Some(cs) => Some(require_non_negative(
                            "clip_slot",
                            *cs,
                            "Use a non-negative clip slot index.",
                        )?),
                        None => None,
                    };
                    let valid_notes_mode = match notes_mode {
                        Some(nm) => {
                            if !nm.is_ascii() {
                                return Err(Stop::Fallback);
                            }
                            let parsed_nm = require_non_empty_string(
                                "notes_mode",
                                nm,
                                "Use --notes-mode replace or append.",
                            )?
                            .to_ascii_lowercase();
                            if !matches!(parsed_nm.as_str(), "replace" | "append") {
                                return Err(AppError::invalid_argument(
                                    format!("notes_mode must be one of replace/append, got {nm}"),
                                    "Use --notes-mode replace or append.",
                                )
                                .into());
                            }
                            Some(parsed_nm)
                        }
                        None => None,
                    };
                    if valid_notes_mode.is_none() && (*import_length || *import_groove) {
                        return Err(AppError::invalid_argument(
                            "--import-length/--import-groove require --notes-mode",
                            "Use --notes-mode replace or append when importing clip length/groove.",
                        )
                        .into());
                    }
                    let (valid_uri, valid_path) = resolve_uri_or_path_target(target)?;
                    let mut wire = Map::new();
                    wire.insert("target_track_mode".into(), json!(valid_mode));
                    wire.insert("preserve_track_name".into(), json!(preserve_track_name));
                    wire.insert(
                        if is_return { "return_track" } else { "track" }.into(),
                        json!(valid_track),
                    );
                    insert_if_some(&mut wire, "uri", valid_uri);
                    insert_if_some(&mut wire, "path", valid_path);
                    if let Some(cs) = valid_clip_slot {
                        wire.insert("clip_slot".into(), json!(cs));
                    }
                    insert_if_some(&mut wire, "notes_mode", valid_notes_mode);
                    wire.insert("import_length".into(), json!(import_length));
                    wire.insert("import_groove".into(), json!(import_groove));
                    executed(call(
                        &mut client,
                        "load_instrument_or_effect",
                        Value::Object(wire),
                    )?)
                },
            )
        }
        Browser::LoadMain { target } => execute_command(
            runtime,
            "browser load-main",
            json!({ "target": target }),
            || {
                let mut client = runtime.client()?;
                let (valid_uri, valid_path) = resolve_uri_or_path_target(target)?;
                let mut wire = Map::new();
                wire.insert("target_track_mode".into(), json!("auto"));
                wire.insert("preserve_track_name".into(), json!(false));
                wire.insert("track".into(), json!(-1));
                insert_if_some(&mut wire, "uri", valid_uri);
                insert_if_some(&mut wire, "path", valid_path);
                wire.insert("main".into(), json!(true));
                executed(call(
                    &mut client,
                    "load_instrument_or_effect",
                    Value::Object(wire),
                )?)
            },
        ),
        Browser::LoadDrumKit {
            track,
            rack_uri,
            kit_uri,
            kit_path,
        } => execute_command(
            runtime,
            "browser load-drum-kit",
            json!({
                "track": track,
                "rack_uri": rack_uri,
                "kit_uri": kit_uri,
                "kit_path": kit_path,
            }),
            || {
                let mut client = runtime.client()?;
                let valid_track = require_non_negative(
                    "track",
                    *track,
                    "Use a valid track index from 'ableton-cli tracks list'.",
                )?;
                let valid_rack_uri =
                    require_non_empty_string("rack_uri", rack_uri, "Pass a non-empty rack URI.")?;
                if kit_uri.is_none() && kit_path.is_none() {
                    return Err(AppError::invalid_argument(
                        "Exactly one of --kit-uri or --kit-path must be provided",
                        "Provide --kit-uri or --kit-path.",
                    )
                    .into());
                }
                if kit_uri.is_some() && kit_path.is_some() {
                    return Err(AppError::invalid_argument(
                        "--kit-uri and --kit-path are mutually exclusive",
                        "Provide only one of --kit-uri or --kit-path.",
                    )
                    .into());
                }
                let valid_kit_uri = match kit_uri {
                    Some(u) => Some(require_non_empty_string(
                        "kit_uri",
                        u,
                        "Pass a non-empty kit URI.",
                    )?),
                    None => None,
                };
                let valid_kit_path = match kit_path {
                    Some(p) => Some(require_non_empty_string(
                        "kit_path",
                        p,
                        "Pass a non-empty drum kit path.",
                    )?),
                    None => None,
                };
                let mut wire = Map::new();
                wire.insert("track".into(), json!(valid_track));
                wire.insert("rack_uri".into(), json!(valid_rack_uri));
                insert_if_some(&mut wire, "kit_uri", valid_kit_uri);
                insert_if_some(&mut wire, "kit_path", valid_kit_path);
                executed(call(&mut client, "load_drum_kit", Value::Object(wire))?)
            },
        ),
        Browser::Rescan => execute_command(runtime, "browser rescan", json!({}), || {
            let mut client = runtime.client()?;
            executed(call(&mut client, "invalidate_browser_cache", json!({}))?)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_all_ten_browser_commands() {
        assert!(matches!(
            parse(&words("tree")),
            Some(Browser::Tree { category_type }) if category_type == "all"
        ));
        assert!(matches!(
            parse(&words("search drift --path drums --item-type=loadable --exact --case-sensitive --limit 10 --offset 5")),
            Some(Browser::Search {
                query,
                path: Some(p),
                item_type,
                limit: 10,
                offset: 5,
                exact: true,
                case_sensitive: true,
            }) if query == "drift" && p == "drums" && item_type == "loadable"
        ));
        assert!(matches!(
            parse(&words("load return:0 query:Effects#Reverb --preserve-track-name --no-import-length")),
            Some(Browser::Load {
                track,
                preserve_track_name: true,
                import_length: false,
                ..
            }) if track == "return:0"
        ));
        assert!(matches!(
            parse(&words(
                "load-drum-kit 0 query:Drums#Rack --kit-path drums/Kit"
            )),
            Some(Browser::LoadDrumKit {
                track: 0,
                kit_path: Some(_),
                kit_uri: None,
                ..
            })
        ));
        assert!(matches!(parse(&words("rescan")), Some(Browser::Rescan)));
        for line in [
            "",
            "rescan extra",
            "tree a b",
            "load 0 target --import-length --no-import-length",
            "load-drum-kit -1 query:Rack --kit-path a",
            "search",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
