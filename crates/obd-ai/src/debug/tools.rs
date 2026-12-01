//! The debug sessions for the AI (Claude Desktop): three read-only
//! questions, answered only when the owner allowed it (Settings → Debug
//! mode, with the AI access on).
//!
//! - `list_debug_sessions`: which sessions exist (date, size, version).
//! - `get_debug_summary`: numbers and first clues of one session.
//! - `get_debug_events`: the events themselves, filtered (category, text,
//!   time) and in pages, so a long session does not flood the AI.
//!
//! The sessions are read from the debug folder beside the AI folder, with
//! the privacy filter run again with the switch as it is now.

use std::path::Path;

use serde_json::{Value, json};

use super::{Cat, Event, read};
use crate::privacy::Privacy;
use crate::tools::{BadArgs, ToolError};
use crate::{Config, Error};

/// Events of one answer when the AI does not say.
pub const DEFAULT_EVENTS: usize = 500;
/// Most events in one answer.
pub const MAX_EVENTS: usize = 3000;

/// Names of the tools, for the server.
pub const TOOLS: &[&str] = &[
    "list_debug_sessions",
    "get_debug_summary",
    "get_debug_events",
];

/// Runs one debug tool for the AI. `root`: the debug folder.
pub fn call(root: &Path, cfg: &Config, tool: &str, args: &Value) -> Result<Value, ToolError> {
    if !cfg.enabled {
        return Err(ToolError::Disabled);
    }
    if !cfg.debug_sessions {
        return Err(ToolError::Bad(BadArgs(
            "O dono não liberou as sessões de depuração para a IA (OBD2 Scanner → Configurações → Modo depuração). \
             The owner did not share the debug sessions."
                .into(),
        )));
    }
    match tool {
        "list_debug_sessions" => Ok(list(root, cfg.privacy)),
        "get_debug_summary" => {
            let id = id(args)?;
            read::summary(root, id, cfg.privacy).map_err(store)
        }
        "get_debug_events" => events(root, cfg.privacy, args),
        _ => Err(ToolError::Bad(BadArgs(format!("unknown tool {tool}")))),
    }
}

fn store(e: Error) -> ToolError {
    match e {
        Error::NotFound => ToolError::Bad(BadArgs(
            "No debug session with this id. Use list_debug_sessions.".into(),
        )),
        e => ToolError::Store(e),
    }
}

pub(crate) fn id(args: &Value) -> Result<&str, ToolError> {
    args.get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Bad(BadArgs("missing argument: id".into())))
}

fn list(root: &Path, privacy: Privacy) -> Value {
    let sessions: Vec<Value> = read::list(root)
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "started_at": super::iso_ms(s.started_at_unix_ms),
                "bytes": s.bytes,
                "app_version": s.app_version,
            })
        })
        .collect();
    json!({
        "privacy": privacy,
        "note": "One session per start of the program with debug mode on. Start with get_debug_summary, then get_debug_events (filter by category or text). [oculto], ** and [usuário] are parts hidden by the owner's privacy switch.",
        "sessions_newest_first": sessions,
    })
}

fn events(root: &Path, privacy: Privacy, args: &Value) -> Result<Value, ToolError> {
    let id = id(args)?;
    let (_, all) = read::filtered(root, id, privacy).map_err(store)?;
    select_events(id, all, args)
}

