//! x86sim-mcp: test setup tools. sim_env (a device's test environment in one call: cli/libexec/simenv.py, which runs
//! the ui / locale / timezone / status_bar / location / privacy / keychain commands).
//! Kept apart from mcp.rs's own tools so the two merge easily; mcp.rs adds `tools()` to its list and asks `call()`.
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use x86sim_core::{aot::repo_root, instance};

pub fn tools(phone: &Value) -> Vec<Value> {
    let onoff = json!({"type": "boolean"});
    vec![
        json!({"name": "sim_env", "description": "Set a device's test environment in one call, so a run starts from a known setup: appearance, content_size (Dynamic Type), increase_contrast / reduce_motion / reduce_transparency, languages + locale, timezone, status_bar overrides (or \"clear\"), location ([lat, lon], \"clear\" or {\"scenario\": NAME}), privacy grants ([{action: grant|revoke|reset, service, bundle_id}]), keychain_reset. Only what is given changes; each runs the same command as sim_ui / sim_locale / sim_timezone / sim_status_bar / sim_location / sim_privacy / sim_keychain_reset. A device that is off takes ui / locale / timezone / keychain for its next boot; status bar, location and privacy need it running. timezone applies at the next boot and languages at each app's next start: restart=true restarts a running device when one of those changed. The clock cannot be set (nor with Apple's simctl): status_bar.time only changes what the bar shows. dry_run: the commands it would run. Answers each setting's result; ok=false when one failed (the others still ran).",
               "inputSchema": {"type": "object", "properties": {
                   "phone": phone,
                   "appearance": {"type": "string", "enum": ["light", "dark"]},
                   "content_size": {"type": "string"},
                   "increase_contrast": onoff, "reduce_motion": onoff, "reduce_transparency": onoff,
                   "languages": {"type": "array", "items": {"type": "string"}},
                   "locale": {"type": "string"},
                   "timezone": {"type": "string"},
                   "status_bar": {"description": "fields as sim_status_bar (time, dataNetwork, wifiMode, wifiBars, cellularMode, cellularBars, operatorName, batteryState, batteryLevel), or \"clear\""},
                   "location": {"description": "[lat, lon], \"clear\", or {\"scenario\": \"City Run\"}"},
                   "privacy": {"type": "array", "items": {"type": "object", "properties": {"action": {"type": "string", "enum": ["grant", "revoke", "reset"]}, "service": {"type": "string"}, "bundle_id": {"type": "string"}}, "required": ["action", "service"]}},
                   "keychain_reset": {"type": "boolean"},
                   "restart": {"type": "boolean"},
                   "dry_run": {"type": "boolean"}}}}),
    ]
}

/// sim_env's settings as simenv.py's --file (JSON); only the keys it knows
fn env_spec(a: &Value) -> Value {
    let mut spec = serde_json::Map::new();
    for k in ["appearance", "content_size", "increase_contrast", "reduce_motion", "reduce_transparency", "languages", "locale", "timezone", "status_bar", "location", "privacy", "keychain_reset"] {
        if !a[k].is_null() {
            spec.insert(k.into(), a[k].clone());
        }
    }
    Value::Object(spec)
}

fn sim_env(inst: &instance::Instance, a: &Value) -> anyhow::Result<Value> {
    let spec = env_spec(a);
    anyhow::ensure!(spec.as_object().is_some_and(|m| !m.is_empty()), "nothing to set: give at least one setting");
    // the settings go through a file (never through argv: a value starting with '-' stays a value)
    let dir = std::env::temp_dir().join(format!("x86sim-env-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    std::fs::create_dir_all(&dir)?;
    let f = dir.join("env.json");
    std::fs::write(&f, serde_json::to_vec(&spec)?)?;
    let mut args = vec!["env".to_string(), inst.dir.display().to_string(), "--file".into(), f.display().to_string(), "--json".into()];
    if a["restart"].as_bool() == Some(true) {
        args.push("--restart".into());
    }
    if a["dry_run"].as_bool() == Some(true) {
        args.push("--dry-run".into());
    }
    let child = Command::new(repo_root().join("cli/x86sim")).args(&args).current_dir(repo_root()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let out = child.map_err(anyhow::Error::from).and_then(|c| crate::mcp_simctl::wait_bounded(c, std::time::Duration::from_secs(if a["restart"].as_bool() == Some(true) { 900 } else { 600 })));
    let _ = std::fs::remove_dir_all(&dir);
    let out = out?;
    let text = String::from_utf8_lossy(&out.stdout);
    match serde_json::from_str::<Value>(&text) {
        // exit 1 (a setting failed) still answers the JSON: ok=false and which one
        Ok(v) => Ok(v),
        Err(_) => anyhow::bail!("{}", String::from_utf8_lossy(&out.stderr).trim()),
    }
}

/// Some(result) for the tools of this module, None for others
pub fn call(name: &str, a: &Value, phone: &dyn Fn() -> anyhow::Result<instance::Instance>) -> Option<anyhow::Result<Value>> {
    match name {
        "sim_env" => Some(phone().and_then(|i| sim_env(&i, a))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_keeps_known_keys() {
        let s = env_spec(&json!({"phone": "x", "appearance": "dark", "status_bar": {"time": "9:41"}, "restart": true, "bogus": 1}));
        assert_eq!(s, json!({"appearance": "dark", "status_bar": {"time": "9:41"}}));
    }
}
