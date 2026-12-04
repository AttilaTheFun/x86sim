//! The .xctestrun files Xcode 27.2's build-for-testing writes, made from the one Swift Build (sweetpad) wrote: what
//! CI scripts and `xcodebuild test-without-building -xctestrun` see. Xcode's rules (simulator builds):
//!
//! - name: <Scheme>_<sdk><version>-<arch>.xctestrun for a scheme without test plans (FormatVersion 1: one top-level
//!   dict per test target, RunOrder, TestInteropMode; ContainerInfo in __xctestrun_metadata__), and one
//!   <Scheme>_<Plan>_<sdk><version>-<arch>.xctestrun per test plan of the scheme (FormatVersion 2: TestConfigurations,
//!   TestPlan {IsDefault, Name}, CodeCoverageBuildableInfos at the top)
//! - every target lists the products of every target (DependentProductPaths, sorted), the bundle identifiers of the
//!   apps and test bundles (BundleIdentifiersForCrashReportEmphasis; not the UI runners'), the apps' process names,
//!   Xcode's fixed environment, the runtime's Main Thread Checker in DYLD_INSERT_LIBRARIES, and Xcode's defaults
//!
//! Also: test plans (the options sweetpad refuses are taken out while it builds and written here as Xcode writes them),
//! the test targets' order, and the .xctestrun of a tvOS / watchOS / visionOS simulator build (sweetpad's generator is
//! iOS-only).
use super::args::{sim_platform, Args};
use super::{say, Ctx};
use anyhow::Result;
use indexmap::IndexMap;
use plist::{Dictionary, Value};
use serde_json::Value as J;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------------------------------------ XML plists

/// A plist as Apple's XML plist writer writes it (and Python's plistlib, which the stand-in used): keys sorted, tab
/// indented, & < > escaped, empty arrays / dicts as <array/> / <dict/>
pub fn plist_xml(v: &Value) -> Vec<u8> {
    let mut o = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n",
    );
    write_value(&mut o, v, 0);
    o.push_str("</plist>\n");
    o.into_bytes()
}

fn esc(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn write_value(o: &mut String, v: &Value, level: usize) {
    let ind = "\t".repeat(level);
    match v {
        Value::Dictionary(d) if d.is_empty() => o.push_str(&format!("{ind}<dict/>\n")),
        Value::Dictionary(d) => {
            o.push_str(&format!("{ind}<dict>\n"));
            let mut keys: Vec<&String> = d.keys().collect();
            keys.sort();
            for k in keys {
                o.push_str(&format!("{ind}\t<key>{}</key>\n", esc(k)));
                write_value(o, &d[k], level + 1);
            }
            o.push_str(&format!("{ind}</dict>\n"));
        }
        Value::Array(a) if a.is_empty() => o.push_str(&format!("{ind}<array/>\n")),
        Value::Array(a) => {
            o.push_str(&format!("{ind}<array>\n"));
            a.iter().for_each(|x| write_value(o, x, level + 1));
            o.push_str(&format!("{ind}</array>\n"));
        }
        Value::String(s) => o.push_str(&format!("{ind}<string>{}</string>\n", esc(s))),
        Value::Boolean(b) => o.push_str(&format!("{ind}<{}/>\n", if *b { "true" } else { "false" })),
        Value::Integer(i) => o.push_str(&format!("{ind}<integer>{i}</integer>\n")),
        Value::Real(r) => o.push_str(&format!("{ind}<real>{}</real>\n", crate::xctest::py_float(*r))),
        Value::Date(d) => o.push_str(&format!("{ind}<date>{}</date>\n", d.to_xml_format())),
        // (no data in what the stand-in writes)
        _ => o.push_str(&format!("{ind}<string></string>\n")),
    }
}

pub fn write_plist(path: &Path, v: &Value) -> Result<()> {
    std::fs::write(path, plist_xml(v))?;
    Ok(())
}

pub fn read_dict(path: &Path) -> Option<Dictionary> {
    plist::from_file(path).ok()
}

fn s(v: impl Into<String>) -> Value {
    Value::String(v.into())
}

fn strs<S: AsRef<str>>(v: impl IntoIterator<Item = S>) -> Value {
    Value::Array(v.into_iter().map(|x| s(x.as_ref())).collect())
}

fn sdict<K: Into<String>, V: Into<String>>(kv: impl IntoIterator<Item = (K, V)>) -> Dictionary {
    kv.into_iter().map(|(k, v)| (k.into(), s(v))).collect()
}

fn get_str<'a>(d: &'a Dictionary, k: &str) -> &'a str {
    d.get(k).and_then(Value::as_string).unwrap_or("")
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Integer(i)) => i.as_signed() != Some(0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Dictionary(d)) => !d.is_empty(),
        Some(_) => true,
    }
}

/// a JSON value (a test plan's) as a plist value
pub fn from_json(v: &J) -> Value {
    match v {
        J::Bool(b) => Value::Boolean(*b),
        J::Number(n) => n.as_i64().map(|i| Value::Integer(i.into())).unwrap_or(Value::Real(n.as_f64().unwrap_or(0.0))),
        J::String(x) => s(x.as_str()),
        J::Array(a) => Value::Array(a.iter().map(from_json).collect()),
        J::Object(o) => Value::Dictionary(o.iter().map(|(k, v)| (k.clone(), from_json(v))).collect()),
        J::Null => s(""),
    }
}

// ------------------------------------------------------------------------------------------------ Xcode's .xctestrun

const XCODE_ENV: [(&str, &str); 10] = [
    ("APP_DISTRIBUTOR_ID_OVERRIDE", "com.apple.AppStore"),
    ("DYLD_INSERT_LIBRARIES", "/usr/lib/libRPAC.dylib"),
    ("IDE_CHOSEN_LOGGING_METHOD", "1"),
    ("OS_ACTIVITY_DT_MODE", "YES"),
    ("PERFC_ENABLE_EXTENDED_DIAGNOSTIC_FORMAT", "1"),
    ("PERFC_ENABLE_PROFILE_MODE", "1"),
    ("PERFC_RESET_INSERT_LIBRARIES", "1"),
    ("PERFC_SUPPRESS_SYSTEM_REPORTS", "1"),
    ("SQLITE_ENABLE_THREAD_ASSERTIONS", "1"),
    ("TERM", "dumb"),
];
const RPAC: &str = "/usr/lib/libRPAC.dylib";

fn bundle_id(path: &Path) -> Option<String> {
    [path.join("Info.plist"), path.join("Contents/Info.plist")].iter().find_map(|p| read_dict(p)?.get("CFBundleIdentifier")?.as_string().map(String::from))
}

fn testroot(p: &str, root: &Path) -> PathBuf {
    PathBuf::from(p.replace("__TESTROOT__", &root.to_string_lossy()))
}

fn targets_of(d: &Dictionary) -> Vec<Dictionary> {
    if let Some(cs) = d.get("TestConfigurations").and_then(Value::as_array) {
        return cs.iter().filter_map(|c| c.as_dictionary()?.get("TestTargets")?.as_array()).flatten().filter_map(|t| t.as_dictionary().cloned()).collect();
    }
    d.iter().filter(|(k, _)| *k != "__xctestrun_metadata__").filter_map(|(_, v)| v.as_dictionary().cloned()).collect()
}

