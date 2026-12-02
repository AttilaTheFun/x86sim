//! MCP over HTTP at /mcp (Streamable HTTP, MCP 2025-06-18): the same tools as `x86sim mcp` (stdio) for an agent on
//! another machine, through the server's tunnels (tailscale serve / funnel, cloudflared) or the LAN.
//!
//! Each MCP session is its own x86sim-mcp process (its stdio bridged here), started by `initialize` and named by the
//! `Mcp-Session-Id` header: pool leases (phone_take) end with the session, as they do with a stdio client. A session
//! ends on DELETE, after IDLE without a request, when its token is revoked or expires, or when the server stops.
//!
//! Files: a tool's answer names files on this machine (sim_record_video's MP4, sim_screenshot's PNG, profile_stop's
//! profile, sim_diagnose's archive, xctest_run's .xcresult): each gets a download link in the answer (GET
//! /mcp/files/<capability>/<name>, a folder as .tar.gz, for FILE_TTL while the session lives), so an agent elsewhere
//! can fetch it. The other way, the tool file_upload_url (only over HTTP) gives an upload URL (PUT or POST
//! /mcp/upload/<capability>, once) and the path the file will have here, for the tools that take a path
//! (sim_addmedia, sim_documents, app_install, xctest_run, ...). The capability in the URL is the key: no header.
//!
//! Access: the tools act on this machine as its user (files, builds, installs), so only the server's owner (the main
//! control token, or the user's own local client) and agent links (`x86sim serve link --agent`: their own expiring,
//! revocable token, every device) get in; view and control links don't. The token comes as `Authorization: Bearer`
//! (or `?t=`), never from the browser cookie, and a request carrying an Origin other than its own Host is refused (a
//! web page can't drive it, DNS rebinding included).
use super::server::{Grant, Req, Server};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// A session without a request for this long ends (its leases with it)
const IDLE: Duration = Duration::from_secs(30 * 60);
/// Sessions at a time (each is a process)
const MAX_SESSIONS: usize = 16;
/// An SSE comment this often while a tool runs: a tunnel's proxy closes a quiet response (cloudflared after 100 s)
const KEEPALIVE: Duration = Duration::from_secs(15);

/// How long a download or upload link works (and never past its session)
const FILE_TTL: Duration = Duration::from_secs(3600);
/// Download links in one answer at most
const MAX_LINKS: usize = 20;
/// Folders given as .tar.gz (bundles a tool writes); other folders are not offered
const BUNDLES: [&str; 7] = [".xcresult", ".app", ".xcarchive", ".dSYM", ".trace", ".appex", ".framework"];

/// The agent links' label (after the "link:" every link has)
pub const AGENT_LABEL: &str = "agent:";

struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    out: BufReader<ChildStdout>,
}

impl Proc {
    /// Ends the process: stdin closed (its loop ends and it lets its leases go), killed after 5 s
    fn end(&mut self) {
        self.stdin = None;
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// One message to the process; the answer when it is a request (it has an id): the process answers in order, one
    /// line each, and only to requests
    fn send(&mut self, msg: &Value) -> Result<Option<Value>, String> {
        let stdin = self.stdin.as_mut().ok_or("session ended")?;
        writeln!(stdin, "{msg}").and_then(|_| stdin.flush()).map_err(|e| format!("x86sim-mcp: {e}"))?;
        let Some(id) = msg.get("id").filter(|_| msg.get("method").is_some()) else { return Ok(None) };
        loop {
            let mut line = String::new();
            match self.out.read_line(&mut line) {
                Ok(0) | Err(_) => return Err("x86sim-mcp exited".into()),
                Ok(_) => {}
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v.get("id") == Some(id) {
                return Ok(Some(v));
            }
        }
    }
}

/// A file offered for download, or a path an upload may write once
struct FileEntry {
    path: std::path::PathBuf,
    expires: Instant,
    upload: bool,
}

struct Session {
    grant: Grant,
    /// download and upload capabilities of this session
    files: Mutex<HashMap<String, FileEntry>>,
    /// the process's pid, to end it while a call holds `proc`
    pid: u32,
    proc: Mutex<Proc>,
    last: Mutex<Instant>,
}

#[derive(Default)]
pub struct Sessions {
    map: Mutex<HashMap<String, Arc<Session>>>,
    reaper: std::sync::atomic::AtomicBool,
}

impl Sessions {
    /// Every session ended (the server stops)
    pub fn end_all(&self) {
        let all: Vec<_> = self.map.lock().unwrap().drain().map(|(_, s)| s).collect();
        for s in all {
            s.proc.lock().unwrap().end();
        }
    }

    pub fn count(&self) -> usize {
        self.map.lock().unwrap().len()
    }

    fn remove(&self, id: &str) -> Option<Arc<Session>> {
        self.map.lock().unwrap().remove(id)
    }
}

/// The x86sim-mcp binary: beside this one (AppImage, the repo's build), else the repo's release build
pub fn mcp_exe() -> std::path::PathBuf {
    if let Some(p) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("x86sim-mcp"))).filter(|p| p.is_file()) {
        return p;
    }
    crate::aot::repo_root().join("tools/launcher/target/release/x86sim-mcp")
}

