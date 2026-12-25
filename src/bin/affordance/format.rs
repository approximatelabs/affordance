//! The deployment format's fields, in one table. Which fields exist at each level and which of
//! them hold a local path is stated here and nowhere else: loading a deployment (paths made
//! absolute against the file that names them), `affordance config` and `affordance run` (an
//! unknown field is an error) all read this table.
//!
//! A model binding's own fields are the runtime's (`affordance::runtime::model::from_config`
//! checks them when the binding is built); the two of them that are local paths are listed here.
use serde_json::Value as J;

/// A field: its name, and whether it holds a local path.
pub struct Field(pub &'static str, pub bool);

const fn f(name: &'static str) -> Field {
    Field(name, false)
}
const fn path(name: &'static str) -> Field {
    Field(name, true)
}

/// The top level of a deployment.
pub const TOP: &[Field] = &[
    f("app"),
    f("instances"),
    f("model"),
    f("models"),
    f("machines"),
    path("dir"),
    f("workers"),
    f("input_batch"),
    f("long_input_ms"),
    f("syncfs"),
    f("fsync"),
    f("model_threads"),
    f("exec_threads"),
    f("model_inflight"),
    f("restore_concurrency"),
    f("spill_bytes"),
    f("persistence"),
    f("compact"),
    f("max_trace_bytes"),
    f("replay"),
    f("call_timeout_s"),
    f("max_wall_s"),
    f("keep_running"),
    f("serve"),
    f("env"),
    f("secrets"),
    path("library"),
];

/// One instance (an entry of `instances`; `count` makes copies of it).
pub const INSTANCE: &[Field] = &[
    f("id"),
    f("props"),
    f("env"),
    f("max_new"),
    f("max_turns"),
    f("machines"),
    f("capabilities"),
    f("inspect"),
    f("inspectable"),
    f("max_prompt"),
    f("rank"),
    f("seed"),
    f("count"),
    path("app"),
    f("entry"),
    f("model"),
    f("dedicated_worker"),
    f("persistence"),
    f("compact"),
];

/// `compact` compaction thresholds.
pub const COMPACT: &[Field] = &[f("every_inputs"), f("max_journal_bytes")];

/// The paths in `app` and in a model binding.
pub const APP_PATHS: &[&str] = &["view", "tokenizer"];
pub const MODEL_PATHS: &[&str] = &["tokenizer", "key_file"];

/// `serve`.
pub const SERVE: &[Field] = &[f("listen"), f("max_body_bytes"), f("timeout_s")];

const LOCAL: &[Field] = &[f("kind"), path("home"), f("per_instance"), f("timeout_s"), f("count")];
const SSH: &[Field] = &[
    f("kind"),
    f("target"),
    path("key"),
    path("control_dir"),
    path("known_hosts"),
    f("timeout_s"),
    f("count"),
];
const DOCKER: &[Field] = &[f("kind"), f("image"), f("name"), f("timeout_s"), f("count")];
const BWRAP: &[Field] = &[
    f("kind"),
    path("home"),
    f("per_instance"),
    f("network"),
    f("read"),
    f("timeout_s"),
    f("count"),
];
const COMMAND: &[Field] = &[
    f("kind"),
    f("argv"),
    f("max_reply_bytes"),
    f("persistent"),
    f("events_target"),
];

/// A machine of `kind`. An `http` machine's fields are its own type's (`HttpConfig`); an unknown
/// kind has none.
pub fn machine(kind: &str) -> Option<&'static [Field]> {
    Some(match kind {
        "local" => LOCAL,
        "ssh" => SSH,
        "docker" => DOCKER,
        "bwrap" => BWRAP,
        "command" => COMMAND,
        _ => return None,
    })
}

/// The longest time limit a deployment may state, in seconds (about 30 years). A clock cannot hold
/// the end of a much longer one.
const LONGEST_S: u64 = 1_000_000_000;
/// The most render workers. Each is a thread, and one for each processor is as many as can run.
const MOST_WORKERS: u64 = 1024;
/// The most instances, and the most machines, with their copies.
const MOST_COPIES: u64 = 1_000_000;
/// The most inputs an agent takes at once.
const MOST_BATCH: u64 = 64;

/// `value` is absent, or a whole number from `least` to `most`. Gives the number. The error does not
/// repeat what was given, which may be a secret in the wrong place.
fn whole(value: &J, least: u64, most: u64, what: &str) -> Result<Option<u64>, String> {
    match value.as_u64().filter(|n| (least..=most).contains(n)) {
        None if !value.is_null() => Err(format!("{what} must be a whole number from {least} to {most}")),
        number => Ok(number),
    }
}

/// `value` as a `T`. The error says what was expected, and not what was given instead.
pub fn typed<T: serde::de::DeserializeOwned>(value: J, what: &str) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| {
        let error = e.to_string();
        match error.rsplit_once(", expected ") {
            Some((given, expected)) if !given.starts_with("unknown field") => {
                format!("{what}: a value has the wrong type or range: expected {expected}")
            }
            _ => format!("{what}: {error}"),
        }
    })
}