pub(crate) fn select_events(
    id: &str,
    all: impl IntoIterator<Item = Event>,
    args: &Value,
) -> Result<Value, ToolError> {
    let bad = |m: &str| ToolError::Bad(BadArgs(m.into()));
    let cats: Option<Vec<Cat>> = match args.get("categories") {
        None | Some(Value::Null) => None,
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| {
            bad("categories: a list of elm, link, error, ui, config, system, perf")
        })?),
    };
    let contains = match args.get("contains") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() => Some(s.to_lowercase()),
        Some(_) => return Err(bad("contains: a non-empty text")),
    };
    let num = |k: &str| -> Result<Option<u64>, ToolError> {
        match args.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_u64()
                .map(Some)
                .ok_or_else(|| bad(&format!("{k}: a whole number ≥ 0"))),
        }
    };
    let from_ms = num("from_ms")?;
    let to_ms = num("to_ms")?;
    let offset = num("offset")?.unwrap_or(0) as usize;
    let limit = match num("limit")? {
        None => DEFAULT_EVENTS,
        Some(n) if (1..=MAX_EVENTS as u64).contains(&n) => n as usize,
        Some(_) => return Err(bad(&format!("limit: 1 to {MAX_EVENTS}"))),
    };
    let mut matched = 0usize;
    let mut out = Vec::new();
    for e in all {
        if cats.as_ref().is_some_and(|c| !c.contains(&e.cat))
            || from_ms.is_some_and(|f| e.ms < f)
            || to_ms.is_some_and(|t| e.ms > t)
        {
            continue;
        }
        if let Some(c) = &contains {
            let data = e.data.as_ref().map(Value::to_string).unwrap_or_default();
            if !e.text.to_lowercase().contains(c) && !data.to_lowercase().contains(c) {
                continue;
            }
        }
        if matched >= offset && out.len() < limit {
            out.push(serde_json::to_value(&e).unwrap_or(Value::Null));
        }
        matched += 1;
    }
    let next = (offset + out.len() < matched).then_some(offset + out.len());
    Ok(json!({
        "session": id,
        "matched": matched,
        "offset": offset,
        "returned": out.len(),
        "next_offset": next,
        "events": out,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debug::read::tests::{VIN, sample};

    fn cfg(debug_sessions: bool) -> Config {
        Config {
            enabled: true,
            debug_sessions,
            ..Config::default()
        }
    }

    #[test]
    fn only_when_allowed() {
        let (root, _) = sample("tools-off");
        assert!(matches!(
            call(&root, &Config::default(), "list_debug_sessions", &json!({})),
            Err(ToolError::Disabled)
        ));
        assert!(matches!(
            call(&root, &cfg(false), "list_debug_sessions", &json!({})),
            Err(ToolError::Bad(_))
        ));
        let l = call(&root, &cfg(true), "list_debug_sessions", &json!({})).unwrap();
        assert_eq!(l["sessions_newest_first"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn events_filtered_paged_and_private() {
        let (root, id) = sample("tools-events");
        let c = cfg(true);
        let all = call(&root, &c, "get_debug_events", &json!({"id": id})).unwrap();
        let text = all.to_string();
        assert!(!text.contains("Samuel"));
        let spelled: String =
            VIN.bytes().map(|b| format!("{b:02X}")).collect::<Vec<_>>()[3..10].join(" ");
        assert!(!text.contains(&spelled));

        let errors = call(
            &root,
            &c,
            "get_debug_events",
            &json!({"id": id, "categories": ["error"]}),
        )
        .unwrap();
        assert_eq!(errors["matched"], 2);
        let page = call(
            &root,
            &c,
            "get_debug_events",
            &json!({"id": id, "limit": 2}),
        )
        .unwrap();
        assert_eq!(page["returned"], 2);
        assert_eq!(page["next_offset"], 2);
        let found = call(
            &root,
            &c,
            "get_debug_events",
            &json!({"id": id, "contains": "no data"}),
        )
        .unwrap();
        assert_eq!(found["matched"], 1);

        let s = call(&root, &c, "get_debug_summary", &json!({"id": id})).unwrap();
        assert_eq!(s["adapter"]["commands"], 3);
    }

    #[test]
    fn bad_questions_are_refused() {
        let (root, id) = sample("tools-bad");
        let c = cfg(true);
        for args in [
            json!({}),
            json!({"id": "../ia"}),
            json!({"id": "2020-01-01_00-00-00"}),
        ] {
            assert!(
                call(&root, &c, "get_debug_summary", &args).is_err(),
                "{args}"
            );
        }
        for args in [
            json!({"id": id, "limit": 0}),
            json!({"id": id, "limit": MAX_EVENTS + 1}),
            json!({"id": id, "categories": ["nope"]}),
            json!({"id": id, "from_ms": -1}),
            json!({"id": id, "contains": 5}),
        ] {
            assert!(
                call(&root, &c, "get_debug_events", &args).is_err(),
                "{args}"
            );
        }
    }
}