/// every product path (__TESTROOT__ form) the targets name, sorted
fn products(all: &[Dictionary]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for t in all {
        for p in t.get("DependentProductPaths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_string) {
            out.insert(p.to_string());
        }
        for k in ["TestHostPath", "UITargetAppPath"] {
            let v = get_str(t, k);
            if v.starts_with("__TESTROOT__") {
                out.insert(v.to_string());
            }
        }
        let b = get_str(t, "TestBundlePath");
        if b.starts_with("__TESTHOST__") && get_str(t, "TestHostPath").starts_with("__TESTROOT__") {
            out.insert(b.replace("__TESTHOST__", get_str(t, "TestHostPath")));
        } else if b.starts_with("__TESTROOT__") {
            out.insert(b.to_string());
        }
    }
    out.into_iter().collect()
}

fn sorted_names(d: &Path, keep: impl Fn(&str) -> bool) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| keep(n)).collect();
    v.sort();
    v
}

/// What build-for-testing built, in Xcode's __TESTROOT__ form, sorted: apps, their PlugIns' test bundles, logic
/// test bundles
pub fn built_products(root: &Path) -> Vec<String> {
    let mut out = vec![];
    for sub in sorted_names(root, |n| !n.starts_with('.')) {
        let d = root.join(&sub);
        if !d.is_dir() {
            continue;
        }
        for n in sorted_names(&d, |_| true) {
            if n.ends_with(".app") {
                out.push(format!("__TESTROOT__/{sub}/{n}"));
                for x in sorted_names(&d.join(&n).join("PlugIns"), |x| x.ends_with(".xctest")) {
                    out.push(format!("__TESTROOT__/{sub}/{n}/PlugIns/{x}"));
                }
            } else if n.ends_with(".xctest") {
                out.push(format!("__TESTROOT__/{sub}/{n}"));
            }
        }
    }
    out.sort();
    out
}

/// (bundle identifiers of the apps and test bundles but the UI runners, process names of the apps)
pub fn identities_of(deps: &[String], root: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut ids, mut procs) = (BTreeSet::new(), BTreeSet::new());
    for p in deps {
        let real = testroot(p, root);
        let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(stem) = name.strip_suffix(".app") {
            procs.insert(stem.to_string());
            if !name.ends_with("-Runner.app") {
                ids.extend(bundle_id(&real));
            }
        } else if name.ends_with(".xctest") {
            ids.extend(bundle_id(&real));
        }
    }
    (ids, procs)
}

/// A target's sources (pbxproj GUID, Swift files) by product name
#[derive(Clone, Debug, Default)]
pub struct Sources {
    pub id: String,
    pub files: Vec<String>,
}

/// What every rewrite of the build's .xctestrun files shares
#[derive(Clone, Debug, Default)]
pub struct Common {
    pub scheme: String,
    pub project_name: String,
    pub project_rel: String,
    pub root: PathBuf,
    pub runtime_root: Option<PathBuf>,
    pub deps: Vec<String>,
    pub sources: HashMap<String, Sources>,
    /// read before other plans' builds (Swift Build re-makes the products of a plan's targets only)
    pub identities: Option<(BTreeSet<String>, BTreeSet<String>)>,
    pub toolchains: Vec<String>,
}

