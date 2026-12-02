//! MCP over HTTP at /mcp (Streamable HTTP, MCP 2025-06-18): the same tools as `x86sim mcp` (stdio) for an agent on
//! another machine, through the server's tunnels (tailscale serve / funnel, cloudflared) or the LAN.
//!
//! Each MCP session is its own x86sim-mcp process (its stdio bridged here), started by `initialize` and named by the
//! `Mcp-Session-Id` header: pool leases (phone_take) end with the session, as they do with a stdio client. A session
//! ends on DELETE, after IDLE without a request, when its token is revoked or expires, or when the server stops.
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

struct Session {
    grant: Grant,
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
            let x = Arc::new(Session { grant: g.clone(), pid: p.child.id(), proc: Mutex::new(p), last: Mutex::new(Instant::now()) });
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
    std::thread::spawn(move || {
        let mut p = worker.proc.lock().unwrap();
        let mut out = vec![];
        for m in &msgs {
            match p.send(m) {
                Ok(Some(v)) => out.push(v),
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
