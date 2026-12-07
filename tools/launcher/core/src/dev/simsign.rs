//! Simulator builds signed as Xcode 27 signs them: ad hoc, each app and extension with Xcode's "simulated"
//! entitlements: the project's entitlements file with $(AppIdentifierPrefix) / $(TeamIdentifierPrefix) /
//! $(PRODUCT_BUNDLE_IDENTIFIER) filled in, and application-identifier = <team>.<bundle id> (all a project without an
//! entitlements file gets). Xcode links them into __TEXT,__entitlements; here they are in the signature, which the
//! simulator reads when that section is missing (a binary that has the section, Swift Build's, keeps it and is signed
//! without).
use anyhow::{Context, Result};
use plist::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The team prefix of a build with no DEVELOPMENT_TEAM
const NO_TEAM: &str = "SIMULATOR";

/// $(VAR) / ${VAR} of VARS filled in every string of V
fn resolve(v: &Value, vars: &[(&str, &str)]) -> Value {
    match v {
        Value::String(s) => {
            let mut s = s.clone();
            for (k, x) in vars {
                s = s.replace(&format!("$({k})"), x).replace(&format!("${{{k}}}"), x);
            }
            Value::String(s)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| resolve(x, vars)).collect()),
        Value::Dictionary(d) => Value::Dictionary(d.iter().map(|(k, x)| (k.clone(), resolve(x, vars))).collect()),
        v => v.clone(),
    }
}

/// A bundle's simulated entitlements: PROJECT's (an entitlements plist) resolved, and its application-identifier
pub fn entitlements(project: Option<&Path>, bundle_id: &str, team: Option<&str>) -> Result<plist::Dictionary> {
    let team = team.filter(|t| !t.is_empty()).unwrap_or(NO_TEAM);
    let prefix = format!("{team}.");
    let mut d = match project {
        Some(p) => plist::from_file::<_, plist::Dictionary>(p).with_context(|| format!("entitlements {}", p.display()))?,
        None => plist::Dictionary::new(),
    };
    let vars = [("AppIdentifierPrefix", prefix.as_str()), ("TeamIdentifierPrefix", prefix.as_str()), ("PRODUCT_BUNDLE_IDENTIFIER", bundle_id), ("DEVELOPMENT_TEAM", team)];
    d = resolve(&Value::Dictionary(d), &vars).into_dictionary().unwrap_or_default();
    d.insert("application-identifier".into(), format!("{prefix}{bundle_id}").into());
    Ok(d)
}

/// The app and its extensions
fn bundles(app: &Path) -> Vec<PathBuf> {
    let mut v = vec![app.to_path_buf()];
    let mut ext: Vec<PathBuf> = std::fs::read_dir(app.join("PlugIns")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "appex")).collect();
    ext.sort();
    v.extend(ext);
    v
}

/// The arm64 Mach-O at P has a __TEXT,__entitlements section
pub fn has_entitlements_section(p: &Path) -> bool {
    let Ok(b) = std::fs::read(p) else { return false };
    crate::macho::arm64_slice(&b).and_then(|(o, n)| crate::macho::Header::parse(&b[o..o + n])).is_some_and(|h| h.sections.iter().any(|s| s.segname == "__TEXT" && s.name == "__entitlements"))
}