/// d: Swift Build's .xctestrun (FormatVersion 2, or 1); returns Xcode's
pub fn rewrite(d: &Dictionary, c: &Common, plan: Option<&str>, plan_default: bool, coverage: bool) -> Dictionary {
    let deps = if c.deps.is_empty() { products(&targets_of(d)) } else { c.deps.clone() };
    let (ids, procs) = c.identities.clone().unwrap_or_else(|| identities_of(&deps, &c.root));
    let mtc = c.runtime_root.as_ref().map(|r| r.join("usr/lib/libMainThreadChecker.dylib")).filter(|p| p.exists()).map(|p| p.display().to_string());
    let target = |t: &Dictionary, order: usize, v1: bool| -> Dictionary {
        let mut x = t.clone();
        let ui = truthy(x.get("IsUITestBundle")) || truthy(x.get("UITargetAppPath"));
        let hosted = !ui && (truthy(x.get("IsAppHostedTestBundle")) || get_str(&x, "TestBundlePath").contains("__TESTHOST__") && !truthy(x.get("UITargetAppPath")));
        let mut set = |k: &str, v: Value| {
            x.insert(k.into(), v);
        };
        set("BlueprintProviderName", s(&c.project_name));
        set("BlueprintProviderRelativePath", s(&c.project_rel));
        set("BundleIdentifiersForCrashReportEmphasis", strs(&ids));
        if coverage {
            set("ClangProfileDataDirectoryPath", s("__DERIVEDDATA__/Build/ProfileData"));
        }
        let dflt = |x: &mut Dictionary, k: &str, v: Value| {
            if !x.contains_key(k) {
                x.insert(k.into(), v);
            }
        };
        dflt(&mut x, "CommandLineArguments", Value::Array(vec![]));
        dflt(&mut x, "DefaultTestExecutionTimeAllowance", Value::Integer(600.into()));
        x.insert("DependentProductPaths".into(), strs(&deps));
        dflt(&mut x, "DiagnosticCollectionPolicy", Value::Integer(1.into()));
        let mut env = sdict(XCODE_ENV);
        if let Some(e) = x.get("EnvironmentVariables").and_then(Value::as_dictionary) {
            env.extend(e.clone());
        }
        x.insert("EnvironmentVariables".into(), Value::Dictionary(env));
        dflt(&mut x, "IsMemoryTaggingAddressSanitizerEnabled", Value::Boolean(false));
        dflt(&mut x, "PreferredScreenCaptureFormat", s("screenRecording"));
        x.insert("ProcessNamesForCrashReportCollection".into(), strs(&procs));
        dflt(&mut x, "SystemAttachmentLifetime", s("deleteOnSuccess"));
        dflt(&mut x, "UserAttachmentLifetime", s("deleteOnSuccess"));
        dflt(&mut x, "TestLanguage", s(""));
        dflt(&mut x, "TestRegion", s(""));
        dflt(&mut x, "TestTimeoutsEnabled", Value::Boolean(false));
        dflt(&mut x, "ToolchainsSettingValue", Value::Array(vec![]));
        let mut te = x.get("TestingEnvironmentVariables").and_then(Value::as_dictionary).cloned().unwrap_or_default();
        let plat: Vec<&str> = get_str(&te, "DYLD_FRAMEWORK_PATH").split(':').filter(|p| !p.is_empty() && !p.ends_with("/PackageFrameworks")).collect();
        if !plat.is_empty() {
            let v = plat.join(":");
            te.insert("DYLD_FRAMEWORK_PATH".into(), s(v));
        }
        let mut ins: Vec<String> = get_str(&te, "DYLD_INSERT_LIBRARIES").split(':').filter(|p| !p.is_empty() && *p != RPAC).map(String::from).collect();
        if let Some(m) = mtc.as_ref().filter(|m| !ins.contains(m)) {
            ins.push(m.clone());
        }
        if !ui {
            ins.push(RPAC.into());
            te.insert("PERFC_SUPPRESS_SYSTEM_REPORTS".into(), s("1"));
        }
        te.insert("DYLD_INSERT_LIBRARIES".into(), s(ins.join(":")));
        if let Some(p) = plan {
            te.insert("XCODE_TEST_PLAN_NAME".into(), s(p));
        }
        x.insert("TestingEnvironmentVariables".into(), Value::Dictionary(te));
        for k in ["OnlyTestIdentifiers", "SkipTestIdentifiers"] {
            if let Some(Value::Array(a)) = x.get_mut(k) {
                a.sort_by(|p, q| p.as_string().cmp(&q.as_string()));
            }
        }
        if ui {
            let mut ue = sdict([("APP_DISTRIBUTOR_ID_OVERRIDE", "com.apple.AppStore")]);
            if let Some(e) = x.get("UITargetAppEnvironmentVariables").and_then(Value::as_dictionary) {
                ue.extend(e.clone());
            }
            if let Some(p) = plan {
                ue.insert("XCODE_TEST_PLAN_NAME".into(), s(p));
            }
            x.insert("UITargetAppEnvironmentVariables".into(), Value::Dictionary(ue));
            dflt(&mut x, "UITargetAppCommandLineArguments", Value::Array(vec![]));
            dflt(&mut x, "UITargetAppPerformanceAntipatternCheckerEnabled", Value::Boolean(true));
            x.insert("IsUITestBundle".into(), Value::Boolean(true));
            x.insert("IsXCTRunnerHostedTestBundle".into(), Value::Boolean(true));
            let host = get_str(&x, "TestHostPath");
            if let Some(b) = (!host.is_empty()).then(|| bundle_id(&testroot(host, &c.root))).flatten() {
                x.insert("TestHostBundleIdentifier".into(), s(b));
            }
        } else if hosted {
            x.insert("IsAppHostedTestBundle".into(), Value::Boolean(true));
        }
        if v1 {
            x.insert("RunOrder".into(), Value::Integer((order as i64).into()));
            dflt(&mut x, "TestInteropMode", s("complete"));
        } else {
            x.remove("RunOrder");
            x.remove("TestInteropMode");
        }
        x
    };
    let infos = (plan.is_some() || coverage).then(|| coverage_infos(&deps, d, &c.sources, &c.toolchains));
    let info = Value::Dictionary(sdict([("ContainerName", c.project_name.as_str()), ("SchemeName", c.scheme.as_str())]));
    let mut out = Dictionary::new();
    if let Some(p) = plan {
        out.insert("ContainerInfo".into(), info);
        out.insert("TestPlan".into(), Value::Dictionary([("IsDefault".to_string(), Value::Boolean(plan_default)), ("Name".to_string(), s(p))].into_iter().collect()));
        out.insert("__xctestrun_metadata__".into(), Value::Dictionary([("FormatVersion".to_string(), Value::Integer(2.into()))].into_iter().collect()));
        if let Some(i) = infos {
            out.insert("CodeCoverageBuildableInfos".into(), Value::Array(i.into_iter().map(Value::Dictionary).collect()));
        }
        let cs = d.get("TestConfigurations").and_then(Value::as_array).cloned().unwrap_or_default();
        let cs = cs
            .iter()
            .filter_map(Value::as_dictionary)
            .map(|cfg| {
                let mut cc = cfg.clone();
                let ts: Vec<Value> =
                    cfg.get("TestTargets").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_dictionary).enumerate().map(|(i, t)| Value::Dictionary(target(t, i, false))).collect();
                cc.insert("TestTargets".into(), Value::Array(ts));
                Value::Dictionary(cc)
            })
            .collect();
        out.insert("TestConfigurations".into(), Value::Array(cs));
        return out;
    }
    let mut md = Dictionary::new();
    md.insert("ContainerInfo".into(), info);
    md.insert("FormatVersion".into(), Value::Integer(1.into()));
    if let (true, Some(i)) = (coverage, infos) {
        let v1 = i
            .into_iter()
            .map(|mut x| {
                let arch = x.remove("Architectures").and_then(|a| a.as_array()?.first().cloned()).unwrap_or(s("arm64"));
                let pp = x.remove("ProductPaths").and_then(|a| a.as_array()?.first().cloned()).unwrap_or(s(""));
                x.insert("Architecture".into(), arch);
                x.insert("ProductPath".into(), pp);
                Value::Dictionary(x)
            })
            .collect();
        md.insert("CodeCoverageBuildableInfos".into(), Value::Array(v1));
    }
    out.insert("__xctestrun_metadata__".into(), Value::Dictionary(md));
    for (i, t) in targets_of(d).iter().enumerate() {
        out.insert(get_str(t, "BlueprintName").into(), Value::Dictionary(target(t, i, true)));
    }
    out
}

/// os.path.commonpath of absolute paths
fn common_path(files: &[String]) -> String {
    let split: Vec<Vec<&str>> = files.iter().map(|f| f.split('/').filter(|p| !p.is_empty() && *p != ".").collect()).collect();
    let mut n = 0;
    while split.iter().all(|p| p.len() > n && p[n] == split[0][n]) {
        n += 1;
    }
    format!("/{}", split[0][..n].join("/"))
}

/// CodeCoverageBuildableInfos: each app and test bundle (not the UI runners), its executable and sources;
/// IncludeInReport as the plan's coverage targets say (kept from what plan_extras wrote)
fn coverage_infos(deps: &[String], d: &Dictionary, sources: &HashMap<String, Sources>, toolchains: &[String]) -> Vec<Dictionary> {
    let old: HashMap<&str, bool> = d
        .get("CodeCoverageBuildableInfos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_dictionary)
        .map(|i| (get_str(i, "Name"), i.get("IncludeInReport").and_then(Value::as_boolean).unwrap_or(true)))
        .collect();
    let mut tcs: BTreeSet<&str> = toolchains.iter().map(String::as_str).collect();
    tcs.insert("com.apple.dt.toolchain.XcodeDefault");
    let mut out = vec![];
    for p in deps {
        let name = p.rsplit('/').next().unwrap_or(p);
        if name.ends_with("-Runner.app") || !(name.ends_with(".app") || name.ends_with(".xctest")) {
            continue;
        }
        let stem = name.rsplit_once('.').map_or(name, |x| x.0);
        let src = sources.get(stem).cloned().unwrap_or_default();
        let mut info = Dictionary::new();
        info.insert("Architectures".into(), strs(["arm64"]));
        info.insert("BuildableIdentifier".into(), s(format!("{}:primary", src.id)));
        info.insert("IncludeInReport".into(), Value::Boolean(*old.get(name).unwrap_or(&true)));
        info.insert("IsStatic".into(), Value::Boolean(false));
        info.insert("Name".into(), s(name));
        info.insert("ProductPaths".into(), strs([format!("{p}/{stem}")]));
        info.insert("Toolchains".into(), strs(&tcs));
        let mut files = src.files.clone();
        files.sort();
        if files.len() > 1 {
            let common = common_path(&files) + "/";
            info.insert("SourceFiles".into(), strs(files.iter().map(|f| f.get(common.len()..).unwrap_or(""))));
            info.insert("SourceFilesCommonPathPrefix".into(), s(common));
        } else {
            info.insert("SourceFiles".into(), strs(&files));
        }
        out.push(info);
    }
    out
}

pub fn file_name(scheme: &str, sdk: &str, version: &str, plan: Option<&str>) -> String {
    format!("{scheme}_{}{sdk}{version}-arm64.xctestrun", plan.map(|p| format!("{p}_")).unwrap_or_default())
}

// ------------------------------------------------------------------------------------------------ test plans

/// test-plan options sweetpad's .xctestrun generator refuses ("the test plan collects code coverage, which a
/// generated .xctestrun doesn't", "unsupported test-plan option 'maximumTestRepetitions'"): the plan goes to it without
/// them, and plan_extras writes what Xcode 27.2 writes for them (the Main Thread Checker is not loaded here)
const PLAN_EXTRA_OPTIONS: [&str; 7] =
    ["codeCoverage", "testExecutionOrdering", "testRepetitionMode", "maximumTestRepetitions", "uiTestingScreenshotsLifetime", "userAttachmentLifetime", "mainThreadCheckerEnabled"];
/// a plan target's Swift Testing tag options (sweetpad: "unsupported test-plan target option") -> the .xctestrun's
const PLAN_TARGET_TAGS: [(&str, &str); 2] = [("selectedTags", "OnlyTestingTags"), ("skippedTags", "SkipTestingTags")];

type JMap = serde_json::Map<String, J>;

/// The run's test plan, read once before the build (plan_for_sweetpad swaps the file while sweetpad builds)
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// its defaultOptions (None: no plan)
    pub options: Option<JMap>,
    /// each configuration's own options over the defaults, by name
    pub configs: IndexMap<String, JMap>,
    /// each target's Swift Testing tags: target -> [(option, tags)]
    pub tags: HashMap<String, Vec<(String, Vec<J>)>>,
}

