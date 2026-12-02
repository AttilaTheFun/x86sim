//! x86sim-mcp: test setup tools. sim_env (a device's test environment in one call: cli/libexec/simenv.py, which runs
//! the ui / locale / timezone / status_bar / location / privacy / keychain commands), screen_compare (core compare.rs),
//! sim_saved (saved device states: cli/libexec/saved.py).
//! Kept apart from mcp.rs's own tools so the two merge easily; mcp.rs adds `tools()` to its list and asks `call()`.
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use x86sim_core::{aot::repo_root, compare, instance};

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
        json!({"name": "screen_compare", "description": "Compare the device's screen (upright, full size) or a PNG (image) against a baseline PNG: a pixel is changed when R, G or B differs by more than tolerance (0-255, default 8); pass when the changed pixels are at most threshold (\"0.1%\" of the pixels compared, the default, or a pixel count such as \"200\"). masks: rectangles [x, y, w, h] in the baseline's pixels left out; mask_elements: elements of the screen now (@ref, id:..., text, e.g. a timestamp label) left out; the status bar's clock is best fixed with sim_env status_bar.time. diff: a PNG path for the baseline in grey with changes red and masks blue. record_missing: when the baseline does not exist yet, save this screen as it and pass. Answers pass, changed / compared pixels, the box around the changes; sizes that differ fail with the reason.",
               "inputSchema": {"type": "object", "properties": {
                   "phone": phone,
                   "baseline": {"type": "string", "description": "absolute path of the baseline PNG"},
                   "image": {"type": "string", "description": "compare this PNG instead of the screen"},
                   "tolerance": {"type": "integer", "minimum": 0, "maximum": 255},
                   "threshold": {"type": ["string", "number"]},
                   "masks": {"type": "array", "items": {"type": "array", "items": {"type": "integer"}, "minItems": 4, "maxItems": 4}},
                   "mask_elements": {"type": "array", "items": {"type": "string"}},
                   "diff": {"type": "string"},
                   "record_missing": {"type": "boolean"}}, "required": ["baseline"]}}),
        json!({"name": "sim_saved", "description": "Saved device states (reflink copies in var/saved: no extra disk until they change, on btrfs / XFS). save: keep the state of phone (off: sim_stop it first) under name, its apps, data and settings (replace=true saves over one of that name). list: the saved states (model, OS, from which device, when, size). delete: remove name. restore: make a new device new_phone from name (its own paths and UDID); replace=true deletes an existing new_phone (off) first, putting it back to the saved state. A pool made from one: `x86sim pool up N --from NAME`; tests on a fresh device from one: `x86sim test --from-saved NAME`.",
               "inputSchema": {"type": "object", "properties": {
                   "action": {"type": "string", "enum": ["save", "list", "delete", "restore"]},
                   "phone": phone,
                   "name": {"type": "string", "description": "the saved state's name"},
                   "new_phone": {"type": "string", "description": "restore: the new device's name"},
                   "replace": {"type": "boolean"}}, "required": ["action"]}}),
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