/// Signs APP ad hoc (nested code inside out) with each bundle's simulated entitlements. PROJECT: the entitlements file
/// of the app ("") and of each extension (by executable name); TEAM: DEVELOPMENT_TEAM
pub fn sign(app: &Path, project: &HashMap<String, PathBuf>, team: Option<&str>) -> Result<()> {
    let tmp = std::env::temp_dir().join(format!("x86sim-simsign.{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let r = (|| {
        let mut ents = vec![];
        for (i, b) in bundles(app).into_iter().enumerate() {
            let info: plist::Dictionary = plist::from_file(b.join("Info.plist")).with_context(|| format!("{}/Info.plist", b.display()))?;
            let s = |k: &str| info.get(k).and_then(Value::as_string).unwrap_or_default().to_string();
            let (exe, id) = (s("CFBundleExecutable"), s("CFBundleIdentifier"));
            let bin = b.join(&exe);
            if exe.is_empty() || id.is_empty() || has_entitlements_section(&bin) {
                continue;
            }
            let key = if i == 0 { "" } else { exe.as_str() };
            let d = entitlements(project.get(key).map(PathBuf::as_path), &id, team)?;
            let f = tmp.join(format!("{i}.xcent"));
            plist::to_file_xml(&f, &d)?;
            ents.push((bin.strip_prefix(app)?.to_string_lossy().into_owned(), f));
        }
        crate::devapp::sign(app, &ents).with_context(|| format!("signing {}", app.display()))
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_entitlements() {
        // no entitlements file: application-identifier only, as Xcode 27.2
        let d = entitlements(None, "com.x.App", None).unwrap();
        assert_eq!(plist::Value::Dictionary(d), plist::Value::Dictionary([("application-identifier".to_string(), Value::from("SIMULATOR.com.x.App"))].into_iter().collect()));
        // the project's, placeholders filled with the team
        let t = std::env::temp_dir().join(format!("x86sim-simsign-test-{}.entitlements", std::process::id()));
        let mut p = plist::Dictionary::new();
        p.insert("keychain-access-groups".into(), Value::Array(vec!["$(AppIdentifierPrefix)com.x.shared".into(), "$(AppIdentifierPrefix)$(PRODUCT_BUNDLE_IDENTIFIER)".into()]));
        p.insert("com.apple.security.application-groups".into(), Value::Array(vec!["group.x".into()]));
        plist::to_file_xml(&t, &p).unwrap();
        let d = entitlements(Some(&t), "com.x.App", Some("ABCDE12345")).unwrap();
        std::fs::remove_file(&t).unwrap();
        assert_eq!(d["application-identifier"].as_string(), Some("ABCDE12345.com.x.App"));
        assert_eq!(d["keychain-access-groups"], Value::Array(vec!["ABCDE12345.com.x.shared".into(), "ABCDE12345.com.x.App".into()]));
        assert_eq!(d["com.apple.security.application-groups"], Value::Array(vec!["group.x".into()]));
    }

    /// an app with an extension, signed: each binary's signature has its own application-identifier
    #[test]
    fn signed_with_entitlements() {
        let Some(rc) = crate::dev::which("rcodesign") else { return eprintln!("skipped: no rcodesign") };
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/arm64/bench.sim");
        let t = std::env::temp_dir().join(format!("x86sim-simsign-app-{}", std::process::id()));
        let app = t.join("Demo.app");
        for (dir, name, id) in [(app.clone(), "Demo", "com.x.Demo"), (app.join("PlugIns/W.appex"), "W", "com.x.Demo.W")] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::copy(&exe, dir.join(name)).unwrap();
            let info: plist::Dictionary = [("CFBundleExecutable", name), ("CFBundleIdentifier", id)].into_iter().map(|(k, v)| (k.to_string(), Value::from(v))).collect();
            plist::to_file_xml(dir.join("Info.plist"), &info).unwrap();
        }
        sign(&app, &HashMap::new(), Some("ABCDE12345")).unwrap();
        for (bin, id) in [("Demo", "ABCDE12345.com.x.Demo"), ("PlugIns/W.appex/W", "ABCDE12345.com.x.Demo.W")] {
            let o = std::process::Command::new(&rc).arg("print-signature-info").arg(app.join(bin)).output().unwrap();
            assert!(String::from_utf8_lossy(&o.stdout).contains(&format!("<string>{id}</string>")), "{bin}");
        }
        assert!(app.join("_CodeSignature/CodeResources").is_file());
        std::fs::remove_dir_all(&t).unwrap();
    }
}