impl Plan {
    pub fn load(a: &Args) -> Plan {
        let Some(plan) = a.plan_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice::<J>(&b).ok()).filter(J::is_object) else { return Plan::default() };
        let options = plan["defaultOptions"].as_object().cloned().unwrap_or_default();
        let configs = plan["configurations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let mut o = options.clone();
                o.extend(c["options"].as_object().cloned().unwrap_or_default());
                (c["name"].as_str().unwrap_or_default().to_string(), o)
            })
            .collect();
        let tags = plan["testTargets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| {
                let t = PLAN_TARGET_TAGS.iter().filter(|(k, _)| x.get(k).is_some()).map(|(k, _)| (k.to_string(), x[k]["tags"].as_array().cloned().unwrap_or_default())).collect();
                (x["target"]["name"].as_str().unwrap_or_default().to_string(), t)
            })
            .collect();
        Plan { options: Some(options), configs, tags }
    }

    fn all(&self) -> impl Iterator<Item = &JMap> {
        self.options.iter().chain(self.configs.values())
    }

    /// the plan, or one of its configurations, sets an option sweetpad refuses
    pub fn any_extra(&self) -> bool {
        self.options.is_some() && (self.all().any(|o| PLAN_EXTRA_OPTIONS.iter().any(|k| o.contains_key(*k))) || self.tags.values().any(|t| !t.is_empty()))
    }

    /// (on, target names or None: every product) of the plan's code coverage: true / false, or {"targets": [...]};
    /// a plan that does not say collects it (Xcode 27.2); None without a plan or with codeCoverage false
    pub fn coverage(&self) -> Option<Option<Vec<String>>> {
        self.options.as_ref()?;
        let ccs: Vec<Option<&J>> = self.all().map(|o| o.get("codeCoverage")).collect();
        let truthy = |c: &J| match c {
            J::Bool(b) => *b,
            J::Null => false,
            J::Number(n) => n.as_f64() != Some(0.0),
            J::String(s) => !s.is_empty(),
            J::Array(a) => !a.is_empty(),
            J::Object(o) => !o.is_empty(),
        };
        // (the first object, unless empty: then the first value that is set)
        let cc = match ccs.iter().flatten().find(|c| c.is_object()) {
            Some(o) if truthy(o) => Some(*o),
            _ => ccs.iter().flatten().find(|c| truthy(c)).copied(),
        };
        match cc {
            Some(J::Object(o)) => {
                let ts: Vec<String> = o.get("targets").and_then(J::as_array).into_iter().flatten().filter_map(|t| t["name"].as_str()).filter(|n| !n.is_empty()).map(String::from).collect();
                Some((!ts.is_empty()).then_some(ts))
            }
            Some(_) => Some(None),
            None => ccs.iter().all(|c| c.is_none_or(J::is_null)).then_some(None),
        }
    }
}

/// While Swift Build (sweetpad) writes a test plan's .xctestrun: the plan without the options it refuses; the file
/// is put back when this is dropped
pub struct PlanForSweetpad {
    path: Option<(PathBuf, Vec<u8>)>,
}

impl PlanForSweetpad {
    pub fn new(x: &Ctx) -> Result<PlanForSweetpad> {
        let Some(path) = x.plan().any_extra().then(|| x.a.plan_path()).flatten() else { return Ok(PlanForSweetpad { path: None }) };
        let orig = std::fs::read(&path)?;
        let mut d: J = serde_json::from_slice(&orig)?;
        let mut opts: Vec<&mut J> = vec![];
        let (dflt, cfgs, tts) = {
            let o = d.as_object_mut().ok_or_else(|| anyhow::anyhow!("{}: not a test plan", path.display()))?;
            let mut dflt = None;
            let mut cfgs = None;
            let mut tts = None;
            for (k, v) in o.iter_mut() {
                match k.as_str() {
                    "defaultOptions" => dflt = Some(v),
                    "configurations" => cfgs = Some(v),
                    "testTargets" => tts = Some(v),
                    _ => {}
                }
            }
            (dflt, cfgs, tts)
        };
        opts.extend(dflt);
        if let Some(J::Array(cs)) = cfgs {
            opts.extend(cs.iter_mut().filter_map(|c| c.get_mut("options")));
        }
        for o in opts.into_iter().filter_map(J::as_object_mut) {
            PLAN_EXTRA_OPTIONS.iter().for_each(|k| drop(o.remove(*k)));
        }
        if let Some(J::Array(ts)) = tts {
            for t in ts.iter_mut().filter_map(J::as_object_mut) {
                PLAN_TARGET_TAGS.iter().for_each(|(k, _)| drop(t.remove(*k)));
            }
        }
        replace(&path, (super::py_json(&d, 2)).as_bytes())?;
        Ok(PlanForSweetpad { path: Some((path, orig)) })
    }
}

impl Drop for PlanForSweetpad {
    fn drop(&mut self) {
        if let Some((p, orig)) = &self.path {
            let _ = replace(p, orig);
        }
    }
}