/// Adds the copies that an entry stands for to the `total` of its section.
fn add_copies(total: &mut u64, entry: &J, what: &str, section: &str) -> Result<(), String> {
    *total += whole(&entry["count"], 0, MOST_COPIES, &format!("{what}: count"))?.unwrap_or(1);
    if *total > MOST_COPIES {
        return Err(format!(
            "{section}: with their copies (`count`), a deployment has at most {MOST_COPIES}"
        ));
    }
    Ok(())
}

/// `value` is absent, or a time limit in seconds.
fn seconds(value: &J, what: &str) -> Result<(), String> {
    whole(value, 1, LONGEST_S, &format!("{what} (seconds)")).map(drop)
}

/// The numbers that start threads, make copies or end a wait are ones a run can work with.
fn check_numbers(config: &J) -> Result<(), String> {
    whole(&config["workers"], 1, MOST_WORKERS, "workers")?;
    whole(&config["input_batch"], 1, MOST_BATCH, "input_batch")?;
    for key in [
        "long_input_ms",
        "model_threads",
        "exec_threads",
        "model_inflight",
        "restore_concurrency",
        "spill_bytes",
        "max_trace_bytes",
    ] {
        whole(&config[key], 0, u64::MAX, key)?;
    }
    seconds(&config["call_timeout_s"], "call_timeout_s")?;
    let wall = &config["max_wall_s"];
    if !wall.is_null() && !wall.as_f64().is_some_and(|s| (0.0..=LONGEST_S as f64).contains(&s)) {
        return Err(format!("max_wall_s (seconds) must be a number from 0 to {LONGEST_S}"));
    }
    seconds(&config["serve"]["timeout_s"], "serve.timeout_s")?;
    whole(&config["serve"]["max_body_bytes"], 0, u64::MAX, "serve.max_body_bytes")?;
    let mut instances = 0;
    for (n, instance) in config["instances"].as_array().into_iter().flatten().enumerate() {
        add_copies(&mut instances, instance, &format!("instance {n}"), "instances")?;
        for key in ["max_new", "max_turns", "max_prompt", "rank", "seed"] {
            whole(&instance[key], 0, u64::MAX, &format!("instance {n}: {key}"))?;
        }
    }
    let mut machines = 0;
    for (role, spec) in config["machines"].as_object().into_iter().flatten() {
        add_copies(&mut machines, spec, &format!("machine {role}"), "machines")?;
        seconds(&spec["timeout_s"], &format!("machine {role}: timeout_s"))?;
        whole(
            &spec["max_reply_bytes"],
            1,
            u64::MAX,
            &format!("machine {role}: max_reply_bytes"),
        )?;
    }
    Ok(())
}

/// `value` is an object whose every key is one of `fields` (or of `also`).
pub fn check(value: &J, fields: &[Field], also: &[&str], what: &str) -> Result<(), String> {
    let object = value.as_object().ok_or_else(|| format!("{what} must be an object"))?;
    match object
        .keys()
        .find(|key| !fields.iter().any(|field| field.0 == key.as_str()) && !also.contains(&key.as_str()))
    {
        Some(key) => Err(format!("{what}: unknown field `{key}`")),
        None => Ok(()),
    }
}

/// Every level of a deployment names only fields that exist, and its limits and counts are in
/// range. Run by `config` and by `run`.
pub fn validate(config: &J) -> Result<(), String> {
    check(config, TOP, &[], "deployment")?;
    if !config["compact"].is_null() {
        check(&config["compact"], COMPACT, &[], "compact")?;
    }
    match &config["instances"] {
        J::Null => {}
        J::Array(list) => {
            for (n, instance) in list.iter().enumerate() {
                check(instance, INSTANCE, &[], &format!("instance {n}"))?;
                if !instance["compact"].is_null() {
                    check(&instance["compact"], COMPACT, &[], &format!("instance {n}.compact"))?;
                }
            }
        }
        _ => return Err("instances must be a list of instances".into()),
    }
    for (role, spec) in config["machines"].as_object().into_iter().flatten() {
        let kind = spec["kind"].as_str().unwrap_or("");
        if let Some(fields) = machine(kind) {
            check(spec, fields, &[], &format!("machine {role}"))?;
        } else if kind != "http" {
            return Err(format!(
                "machine {role}: kind must be local, ssh, docker, bwrap, command or http"
            ));
        }
    }
    if !config["serve"].is_null() {
        check(&config["serve"], SERVE, &[], "serve")?;
    }
    check_numbers(config)
}

/// The values of `object`'s path fields, for making them absolute.
pub fn paths<'a>(object: &'a mut serde_json::Map<String, J>, fields: &[Field]) -> Vec<&'a mut J> {
    object
        .iter_mut()
        .filter(|(key, _)| fields.iter().any(|field| field.1 && field.0 == key.as_str()))
        .map(|(_, value)| value)
        .collect()
}