fn screen_compare(inst: Option<&instance::Instance>, a: &Value) -> anyhow::Result<Value> {
    let path = |k: &str| -> anyhow::Result<Option<std::path::PathBuf>> {
        match a[k].as_str().filter(|s| !s.is_empty()) {
            None => Ok(None),
            Some(s) => {
                let p = std::path::PathBuf::from(s);
                anyhow::ensure!(p.is_absolute(), "{k}: an absolute path on this machine");
                Ok(Some(p))
            }
        }
    };
    let mut o = compare::Opts { baseline: path("baseline")?.ok_or_else(|| anyhow::anyhow!("baseline: the baseline PNG's path"))?, image: path("image")?, diff: path("diff")?, record_missing: a["record_missing"].as_bool().unwrap_or(false), ..Default::default() };
    if let Some(t) = a["tolerance"].as_u64() {
        anyhow::ensure!(t <= 255, "tolerance {t}: 0 .. 255");
        o.tolerance = t as u8;
    }
    match &a["threshold"] {
        Value::String(s) => o.threshold = compare::Threshold::parse(s)?,
        Value::Number(n) => o.threshold = compare::Threshold::Pixels(n.as_u64().ok_or_else(|| anyhow::anyhow!("threshold {n}: a pixel count or \"0.1%\""))?),
        _ => {}
    }
    for m in a["masks"].as_array().into_iter().flatten() {
        let v: Vec<u32> = m.as_array().map(|r| r.iter().filter_map(|x| x.as_u64().map(|x| x as u32)).collect()).unwrap_or_default();
        anyhow::ensure!(v.len() == 4, "masks: [x, y, w, h] each, in the baseline's pixels");
        o.masks.push([v[0], v[1], v[2], v[3]]);
    }
    o.mask_elements = a["mask_elements"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let r = compare::compare(inst, &o)?;
    let mut v = serde_json::to_value(&r)?;
    v["text"] = json!(r.text());
    if let Some(i) = inst {
        v["phone"] = json!(i.name);
    }
    Ok(v)
}

fn saved(a: &Value, phone: &dyn Fn() -> anyhow::Result<instance::Instance>) -> anyhow::Result<Value> {
    let s = |k: &str| a[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let name = || s("name").filter(|n| !n.starts_with('-')).ok_or_else(|| anyhow::anyhow!("name: the saved state's name"));
    let replace = a["replace"].as_bool() == Some(true);
    let mut args: Vec<String> = match a["action"].as_str().unwrap_or("") {
        "list" => vec!["list".into(), "--json".into()],
        "delete" => vec!["delete".into(), name()?],
        // the device named, never a default one
        "save" => {
            anyhow::ensure!(s("phone").is_some(), "save needs phone: the device to save (off)");
            vec!["save".into(), phone()?.dir.display().to_string(), name()?]
        }
        "restore" => vec!["restore".into(), name()?, s("new_phone").filter(|n| !n.starts_with('-')).ok_or_else(|| anyhow::anyhow!("new_phone: the new device's name"))?],
        o => anyhow::bail!("action {o:?}: save, list, delete or restore"),
    };
    if replace && matches!(args[0].as_str(), "save" | "restore") {
        args.push("--replace".into());
    }
    let child = Command::new("python3").arg(repo_root().join("cli/libexec/saved.py")).args(&args).current_dir(repo_root()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let out = crate::mcp_simctl::wait_bounded(child, std::time::Duration::from_secs(900))?;
    let (so, se) = (String::from_utf8_lossy(&out.stdout).trim().to_string(), String::from_utf8_lossy(&out.stderr).trim().to_string());
    anyhow::ensure!(out.status.success(), "{}", if se.is_empty() { so } else { se });
    Ok(match args[0].as_str() {
        "list" => json!({"saved": serde_json::from_str::<Value>(&so).unwrap_or(json!([]))}),
        "restore" => json!({"device": so.lines().next(), "name": a["new_phone"], "from": a["name"], "log": se}),
        _ => json!({"done": args[0], "name": a["name"], "log": so}),
    })
}

/// Some(result) for the tools of this module, None for others
pub fn call(name: &str, a: &Value, phone: &dyn Fn() -> anyhow::Result<instance::Instance>) -> Option<anyhow::Result<Value>> {
    match name {
        "sim_env" => Some(phone().and_then(|i| sim_env(&i, a))),
        "sim_saved" => Some(saved(a, phone)),
        "screen_compare" => {
            let needs = a["image"].as_str().is_none_or(str::is_empty) || a["mask_elements"].as_array().is_some_and(|m| !m.is_empty());
            Some(if needs { phone().and_then(|i| screen_compare(Some(&i), a)) } else { screen_compare(None, a) })
        }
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