fn replace(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = PathBuf::from(format!("{}.x86sim-tmp", path.display()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// What Xcode writes into a test plan's .xctestrun for the options sweetpad refuses: CodeCoverageBuildableInfos
/// (each product, IncludeInReport for the plan's coverage targets or every one), each target's tags,
/// TestExecutionOrdering, attachment lifetimes and TestRepetitionPolicy
pub fn plan_extras(x: &Ctx, xctestrun: Option<&Path>) -> Result<()> {
    let plan = x.plan();
    let Some(xr) = xctestrun.filter(|_| plan.any_extra()) else { return Ok(()) };
    let Some(mut d) = read_dict(xr) else { return Ok(()) };
    let empty = JMap::new();
    if let Some(Value::Array(cs)) = d.get_mut("TestConfigurations") {
        for c in cs.iter_mut().filter_map(Value::as_dictionary_mut) {
            let own = plan.configs.get(get_str(c, "Name")).filter(|o| !o.is_empty());
            let opts = own.or(plan.options.as_ref().filter(|o| !o.is_empty())).unwrap_or(&empty);
            for t in c.get_mut("TestTargets").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_dictionary_mut) {
                for (k, v) in plan.tags.get(get_str(t, "BlueprintName")).into_iter().flatten() {
                    if !v.is_empty() {
                        let key = PLAN_TARGET_TAGS.iter().find(|p| p.0 == k).map_or("", |p| p.1);
                        t.insert(key.into(), Value::Dictionary([("Tags".to_string(), Value::Array(v.iter().map(from_json).collect()))].into_iter().collect()));
                    }
                }
                let opt = |k: &str| opts.get(k).filter(|v| !v.is_null() && v.as_str() != Some("") && v.as_bool() != Some(false));
                for (k, to) in [("testExecutionOrdering", "TestExecutionOrdering"), ("uiTestingScreenshotsLifetime", "SystemAttachmentLifetime"), ("userAttachmentLifetime", "UserAttachmentLifetime")]
                {
                    if let Some(v) = opt(k) {
                        t.insert(to.into(), from_json(v));
                    }
                }
                let mode = match opts.get("testRepetitionMode").and_then(J::as_str) {
                    Some("untilFailure") => Some(1),
                    Some("retryOnFailure") => Some(2),
                    Some("fixedIterations") => Some(3),
                    _ => None,
                };
                if let Some(m) = mode {
                    let n = opt("maximumTestRepetitions").and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok())).filter(|n| *n != 0).unwrap_or(3);
                    let pol: Dictionary = [
                        ("XCTMaximumIterations".to_string(), Value::Integer(n.into())),
                        ("XCTRepeatInNewRunnerProcess".to_string(), Value::Boolean(false)),
                        ("XCTRepetitionMode".to_string(), Value::Integer(m.into())),
                    ]
                    .into_iter()
                    .collect();
                    t.insert("TestRepetitionPolicy".into(), Value::Dictionary(pol));
                }
            }
        }
    }
    if let Some(targets) = plan.coverage() {
        let root = super::args::parent_abs(xr);
        let mut prods = vec![];
        for sub in sorted_names(&root, |n| !n.starts_with('.')) {
            let d = root.join(&sub);
            for n in sorted_names(&d, |n| !n.starts_with('.')) {
                if n.ends_with(".app") || n.ends_with(".xctest") {
                    prods.push(d.join(&n));
                }
                if n.ends_with(".app") {
                    prods.extend(sorted_names(&d.join(&n).join("PlugIns"), |x| x.ends_with(".xctest") && !x.starts_with('.')).into_iter().map(|x| d.join(&n).join("PlugIns").join(x)));
                }
            }
        }
        prods.sort();
        let infos = prods
            .iter()
            .filter(|p| !p.to_string_lossy().ends_with("-Runner.app"))
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                let stem = name.rsplit_once('.').map_or(name.as_str(), |x| x.0).to_string();
                let rel = p.strip_prefix(&root).unwrap_or(p).display().to_string();
                let mut i = Dictionary::new();
                i.insert("Name".into(), s(&name));
                i.insert("IncludeInReport".into(), Value::Boolean(targets.as_ref().is_none_or(|t| t.contains(&stem))));
                i.insert("IsStatic".into(), Value::Boolean(false));
                i.insert("Architectures".into(), strs(["arm64"]));
                i.insert("ProductPaths".into(), strs([format!("__TESTROOT__/{rel}/{stem}")]));
                Value::Dictionary(i)
            })
            .collect();
        d.insert("CodeCoverageBuildableInfos".into(), Value::Array(infos));
    }
    write_plist(xr, &Value::Dictionary(d))
}

/// The test targets of the .xctestrun in the order Xcode runs them: the scheme's Testables, or a test plan's
/// testTargets (sweetpad writes them sorted by name)
pub fn order(a: &Args, path: Option<&Path>) -> Result<()> {
    let Some(path) = path else { return Ok(()) };
    let Some(mut d) = read_dict(path) else { return Ok(()) };
    let order: Vec<String> = if let Some(tp) = d.get("TestPlan").and_then(Value::as_dictionary).filter(|t| !t.is_empty()) {
        // (a test plan's run: its testTargets' order, from <Name>.xctestplan)
        let file = format!("{}.xctestplan", get_str(tp, "Name"));
        let hit = a.project_dirs().into_iter().find_map(|r| super::args::glob_tree(&r, &|n| n == file).into_iter().next());
        hit.and_then(|h| serde_json::from_slice::<J>(&std::fs::read(h).ok()?).ok())
            .and_then(|j| j["testTargets"].as_array().map(|ts| ts.iter().map(|x| x["target"]["name"].as_str().map(String::from)).collect::<Option<Vec<_>>>()))
            .flatten()
            .unwrap_or_default()
    } else {
        use regex_lite::Regex;
        use std::sync::LazyLock;
        static TESTABLES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<Testables>(.*?)</Testables>").unwrap());
        static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"BlueprintName\s*=\s*"([^"]+)""#).unwrap());
        let text = a.scheme_text().unwrap_or_default();
        TESTABLES.captures(&text).map(|m| NAME.captures_iter(&m[1]).map(|n| n[1].to_string()).collect()).unwrap_or_default()
    };
    if order.is_empty() {
        return Ok(());
    }
    let mut changed = false;
    for c in d.get_mut("TestConfigurations").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_dictionary_mut) {
        let Some(Value::Array(ts)) = c.get_mut("TestTargets") else { continue };
        let before: Vec<String> = ts.iter().map(|t| t.as_dictionary().map(|t| get_str(t, "BlueprintName").to_string()).unwrap_or_default()).collect();
        ts.sort_by_key(|t| t.as_dictionary().and_then(|t| order.iter().position(|o| o == get_str(t, "BlueprintName"))).unwrap_or(order.len()));
        changed |= ts.iter().map(|t| t.as_dictionary().map(|t| get_str(t, "BlueprintName").to_string()).unwrap_or_default()).collect::<Vec<_>>() != before;
    }
    if changed {
        write_plist(path, &Value::Dictionary(d))?;
    }
    Ok(())
}

/// The keys a test plan's options (its defaults with a configuration's own over them) and its target entry give a
/// test target of its .xctestrun, as Swift Build writes them on iOS
fn plan_target_keys(opts: &JMap, entry: &JMap) -> Dictionary {
    let mut out = Dictionary::new();
    let enabled = |e: &J| e.get("enabled").is_none_or(|v| v.as_bool() != Some(false) && !v.is_null());
    let env: Dictionary = opts
        .get("environmentVariableEntries")
        .and_then(J::as_array)
        .into_iter()
        .flatten()
        .filter(|e| e["key"].as_str().is_some_and(|k| !k.is_empty()) && enabled(e))
        .map(|e| (e["key"].as_str().unwrap().to_string(), s(e.get("value").and_then(J::as_str).unwrap_or(""))))
        .collect();
    if !env.is_empty() {
        out.insert("EnvironmentVariables".into(), Value::Dictionary(env));
    }
    let mut args: Vec<String> = opts
        .get("commandLineArgumentEntries")
        .and_then(J::as_array)
        .into_iter()
        .flatten()
        .filter(|e| e["argument"].as_str().is_some_and(|k| !k.is_empty()) && enabled(e))
        .map(|e| e["argument"].as_str().unwrap().to_string())
        .collect();
    let lang = opts.get("language").and_then(J::as_str).unwrap_or("");
    let region = opts.get("region").and_then(J::as_str).unwrap_or("");
    if !lang.is_empty() {
        args.extend(["-AppleLanguages".into(), format!("({lang})"), "-AppleTextDirection".into(), "NO".into()]);
        if !region.is_empty() {
            args.extend(["-AppleLocale".into(), format!("{lang}_{region}")]);
        }
    }
    if !args.is_empty() {
        out.insert("CommandLineArguments".into(), strs(&args));
    }
    if !lang.is_empty() || !region.is_empty() {
        out.insert("TestLanguage".into(), s(lang));
        out.insert("TestRegion".into(), s(region));
    }
    if let Some(n) = opts.get("defaultTestExecutionTimeAllowance").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))).filter(|n| *n != 0) {
        out.insert("DefaultTestExecutionTimeAllowance".into(), Value::Integer(n.into()));
    }
    if let Some(v) = opts.get("testTimeoutsEnabled") {
        out.insert("TestTimeoutsEnabled".into(), Value::Boolean(v.as_bool().unwrap_or(!v.is_null())));
    }
    for (k, to) in [("selectedTests", "OnlyTestIdentifiers"), ("skippedTests", "SkipTestIdentifiers")] {
        if let Some(a) = entry.get(k).and_then(J::as_array).filter(|a| !a.is_empty()) {
            out.insert(to.into(), Value::Array(a.iter().map(from_json).collect()));
        }
    }
    out
}