/// May this grant use /mcp: the owner, or an agent link
pub fn allowed(g: &Grant) -> bool {
    g.role == super::Role::Control && (g.owner || g.agent)
}

fn spawn() -> Result<Proc, String> {
    let exe = mcp_exe();
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("starting {}: {e}", exe.display()))?;
    let stdin = child.stdin.take();
    let out = BufReader::new(child.stdout.take().ok_or("x86sim-mcp: no stdout")?);
    Ok(Proc { child, stdin, out })
}

fn status_line(code: u16) -> &'static str {
    match code {
        200 => "200 OK",
        202 => "202 Accepted",
        204 => "204 No Content",
        400 => "400 Bad Request",
        401 => "401 Unauthorized",
        403 => "403 Forbidden",
        404 => "404 Not Found",
        405 => "405 Method Not Allowed",
        406 => "406 Not Acceptable",
        415 => "415 Unsupported Media Type",
        429 => "429 Too Many Requests",
        _ => "500 Internal Server Error",
    }
}

fn reply(s: &mut TcpStream, code: u16, extra: &[(&str, String)], body: Option<&Value>) {
    let b = body.map(|v| v.to_string()).unwrap_or_default();
    let mut h = format!(
        "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n",
        status_line(code),
        b.len()
    );
    if body.is_some() {
        h.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("\r\n");
    let _ = s.write_all(h.as_bytes());
    let _ = s.write_all(b.as_bytes());
}

fn rpc_error(id: Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

/// A request's Origin, when it has one, is its own Host (a browser's same-origin request): anything else is a web page
/// elsewhere
fn origin_ok(req: &Req) -> bool {
    match req.headers.get("origin") {
        None => true,
        Some(o) => {
            let host = req.headers.get("host").map(String::as_str).unwrap_or("");
            o.strip_prefix("https://").or(o.strip_prefix("http://")).is_some_and(|oh| !host.is_empty() && oh.eq_ignore_ascii_case(host))
        }
    }
}

pub fn handle(srv: &Arc<Server>, mut s: TcpStream, mut req: Req) {
    // a file link: its capability is the key (an agent's curl sends no header)
    if req.path != "/mcp" {
        return files(srv, s, req);
    }
    if !origin_ok(&req) {
        return reply(&mut s, 403, &[], Some(&json!({"error": "Origin not allowed"})));
    }
    // the browser's cookie is not a way in here: an MCP client sends its token itself
    req.headers.remove("cookie");
    let Some(g) = srv.grant(&req) else {
        return reply(&mut s, 401, &[("WWW-Authenticate", "Bearer realm=\"x86sim\"".into())], Some(&json!({"error": "a token is needed: Authorization: Bearer <token> (x86sim serve link --agent)"})));
    };
    if !allowed(&g) {
        return reply(&mut s, 403, &[], Some(&json!({"error": "MCP needs the server's owner token or an agent link (x86sim serve link --agent); view and control links can't"})));
    }
    let sessions = &srv.mcp;
    if !sessions.reaper.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let srv = srv.clone();
        std::thread::spawn(move || reap(&srv));
    }
    let sid = req.headers.get("mcp-session-id").cloned();
    match req.method.as_str() {
        "DELETE" => {
            let Some(sid) = sid else { return reply(&mut s, 400, &[], Some(&json!({"error": "Mcp-Session-Id missing"}))) };
            let mine = sessions.map.lock().unwrap().get(&sid).is_some_and(|x| x.grant.token == g.token);
            if !mine {
                return reply(&mut s, 404, &[], Some(&json!({"error": "no such session"})));
            }
            if let Some(x) = sessions.remove(&sid) {
                x.proc.lock().unwrap().end();
            }
            reply(&mut s, 204, &[], None)
        }
        // no stream the server opens by itself: every answer comes with its request
        "GET" => reply(&mut s, 405, &[("Allow", "POST, DELETE".into())], None),
        "POST" => post(srv, s, &req, g, sid),
        _ => reply(&mut s, 405, &[("Allow", "POST, DELETE".into())], None),
    }
}

fn post(srv: &Arc<Server>, mut s: TcpStream, req: &Req, g: Grant, sid: Option<String>) {
    let sessions = &srv.mcp;
    if !req.headers.get("content-type").is_some_and(|c| c.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))) {
        return reply(&mut s, 415, &[], Some(&json!({"error": "Content-Type: application/json"})));
    }
    let body: Value = match serde_json::from_slice(&req.body) {
        Ok(v) => v,
        Err(e) => return reply(&mut s, 400, &[], Some(&rpc_error(Value::Null, -32700, &format!("parse error: {e}")))),
    };
    // a batch (MCP 2025-03-26) or one message
    let batch = body.is_array();
    let msgs: Vec<Value> = match body {
        Value::Array(a) if !a.is_empty() => a,
        Value::Array(_) => return reply(&mut s, 400, &[], Some(&rpc_error(Value::Null, -32600, "empty batch"))),
        v => vec![v],
    };
    let init = msgs.iter().any(|m| m["method"] == "initialize");
    let (sess, new_id) = match (sid, init) {
        (None, true) => {
            if msgs.len() > 1 {
                return reply(&mut s, 400, &[], Some(&rpc_error(Value::Null, -32600, "initialize goes alone")));
            }
            if sessions.count() >= MAX_SESSIONS {
                return reply(&mut s, 429, &[], Some(&json!({"error": format!("{MAX_SESSIONS} MCP sessions already: end one (DELETE /mcp) or wait")})));
            }
            let p = match spawn() {
                Ok(p) => p,
                Err(e) => return reply(&mut s, 500, &[], Some(&rpc_error(msgs[0]["id"].clone(), -32603, &e))),
            };
            let id = super::random_token();
            let x = Arc::new(Session { grant: g.clone(), files: Mutex::new(HashMap::new()), pid: p.child.id(), proc: Mutex::new(p), last: Mutex::new(Instant::now()) });
            sessions.map.lock().unwrap().insert(id.clone(), x.clone());
            eprintln!("x86sim serve: MCP session {} started ({})", &id[..6], who(&g));
            (x, Some(id))
        }
        (None, false) => return reply(&mut s, 400, &[], Some(&rpc_error(Value::Null, -32600, "Mcp-Session-Id missing: initialize first"))),
        (Some(_), true) => return reply(&mut s, 400, &[], Some(&rpc_error(Value::Null, -32600, "initialize starts a new session: send it without Mcp-Session-Id"))),
        (Some(id), false) => {
            let found = sessions.map.lock().unwrap().get(&id).cloned();
            // another token's session is as good as none (404: the client starts a new one)
            match found.filter(|x| x.grant.token == g.token) {
                Some(x) => (x, None),
                None => return reply(&mut s, 404, &[], Some(&rpc_error(Value::Null, -32001, "no such session (ended or expired): initialize again"))),
            }
        }
    };
    *sess.last.lock().unwrap() = Instant::now();
    let requests = msgs.iter().any(|m| m.get("method").is_some() && m.get("id").is_some());
    let mut extra = vec![];
    if let Some(id) = &new_id {
        extra.push(("Mcp-Session-Id", id.clone()));
    }
    if !requests {
        // notifications and responses only: handed over, nothing to answer
        let mut p = sess.proc.lock().unwrap();
        for m in &msgs {
            let _ = p.send(m);
        }
        drop(p);
        return reply(&mut s, 202, &extra, None);
    }
    // the answers come from a thread: this one keeps a tunnel's proxy from closing a quiet response
    let (tx, rx) = mpsc::channel::<Value>();
    let worker = sess.clone();
    let base = public_base(req);
    std::thread::spawn(move || {
        let mut p = worker.proc.lock().unwrap();
        let mut out = vec![];
        for m in &msgs {
            // file_upload_url is this bridge's own tool
            if m["method"] == "tools/call" && m["params"]["name"] == UPLOAD_TOOL {
                out.push(json!({"jsonrpc": "2.0", "id": m["id"], "result": upload_url(&worker, &base, &m["params"]["arguments"])}));
                continue;
            }
            let m = &default_paths(m);
            match p.send(m) {
                Ok(Some(mut v)) => {
                    if m["method"] == "tools/list" {
                        if let Some(t) = v["result"]["tools"].as_array_mut() {
                            for t in t.iter_mut().filter(|t| OUT_TOOLS.iter().any(|(n, _)| t["name"] == *n)) {
                                if let Some(r) = t["inputSchema"]["required"].as_array_mut() {
                                    r.retain(|x| x != "path");
                                }
                                let d = t["description"].as_str().unwrap_or("").to_string();
                                t["description"] = json!(format!("{d} path is optional here: without it the file goes to the x86Sim machine's scratch folder; the answer has a download link."));
                            }
                            t.push(upload_tool());
                        }
                    } else if m["method"] == "tools/call" {
                        offer_files(&worker, &base, &mut v["result"]);
                    }
                    out.push(v)
                }
                Ok(None) => {}
                Err(e) => out.push(rpc_error(m.get("id").cloned().unwrap_or(Value::Null), -32603, &e)),
            }
        }
        drop(p);
        *worker.last.lock().unwrap() = Instant::now();
        let _ = tx.send(if batch { Value::Array(out) } else { out.into_iter().next().unwrap_or(Value::Null) });
    });
    let sse = req.headers.get("accept").is_some_and(|a| a.contains("text/event-stream"));
    if !sse {
        let v = rx.recv().unwrap_or_else(|_| rpc_error(Value::Null, -32603, "x86sim-mcp went away"));
        return reply(&mut s, 200, &extra, Some(&v));
    }
    let mut h = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\nX-Accel-Buffering: no\r\nX-Content-Type-Options: nosniff\r\n".to_string();
    for (k, v) in &extra {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("\r\n");
    if s.write_all(h.as_bytes()).is_err() {
        return;
    }
    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
    loop {
        match rx.recv_timeout(KEEPALIVE) {
            Ok(v) => {
                let _ = s.write_all(format!("event: message\ndata: {v}\n\n").as_bytes());
                break;
            }
            // the client went away: the call still finishes (its answer is dropped), the session stays
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if s.write_all(b": keepalive\n\n").is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = s.flush();
}

fn who(g: &Grant) -> String {
    match &g.token {
        None => "local".into(),
        Some(t) if g.owner => format!("owner token {}…", &t[..6.min(t.len())]),
        Some(t) => format!("agent link {}…", &t[..6.min(t.len())]),
    }
}

/// Ends sessions idle for IDLE and those whose token no longer works (revoked, expired)
fn reap(srv: &Arc<Server>) {
    loop {
        std::thread::sleep(Duration::from_secs(20));
        let gone: Vec<(String, Arc<Session>)> = {
            let mut m = srv.mcp.map.lock().unwrap();
            let ids: Vec<String> = m
                .iter()
                .filter(|(_, x)| (x.last.lock().unwrap().elapsed() > IDLE && x.proc.try_lock().is_ok()) || !srv.still_valid(&x.grant))
                .map(|(k, _)| k.clone())
                .collect();
            ids.into_iter().filter_map(|k| m.remove(&k).map(|x| (k, x))).collect()
        };
        for (id, x) in gone {
            eprintln!("x86sim serve: MCP session {} ended (idle or its token went away)", &id[..6]);
            // a revoked token's call in progress: its process (our child, by its pid) ends under it, and is reaped
            // once the call gives `proc` back
            let ended = x.proc.try_lock().map(|mut p| p.end()).is_ok();
            if !ended {
                unsafe { libc::kill(x.pid as i32, libc::SIGKILL) };
                std::thread::spawn(move || x.proc.lock().unwrap().end());
            }
        }
    }
}

// ---- files: download links for what a tool wrote, upload URLs for what a tool reads ----

const UPLOAD_TOOL: &str = "file_upload_url";

/// Tools that write a file at `path` (required on stdio) and its extension: over HTTP the path is ours to pick
const OUT_TOOLS: [(&str, &str); 2] = [("sim_screenshot", "png"), ("sim_record_video", "mp4")];

/// A tools/call of an OUT_TOOLS tool without a path gets one in the scratch dir (sim_record_video: when it records,
/// not for stop / status)
fn default_paths(m: &Value) -> Value {
    let name = m["params"]["name"].as_str().unwrap_or("");
    let Some((_, ext)) = OUT_TOOLS.iter().find(|(n, _)| *n == name).filter(|_| m["method"] == "tools/call") else { return m.clone() };
    let a = &m["params"]["arguments"];
    let records = name != "sim_record_video" || matches!(a["action"].as_str(), None | Some("start"));
    if !records || a["path"].as_str().is_some_and(|p| !p.is_empty()) {
        return m.clone();
    }
    let phone: String = a["phone"].as_str().unwrap_or("device").chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let path = crate::aot::scratch().join("mcp-out").join(format!("{phone}-{}-{}.{ext}", super::now_s(), &super::random_token()[..6]));
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut m = m.clone();
    if !m["params"]["arguments"].is_object() {
        m["params"]["arguments"] = json!({});
    }
    m["params"]["arguments"]["path"] = json!(path);
    m
}

fn upload_tool() -> Value {
    json!({"name": UPLOAD_TOOL, "description": "Send a file from your machine to the x86Sim machine (this server is remote): answers a one-time upload URL and the path the file will have there. Upload with `curl -T <file> '<url>'` (PUT; POST with the file as the body works too; up to 8 GB), then pass the path to the tool that takes a file (app_install, sim_addmedia, sim_documents, xctest_run, ...). The URL works for 1 hour. Files the other tools write there (videos, screenshots, profiles, diagnostics, test results) come with download links in their answers.",
           "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "the file's name, with its extension (e.g. MyApp.ipa, clip.mp4)"}}, "required": ["name"]}})
}

/// The address the agent reached us at (a tunnel's https host, or the listen address)
fn public_base(req: &Req) -> String {
    let host = req.headers.get("host").cloned().unwrap_or_else(|| req.local.to_string());
    let https = req.headers.get("x-forwarded-proto").is_some_and(|p| p.eq_ignore_ascii_case("https"))
        || ["cf-ray", "tailscale-user-login", "tailscale-funnel-request"].iter().any(|h| req.headers.contains_key(*h))
        || super::server::host_is_ts_net(&host);
    format!("{}://{host}", if https { "https" } else { "http" })
}

fn upload_url(sess: &Session, base: &str, a: &Value) -> Value {
    let name = a["name"].as_str().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
    if name.is_empty() || name.starts_with('.') || name.contains('\0') || name.contains('\\') {
        return json!({"content": [{"type": "text", "text": "name: the file's name with its extension (no folders)"}], "isError": true});
    }
    let path = crate::aot::scratch().join(format!("mcp-upload-{}", &super::random_token()[..12])).join(&name);
    let cap = super::random_token();
    sess.files.lock().unwrap().insert(cap.clone(), FileEntry { path: path.clone(), expires: Instant::now() + FILE_TTL, upload: true });
    let url = format!("{base}/mcp/upload/{cap}/{}", super::server::pct_encode(&name));
    let v = json!({"url": url, "path": path, "curl": format!("curl -fsS -T '{}' '{url}'", name), "expires_s": FILE_TTL.as_secs()});
    json!({"content": [{"type": "text", "text": format!("Upload with:\n  curl -fsS -T <your file> '{url}'\nThen use this path on the x86Sim machine:\n  {}", path.display())}], "structuredContent": v})
}

/// Absolute paths named in a tool's answer: its structured answer's strings, and path-like words of its text
fn paths_in(result: &Value) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) if s.starts_with('/') && !s.contains('\n') => out.push(s.clone()),
            Value::String(s) if s.starts_with("file:///") => out.push(super::server::pct_decode_path(&s[7..])),
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    walk(&result["structuredContent"], &mut out);
    for c in result["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "text") {
        let t = c["text"].as_str().unwrap_or("");
        // a JSON answer's text is its structured answer again; else words that start with /
        match serde_json::from_str::<Value>(t) {
            Ok(v) if v.is_object() || v.is_array() => walk(&v, &mut out),
            _ => {
                for w in t.split(|c: char| c.is_whitespace() || "\"'<>|,;()[]{}`".contains(c)) {
                    let w = w.trim_end_matches(['.', ':']);
                    if w.len() > 1 && w.starts_with('/') {
                        out.push(w.to_string());
                    }
                }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// What may be downloaded: a file, or a bundle folder; never /proc, /sys, /dev
fn offerable(p: &std::path::Path) -> Option<(bool, u64)> {
    if ["/proc", "/sys", "/dev", "/run"].iter().any(|r| p.starts_with(r)) {
        return None;
    }
    let m = std::fs::metadata(p).ok()?;
    if m.is_file() {
        return Some((false, m.len()));
    }
    let n = p.file_name()?.to_string_lossy().to_string();
    (m.is_dir() && BUNDLES.iter().any(|b| n.ends_with(b))).then_some((true, 0))
}

/// The answer gains a download link for each file it names (text, and `downloads` in its structured answer)
fn offer_files(sess: &Session, base: &str, result: &mut Value) {
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let mut links = vec![];
    for p in paths_in(result) {
        if links.len() >= MAX_LINKS {
            break;
        }
        let path = std::path::PathBuf::from(&p);
        let Some((dir, size)) = offerable(&path) else { continue };
        let mut name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if dir {
            name.push_str(".tar.gz");
        }
        let cap = super::random_token();
        sess.files.lock().unwrap().insert(cap.clone(), FileEntry { path: path.clone(), expires: Instant::now() + FILE_TTL, upload: false });
        let url = format!("{base}/mcp/files/{cap}/{}", super::server::pct_encode(&name));
        links.push(json!({"path": p, "url": url, "size": if dir { Value::Null } else { json!(size) }, "folder": dir}));
    }
    if links.is_empty() {
        return;
    }
    let mut t = String::from("Files on the x86Sim machine, to download (curl -fsSLO <url>; links work for 1 hour; a folder comes as .tar.gz):");
    for l in &links {
        t.push_str(&format!("\n  {}\n    {}", l["path"].as_str().unwrap_or(""), l["url"].as_str().unwrap_or("")));
    }
    if let Some(c) = result["content"].as_array_mut() {
        c.push(json!({"type": "text", "text": t}));
    }
    if let Some(o) = result["structuredContent"].as_object_mut() {
        o.insert("downloads".into(), Value::Array(links));
    }
}

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "json" => "application/json",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "txt" | "log" | "ips" | "crash" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The session and entry behind a capability (a session whose token still works; the entry not expired)
fn find(srv: &Arc<Server>, cap: &str, upload: bool) -> Option<(Arc<Session>, std::path::PathBuf)> {
    let m = srv.mcp.map.lock().unwrap();
    for x in m.values() {
        let mut f = x.files.lock().unwrap();
        f.retain(|_, e| e.expires > Instant::now());
        if let Some(e) = f.get(cap).filter(|e| e.upload == upload) {
            if srv.still_valid(&x.grant) {
                return Some((x.clone(), e.path.clone()));
            }
        }
    }
    None
}

/// GET /mcp/files/<cap>/<name>, PUT or POST /mcp/upload/<cap>/<name>
fn files(srv: &Arc<Server>, mut s: TcpStream, req: Req) {
    let seg: Vec<&str> = req.path.trim_matches('/').split('/').collect();
    let (kind, cap) = match seg.as_slice() {
        ["mcp", k @ ("files" | "upload"), cap, ..] => (*k, cap.to_string()),
        _ => return reply(&mut s, 404, &[], Some(&json!({"error": "not found"}))),
    };
    let not_found = |s: &mut TcpStream| reply(s, 404, &[], Some(&json!({"error": "no such file link (expired, used, or its session ended)"})));
    match (kind, req.method.as_str()) {
        ("files", "GET" | "HEAD") => {
            let Some((_, path)) = find(srv, &cap, false) else { return not_found(&mut s) };
            let Some((dir, size)) = offerable(&path) else { return not_found(&mut s) };
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
            let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
            let head = req.method == "HEAD";
            let disp = |n: &str| format!("attachment; filename=\"{}\"", n.replace(['"', '\\', '\r', '\n'], "_"));
            if !dir {
                let Ok(mut f) = std::fs::File::open(&path) else { return not_found(&mut s) };
                let h = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {size}\r\nContent-Disposition: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\r\n",
                    mime(&name),
                    disp(&name)
                );
                if s.write_all(h.as_bytes()).is_ok() && !head {
                    let _ = std::io::copy(&mut f, &mut s);
                }
                return;
            }
            // a bundle folder: tar's gzip stream as it comes (no length: the connection's end ends it)
            let tgz = format!("{name}.tar.gz");
            let h = format!("HTTP/1.1 200 OK\r\nContent-Type: application/gzip\r\nContent-Disposition: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\r\n", disp(&tgz));
            if s.write_all(h.as_bytes()).is_err() || head {
                return;
            }
            let parent = path.parent().unwrap_or(std::path::Path::new("/"));
            let Ok(mut tar) = Command::new("tar").arg("-C").arg(parent).arg("-czf").arg("-").arg("--").arg(&name).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return };
            let ok = tar.stdout.take().map(|mut o| std::io::copy(&mut o, &mut s).is_ok()).unwrap_or(false);
            if !ok {
                // the client went away: our own tar child, by its pid
                let _ = tar.kill();
            }
            let _ = tar.wait();
        }
        ("upload", "PUT" | "POST") => {
            let Some((sess, path)) = find(srv, &cap, true) else { return not_found(&mut s) };
            // once: the link is spent before the body is read
            sess.files.lock().unwrap().remove(&cap);
            let len = if req.big > 0 { req.big } else { req.body.len() };
            if !req.headers.contains_key("content-length") {
                return reply(&mut s, 400, &[], Some(&json!({"error": "Content-Length needed (curl -T sends it)"})));
            }
            let r = (|| -> std::io::Result<u64> {
                if let Some(d) = path.parent() {
                    std::fs::create_dir_all(d)?;
                }
                let mut f = std::fs::File::create(&path)?;
                f.write_all(&req.body)?;
                let mut left = len.saturating_sub(req.body.len());
                let end = Instant::now() + Duration::from_secs(30 * 60);
                let mut buf = vec![0u8; 1 << 20];
                while left > 0 {
                    let n = std::io::Read::read(&mut super::server::Deadline { s: &s, end }, &mut buf[..left.min(1 << 20)])?;
                    if n == 0 {
                        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the upload ended early"));
                    }
                    f.write_all(&buf[..n])?;
                    left -= n;
                }
                Ok(len as u64)
            })();
            match r {
                Ok(n) => {
                    eprintln!("x86sim serve: MCP upload {} ({n} bytes)", path.display());
                    reply(&mut s, 200, &[], Some(&json!({"path": path, "size": n})))
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&path);
                    reply(&mut s, 400, &[], Some(&json!({"error": format!("upload: {e}")})))
                }
            }
        }
        _ => reply(&mut s, 405, &[("Allow", if kind == "files" { "GET, HEAD" } else { "PUT, POST" }.into())], None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_in_answers() {
        let r = json!({"content": [{"type": "text", "text": "saved to /tmp/a b/x.png\nrecording: /home/u/v.mp4, 3 s."}], "structuredContent": {"path": "/s/one.mp4", "n": [{"p": "/s/two"}], "u": "file:///s/three%20x"}});
        let mut p = paths_in(&r);
        p.sort();
        assert_eq!(p, ["/home/u/v.mp4", "/s/one.mp4", "/s/three x", "/s/two", "/tmp/a"]);
        assert!(offerable(std::path::Path::new("/proc/self/status")).is_none());
        assert!(offerable(std::path::Path::new("/usr")).is_none());
        let d = std::env::temp_dir().join(format!("x86sim-t-{}.xcresult", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(offerable(&d), Some((true, 0)));
        let _ = std::fs::remove_dir(&d);
    }
}