/// Resolved build settings: {target: settings} for the scheme (None) or one target (sweetpad settings show)
pub type Settings<'a> = &'a dyn Fn(Option<&str>) -> IndexMap<String, IndexMap<String, J>>;

/// The .xctestrun Xcode's build-for-testing writes for a tvOS / watchOS / visionOS simulator build (sweetpad's
/// generator is iOS-only), in the shape sweetpad writes for iOS. The test targets are the .xctest bundles the build
/// made: next to the apps (logic tests: Xcode's xctest tool hosts them), in an app's PlugIns (hosted unit tests) or in
/// a <Target>-Runner.app's PlugIns (UI tests, which drive their TEST_TARGET_NAME's app). Returns its path.
pub fn write_other_platform(a: &Args, plan: Option<&str>, settings: Settings) -> Result<Option<PathBuf>> {
    let Some(plat) = sim_platform(a.sdk()) else { return Ok(None) };
    let scheme_st = settings(None);
    let st = scheme_st.values().next().cloned().unwrap_or_default();
    let g = |k: &str| st.get(k).and_then(J::as_str).map(String::from);
    let (Some(built), cfg, eff) = (g("BUILT_PRODUCTS_DIR"), g("CONFIGURATION").unwrap_or("Debug".into()), g("EFFECTIVE_PLATFORM_NAME").unwrap_or_default()) else { return Ok(None) };
    let built = PathBuf::from(built);
    if !built.is_dir() {
        return Ok(None);
    }
    let root = built.parent().unwrap_or(&built).to_path_buf();
    let sub = built.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let t = format!("__TESTROOT__/{sub}");
    let pf = format!("__PLATFORMS__/{plat}.platform/Developer");
    let scheme = a.scheme().unwrap_or("").to_string();
    let env = sdict([
        ("DYLD_FRAMEWORK_PATH", format!("{t}:{t}/PackageFrameworks:{pf}/Library/Frameworks")),
        ("DYLD_LIBRARY_PATH", format!("{t}:{pf}/usr/lib")),
        ("XCODE_SCHEME_NAME", scheme.clone()),
        ("__XCODE_BUILT_PRODUCTS_DIR_PATHS", t.clone()),
        ("__XPC_DYLD_FRAMEWORK_PATH", t.clone()),
        ("__XPC_DYLD_LIBRARY_PATH", t.clone()),
    ]);
    let app_env = sdict([
        ("DYLD_FRAMEWORK_PATH", t.clone()),
        ("DYLD_LIBRARY_PATH", t.clone()),
        ("XCODE_SCHEME_NAME", scheme.clone()),
        ("__XCODE_BUILT_PRODUCTS_DIR_PATHS", t.clone()),
        ("__XPC_DYLD_FRAMEWORK_PATH", t.clone()),
        ("__XPC_DYLD_LIBRARY_PATH", t.clone()),
    ]);
    let with = |base: &Dictionary, kv: &[(&str, &str)]| {
        let mut d = base.clone();
        d.extend(kv.iter().map(|(k, v)| (k.to_string(), s(*v))));
        Value::Dictionary(d)
    };
    let names = sorted_names(&built, |_| true);
    let apps: Vec<&String> = names.iter().filter(|f| f.ends_with(".app")).collect();
    let plain: Vec<&&String> = apps.iter().filter(|x| !x.ends_with("-Runner.app")).collect();
    let mut targets: Vec<Dictionary> = vec![];
    for f in names.iter().filter(|f| f.ends_with(".xctest")) {
        let name = f.trim_end_matches(".xctest");
        let mut d = Dictionary::new();
        d.insert("BlueprintName".into(), s(name));
        d.insert("DependentProductPaths".into(), strs([format!("{t}/{f}")]));
        d.insert("TestBundlePath".into(), s(format!("{t}/{f}")));
        d.insert("TestHostPath".into(), s(format!("{pf}/Library/Xcode/Agents/xctest")));
        d.insert("TestingEnvironmentVariables".into(), with(&env, &[("DYLD_INSERT_LIBRARIES", RPAC)]));
        targets.push(d);
    }
    for app in &apps {
        for f in sorted_names(&built.join(app).join("PlugIns"), |n| n.ends_with(".xctest")) {
            let name = f.trim_end_matches(".xctest").to_string();
            let mut d = Dictionary::new();
            d.insert("BlueprintName".into(), s(&name));
            d.insert("TestBundlePath".into(), s(format!("__TESTHOST__/PlugIns/{f}")));
            d.insert("TestHostPath".into(), s(format!("{t}/{app}")));
            d.insert("TestHostBundleIdentifier".into(), s(bundle_id(&built.join(app)).unwrap_or_default()));
            if app.ends_with("-Runner.app") {
                let ui = settings(Some(&name)).get(&name).and_then(|m| m.get("TEST_TARGET_NAME")?.as_str().map(String::from));
                let uiapp = ui.and_then(|u| settings(Some(&u)).get(&u)?.get("FULL_PRODUCT_NAME")?.as_str().map(String::from)).or_else(|| (plain.len() == 1).then(|| plain[0].to_string()));
                let Some(uiapp) = uiapp else {
                    say(&format!("{name}: no app under test (TEST_TARGET_NAME) found; it is left out of the .xctestrun"));
                    continue;
                };
                d.insert("IsUITestBundle".into(), Value::Boolean(true));
                d.insert("IsXCTRunnerHostedTestBundle".into(), Value::Boolean(true));
                d.insert("DependentProductPaths".into(), strs([format!("{t}/{uiapp}"), format!("{t}/{app}"), format!("{t}/{app}/PlugIns/{f}")]));
                d.insert("TestingEnvironmentVariables".into(), Value::Dictionary(env.clone()));
                d.insert("UITargetAppPath".into(), s(format!("{t}/{uiapp}")));
                d.insert("UITargetAppCommandLineArguments".into(), Value::Array(vec![]));
                d.insert("UITargetAppEnvironmentVariables".into(), Value::Dictionary(app_env.clone()));
            } else {
                d.insert("IsAppHostedTestBundle".into(), Value::Boolean(true));
                d.insert("DependentProductPaths".into(), strs([format!("{t}/{app}"), format!("{t}/{app}/PlugIns/{f}")]));
                d.insert(
                    "TestingEnvironmentVariables".into(),
                    with(&env, &[("XCInjectBundleInto", "unused"), ("DYLD_INSERT_LIBRARIES", "__TESTHOST__/Frameworks/libXCTestBundleInject.dylib:/usr/lib/libRPAC.dylib")]),
                );
            }
            targets.push(d);
        }
    }
    let mut configs: Vec<(String, JMap)> = vec![(cfg.clone(), JMap::new())];
    let mut entries: IndexMap<String, JMap> = IndexMap::new();
    if let Some(p) = plan {
        // a test plan's run: its own test targets in its order, one configuration per plan configuration with its
        // options (one unnamed configuration is Xcode's "Test Scheme Action")
        if let Some(pj) = a.find_plan(p).and_then(|f| serde_json::from_slice::<J>(&std::fs::read(f).ok()?).ok()).filter(J::is_object) {
            entries =
                pj["testTargets"].as_array().into_iter().flatten().filter_map(J::as_object).map(|x| (x.get("target").and_then(|t| t["name"].as_str()).unwrap_or("").to_string(), x.clone())).collect();
            targets.retain(|t| entries.contains_key(get_str(t, "BlueprintName")));
            targets.sort_by_key(|t| entries.get_index_of(get_str(t, "BlueprintName")));
            let base = pj["defaultOptions"].as_object().cloned().unwrap_or_default();
            let named: Vec<(String, JMap)> = pj["configurations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["name"].as_str().is_some_and(|n| !n.is_empty()))
                .map(|c| {
                    let mut o = base.clone();
                    o.extend(c["options"].as_object().cloned().unwrap_or_default());
                    (c["name"].as_str().unwrap().to_string(), o)
                })
                .collect();
            configs = if named.is_empty() { vec![("Test Scheme Action".into(), base)] } else { named };
        }
    }
    if targets.is_empty() {
        return Ok(None);
    }
    for t in &mut targets {
        let name = get_str(t, "BlueprintName").to_string();
        t.insert("CommandLineArguments".into(), Value::Array(vec![]));
        t.insert("EnvironmentVariables".into(), Value::Dictionary(Dictionary::new()));
        t.insert("ProductModuleName".into(), s(name));
        t.insert("SystemAttachmentLifetime".into(), s("deleteOnSuccess"));
        t.insert("UserAttachmentLifetime".into(), s("deleteOnSuccess"));
    }
    let (cname, _) = a.container_name();
    let empty = JMap::new();
    let tcs: Vec<Value> = configs
        .iter()
        .map(|(n, opts)| {
            let ts = targets
                .iter()
                .map(|t| {
                    let mut t = t.clone();
                    t.extend(plan_target_keys(opts, entries.get(get_str(&t, "BlueprintName")).unwrap_or(&empty)));
                    Value::Dictionary(t)
                })
                .collect();
            Value::Dictionary([("IsEnabled".to_string(), Value::Boolean(true)), ("Name".to_string(), s(n)), ("TestTargets".to_string(), Value::Array(ts))].into_iter().collect())
        })
        .collect();
    let source_root = super::args::parent_abs(Path::new(&a.container().ok().flatten().map(|c| c.1).unwrap_or(".".into())));
    let mut run = Dictionary::new();
    run.insert("ContainerInfo".into(), Value::Dictionary(sdict([("ContainerName", cname.clone()), ("SchemeName", scheme.clone())])));
    run.insert("TestConfigurations".into(), Value::Array(tcs));
    let md: Dictionary = [
        ("FormatVersion".to_string(), Value::Integer(2.into())),
        ("SweetPadProductsRoot".to_string(), s(root.display().to_string())),
        ("SweetPadSourceRoot".to_string(), s(source_root.display().to_string())),
    ]
    .into_iter()
    .collect();
    run.insert("__xctestrun_metadata__".into(), Value::Dictionary(md));
    let first = if scheme.is_empty() { cname } else { scheme };
    let out = root.join(format!("{first}{}-{cfg}{eff}.xctestrun", plan.map(|p| format!("-{p}")).unwrap_or_default()));
    write_plist(&out, &Value::Dictionary(run))?;
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_like_apple() {
        let d: Dictionary = [
            ("b".to_string(), Value::Array(vec![])),
            ("a".to_string(), s("x & <y>")),
            ("c".to_string(), Value::Dictionary(Dictionary::new())),
            ("d".to_string(), Value::Array(vec![Value::Boolean(true), Value::Integer(3.into()), Value::Real(600.0)])),
        ]
        .into_iter()
        .collect();
        let x = String::from_utf8(plist_xml(&Value::Dictionary(d))).unwrap();
        assert!(x.ends_with("<plist version=\"1.0\">\n<dict>\n\t<key>a</key>\n\t<string>x &amp; &lt;y&gt;</string>\n\t<key>b</key>\n\t<array/>\n\t<key>c</key>\n\t<dict/>\n\t<key>d</key>\n\t<array>\n\t\t<true/>\n\t\t<integer>3</integer>\n\t\t<real>600.0</real>\n\t</array>\n</dict>\n</plist>\n"));
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(file_name("S", "iphonesimulator", "27.2", Some("P")), "S_P_iphonesimulator27.2-arm64.xctestrun");
        assert_eq!(file_name("S", "xrsimulator", "27.2", None), "S_xrsimulator27.2-arm64.xctestrun");
        assert_eq!(common_path(&["/a/b/x.swift".into(), "/a/b/c/y.swift".into()]), "/a/b");
        assert_eq!(common_path(&["/a/x".into(), "/b/y".into()]), "/");
    }

    // ---- the rows of the fork's test_xcodebuild_xctestrun.py (written before the code there): the .xctestrun of a
    // tvOS / watchOS / visionOS simulator build, sweetpad's settings stubbed, the products made here

    struct Rig {
        root: PathBuf,
    }

    impl Rig {
        fn new(tag: &str) -> Rig {
            let root = std::env::temp_dir().join(format!("x86sim-xctr-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            Rig { root }
        }

        fn bundle(p: &Path, bid: Option<&str>) {
            std::fs::create_dir_all(p).unwrap();
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            let d: Dictionary = [("CFBundleIdentifier".to_string(), s(bid.unwrap_or(&stem)))].into_iter().collect();
            write_plist(&p.join("Info.plist"), &Value::Dictionary(d)).unwrap();
        }

        fn full(b: &Path, apps: &[&str]) {
            for app in apps {
                Rig::bundle(&b.join(app), Some(&format!("com.example.{}", app.trim_end_matches(".app"))));
            }
            Rig::bundle(&b.join("App.app/PlugIns/U.xctest"), None);
            Rig::bundle(&b.join("L.xctest"), None);
            Rig::bundle(&b.join("UI-Runner.app"), Some("com.example.UI.xctrunner"));
            Rig::bundle(&b.join("UI-Runner.app/PlugIns/UI.xctest"), None);
        }

        /// (the file, its targets by name)
        fn run(&self, sdk: &str, st: &[(&str, &str, &str)], make: impl Fn(&Path)) -> (Option<PathBuf>, HashMap<String, Dictionary>) {
            let built = self.root.join("Build/Products").join(format!("Debug-{sdk}"));
            std::fs::create_dir_all(&built).unwrap();
            make(&built);
            let scheme: IndexMap<String, J> = [("BUILT_PRODUCTS_DIR", built.display().to_string()), ("CONFIGURATION", "Debug".into()), ("EFFECTIVE_PLATFORM_NAME", format!("-{sdk}"))]
                .into_iter()
                .map(|(k, v)| (k.to_string(), J::String(v)))
                .collect();
            let settings = |t: Option<&str>| -> IndexMap<String, IndexMap<String, J>> {
                match t {
                    None => [("App".to_string(), scheme.clone())].into_iter().collect(),
                    Some(t) => st.iter().filter(|x| x.0 == t).map(|x| (t.to_string(), [(x.1.to_string(), J::String(x.2.into()))].into_iter().collect())).collect(),
                }
            };
            let argv: Vec<String> = ["-project", &self.root.join("Demo.xcodeproj").display().to_string(), "-scheme", "Demo", "-sdk", sdk, "build-for-testing"].iter().map(|x| x.to_string()).collect();
            let a = super::super::args::parse(&argv).unwrap();
            let out = write_other_platform(&a, None, &settings).unwrap();
            let ts = out
                .as_ref()
                .map(|o| {
                    let d = read_dict(o).unwrap();
                    let c = d["TestConfigurations"].as_array().unwrap()[0].as_dictionary().unwrap().clone();
                    c["TestTargets"].as_array().unwrap().iter().map(|t| t.as_dictionary().unwrap().clone()).map(|t| (get_str(&t, "BlueprintName").to_string(), t)).collect()
                })
                .unwrap_or_default();
            (out, ts)
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const ST: &[(&str, &str, &str)] = &[("UI", "TEST_TARGET_NAME", "App"), ("App", "FULL_PRODUCT_NAME", "App.app")];

    #[test]
    fn row1_logic_row2_hosted() {
        let r = Rig::new("r12");
        let (_, t) = r.run("watchsimulator", ST, |b| Rig::full(b, &["App.app"]));
        let l = &t["L"];
        assert_eq!(get_str(l, "TestHostPath"), "__PLATFORMS__/WatchSimulator.platform/Developer/Library/Xcode/Agents/xctest");
        assert_eq!(get_str(l, "TestBundlePath"), "__TESTROOT__/Debug-watchsimulator/L.xctest");
        assert_eq!(get_str(l["TestingEnvironmentVariables"].as_dictionary().unwrap(), "DYLD_INSERT_LIBRARIES"), RPAC);
        assert!(!l.contains_key("IsUITestBundle"));
        let u = &t["U"];
        assert_eq!(u["IsAppHostedTestBundle"], Value::Boolean(true));
        assert_eq!(get_str(u, "TestHostPath"), "__TESTROOT__/Debug-watchsimulator/App.app");
        assert_eq!(get_str(u, "TestHostBundleIdentifier"), "com.example.App");
        assert_eq!(get_str(u, "TestBundlePath"), "__TESTHOST__/PlugIns/U.xctest");
        assert!(get_str(u["TestingEnvironmentVariables"].as_dictionary().unwrap(), "DYLD_INSERT_LIBRARIES").contains("libXCTestBundleInject.dylib"));
    }

    #[test]
    fn row3_ui_row4_one_app() {
        let r = Rig::new("r3");
        let (_, t) = r.run("watchsimulator", ST, |b| Rig::full(b, &["Aaa.app", "App.app"]));
        let ui = &t["UI"];
        assert!(ui["IsUITestBundle"] == Value::Boolean(true) && ui["IsXCTRunnerHostedTestBundle"] == Value::Boolean(true));
        assert_eq!(get_str(ui, "TestHostPath"), "__TESTROOT__/Debug-watchsimulator/UI-Runner.app");
        assert_eq!(get_str(ui, "TestHostBundleIdentifier"), "com.example.UI.xctrunner");
        assert_eq!(get_str(ui, "UITargetAppPath"), "__TESTROOT__/Debug-watchsimulator/App.app");
        let r = Rig::new("r4");
        let (_, t) = r.run("watchsimulator", &[], |b| Rig::full(b, &["App.app"]));
        assert_eq!(get_str(&t["UI"], "UITargetAppPath"), "__TESTROOT__/Debug-watchsimulator/App.app");
    }

    #[test]
    fn row5_two_apps_no_target() {
        let r = Rig::new("r5");
        let (_, t) = r.run("watchsimulator", &[], |b| Rig::full(b, &["App.app", "Other.app"]));
        assert!(!t.contains_key("UI") && t.contains_key("U") && t.contains_key("L"));
    }

    #[test]
    fn row6_platforms() {
        for (sdk, plat) in [("appletvsimulator", "AppleTVSimulator"), ("xrsimulator", "XRSimulator")] {
            let r = Rig::new(sdk);
            let (out, t) = r.run(sdk, &[], |b| Rig::full(b, &["App.app"]));
            let out = out.unwrap();
            assert_eq!(out.file_name().unwrap().to_string_lossy(), format!("Demo-Debug-{sdk}.xctestrun"));
            assert_eq!(out.parent().unwrap(), r.root.join("Build/Products"));
            assert!(get_str(&t["L"], "TestHostPath").starts_with(&format!("__PLATFORMS__/{plat}.platform/")));
            assert!(get_str(t["UI"]["TestingEnvironmentVariables"].as_dictionary().unwrap(), "DYLD_FRAMEWORK_PATH").contains(&format!("{plat}.platform")));
        }
    }

    #[test]
    fn row7_nothing_built() {
        let r = Rig::new("r7");
        let (out, _) = r.run("watchsimulator", &[], |b| Rig::bundle(&b.join("App.app"), None));
        assert!(out.is_none());
    }
}
