//! mDNSResponder stand-in (`x86sim-ctl mdnsresponder SOCKET`, boot-a64.sh): every process's libsystem_dnssd talks to
//! /var/run/mDNSResponder, linked to SOCKET, as the simulator talks to the Mac's daemon. Protocol: Apple's
//! mDNSShared/dnssd_ipc.h, VERSION 1: a 28-byte big-endian header (version, datalen, ipc_flags, op, client_context[8]
//! echoed raw, reg_index) and data. A request's 4-byte error code goes back on its connection, or on the socketpair end
//! a subordinate request (shared connection, record operations) sent with SCM_RIGHTS (its data then starts with an
//! empty control path). Replies: header with the reply op, then flags, interface, error and the operation's fields.
//! Answered: GetAddrInfo and QueryRecord (real DNS, services::dns; /etc/hosts as a fallback), GetProperty, GetPID, and
//! Bonjour on the device itself (no multicast DNS): registered services are found by Browse, Resolve and QueryRecord
//! SRV/TXT, the registering host's "<hostname>.local." is loopback. Record operations, Reconfirm, SetDomain, NAT port
//! mapping (unsupported) and EnumerateDomains ("local.") are accepted. X86SIM_MDNS_LOG=1 logs every request.
use super::dns::{self, Lookup, Record};
use super::hms;
use std::collections::HashSet;
use std::io::Write;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const VERSION: u32 = 1;
const IPC_FLAGS_NOREPLY: u32 = 1;
const IPC_FLAGS_NOERRSD: u32 = 4;
const CONNECTION: u32 = 1;
const REG_RECORD: u32 = 2;
const REMOVE_RECORD: u32 = 3;
const ENUMERATION: u32 = 4;
const REG_SERVICE: u32 = 5;
const BROWSE: u32 = 6;
const RESOLVE: u32 = 7;
const QUERY: u32 = 8;
const RECONFIRM: u32 = 9;
const ADD_RECORD: u32 = 10;
const UPDATE_RECORD: u32 = 11;
const SETDOMAIN: u32 = 12;
const GETPROPERTY: u32 = 13;
const PORT_MAPPING: u32 = 14;
const ADDRINFO: u32 = 15;
const GETPID: u32 = 17;
const RELEASE: u32 = 18;
const CONNECTION_DELEGATE: u32 = 19;
const CANCEL: u32 = 63;
fn reply_op(op: u32) -> u32 {
    match op {
        ENUMERATION => 64,
        REG_SERVICE => 65,
        BROWSE => 66,
        RESOLVE => 67,
        QUERY => 68,
        REG_RECORD => 69,
        GETPROPERTY => 70,
        PORT_MAPPING => 71,
        ADDRINFO => 72,
        _ => 0,
    }
}
const F_ADD: u32 = 0x2;
const F_DEFAULT: u32 = 0x4;
const F_RETURN_INTERMEDIATES: u32 = 0x1000;
const F_TIMEOUT: u32 = 0x10000;
const ERR_NONE: i32 = 0;
const ERR_NOSUCHNAME: i32 = -65538;
const ERR_BADPARAM: i32 = -65540;
const ERR_NOSUCHRECORD: i32 = -65554;
const ERR_NATPM_UNSUPPORTED: i32 = -65564;
const T_A: u16 = 1;
const T_AAAA: u16 = 28;
const T_CNAME: u16 = 5;
const T_TXT: u16 = 16;
const T_SRV: u16 = 33;
/// mDNSResponder's probing before a registration is answered
const REG_PROBE: Duration = Duration::from_millis(750);

fn logging() -> bool {
    static L: OnceLock<bool> = OnceLock::new();
    *L.get_or_init(|| std::env::var("X86SIM_MDNS_LOG").as_deref() == Ok("1"))
}

macro_rules! log {
    ($($a:expr),* $(,)?) => {
        if logging() {
            let parts: Vec<String> = vec![$($a.to_string()),*];
            eprintln!("{} {}", hms(), parts.join(" "));
        }
    };
}

/// The Linux interface of the IPv4 default route (answers carry the interface they came in on, as the real daemon's
/// do). Darling's interface list (NET_RT_IFLIST, getifaddrs) is Linux's, so the index means the same.
pub fn default_ifindex() -> u32 {
    let Ok(t) = std::fs::read_to_string("/proc/net/route") else { return 0 };
    for line in t.lines().skip(1) {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() > 3 && p[1] == "00000000" && u32::from_str_radix(p[3], 16).is_ok_and(|f| f & 2 != 0) {
            let Ok(c) = std::ffi::CString::new(p[0]) else { return 0 };
            // SAFETY: c is a valid NUL-terminated name
            return unsafe { libc::if_nametoindex(c.as_ptr()) };
        }
    }
    0
}

#[derive(Debug)]
struct Short;

/// Big-endian field reader over a request's data (dnssd_ipc.c's get_* functions)
struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Result<u32, Short> {
        let b = self.d.get(self.p..self.p + 4).ok_or(Short)?;
        self.p += 4;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u16(&mut self) -> Result<u16, Short> {
        let b = self.d.get(self.p..self.p + 2).ok_or(Short)?;
        self.p += 2;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn raw(&mut self, n: usize) -> Vec<u8> {
        let a = self.p.min(self.d.len());
        let v = self.d[a..(self.p + n).min(self.d.len())].to_vec();
        self.p += n;
        v
    }
    fn string(&mut self) -> Result<String, Short> {
        let rest = self.d.get(self.p..).ok_or(Short)?;
        let e = rest.iter().position(|&b| b == 0).ok_or(Short)?;
        let v = String::from_utf8_lossy(&rest[..e]).into_owned();
        self.p += e + 1;
        Ok(v)
    }
}

fn s(v: &str) -> Vec<u8> {
    let mut b = v.as_bytes().to_vec();
    b.push(0);
    b
}

/// "_x._tcp" / "_x._tcp." -> "_x._tcp." (lower case: DNS names compare case-insensitively; subtypes ignored)
pub fn norm_type(regtype: &str) -> String {
    let t = regtype.split(',').next().unwrap_or("").to_lowercase();
    if t.ends_with('.') { t } else { t + "." }
}

pub fn norm_domain(domain: &str) -> String {
    let d = if domain.is_empty() { "local.".to_string() } else { domain.to_lowercase() };
    if d.ends_with('.') { d } else { d + "." }
}

/// DNSServiceConstructFullName's escaping of a service instance name
pub fn escape_label(name: &str) -> String {
    name.chars().flat_map(|c| if c == '.' || c == '\\' { vec!['\\', c] } else { vec![c] }).collect()
}

fn wire_name(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.trim_end_matches('.').split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

fn hostname() -> String {
    let mut b = [0u8; 256];
    // SAFETY: b is a writable buffer of the given size
    unsafe { libc::gethostname(b.as_mut_ptr() as *mut libc::c_char, b.len()) };
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}

fn short_host() -> String {
    hostname().split('.').next().unwrap_or("").to_string()
}

fn local_host() -> String {
    short_host() + ".local."
}

type Ctx = [u8; 8];
type Key = (u64, Ctx);

#[derive(Clone, Debug)]
struct Reg {
    name: String,
    rtype: String,
    domain: String,
    host: String,
    port: Vec<u8>,
    txt: Vec<u8>,
    ifindex: u32,
    live: bool,
}

/// A client connection (the write side; its reader runs on its own thread)
pub struct Conn {
    id: u64,
    sock: Mutex<UnixStream>,
    cancelled: Mutex<HashSet<Ctx>>,
    closed: AtomicBool,
}

impl Conn {
    fn send(&self, data: &[u8]) -> bool {
        self.sock.lock().unwrap().write_all(data).is_ok()
    }

    fn reply(&self, op: u32, ctx: &Ctx, flags: u32, ifindex: u32, err: i32, body: &[u8]) {
        if self.closed.load(Ordering::SeqCst) || self.cancelled.lock().unwrap().contains(ctx) {
            return;
        }
        let mut payload = Vec::with_capacity(12 + body.len());
        payload.extend_from_slice(&flags.to_be_bytes());
        payload.extend_from_slice(&ifindex.to_be_bytes());
        payload.extend_from_slice(&err.to_be_bytes());
        payload.extend_from_slice(body);
        let mut m = Vec::with_capacity(28 + payload.len());
        for v in [VERSION, payload.len() as u32, 0, op] {
            m.extend_from_slice(&v.to_be_bytes());
        }
        m.extend_from_slice(ctx);
        m.extend_from_slice(&0u32.to_be_bytes());
        m.extend_from_slice(&payload);
        self.send(&m);
    }
}

#[derive(Default)]
struct Registry {
    regs: Vec<(Key, Reg)>,
    browses: Vec<(Key, (String, String), Arc<Conn>)>,
}

/// The daemon: Bonjour on this device (registrations and browses of every client connection)
pub struct Server {
    ifindex: u32,
    reg: Mutex<Registry>,
    next: AtomicU64,
}

fn browse_body(r: &Reg) -> Vec<u8> {
    [s(&r.name), s(&r.rtype), s(&r.domain)].concat()
}

impl Server {
    fn notify(&self, rg: &Registry, reg: &Reg, add: bool) {
        for (k, (t, d), conn) in &rg.browses {
            if *t == reg.rtype && *d == reg.domain {
                conn.reply(reply_op(BROWSE), &k.1, if add { F_ADD } else { 0 }, if reg.ifindex != 0 { reg.ifindex } else { self.ifindex }, ERR_NONE, &browse_body(reg));
            }
        }
    }

    fn register(self: &Arc<Self>, conn: &Arc<Conn>, ctx: Ctx, reg: Reg) {
        let key = (conn.id, ctx);
        {
            let mut rg = self.reg.lock().unwrap();
            match rg.regs.iter_mut().find(|r| r.0 == key) {
                Some(r) => r.1 = reg,
                None => rg.regs.push((key, reg)),
            }
        }
        // browsers hear of it once it would have been probed, as with the real daemon
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(REG_PROBE);
            let mut rg = me.reg.lock().unwrap();
            let Some(i) = rg.regs.iter().position(|r| r.0 == key) else { return };
            rg.regs[i].1.live = true;
            let reg = rg.regs[i].1.clone();
            me.notify(&rg, &reg, true);
        });
    }

    fn browse(&self, conn: &Arc<Conn>, ctx: Ctx, regtype: String, domain: String) {
        let mut rg = self.reg.lock().unwrap();
        let key = (conn.id, ctx);
        match rg.browses.iter_mut().find(|b| b.0 == key) {
            Some(b) => b.1 = (regtype.clone(), domain.clone()),
            None => rg.browses.push((key, (regtype.clone(), domain.clone()), conn.clone())),
        }
        for (_, reg) in &rg.regs {
            if reg.live && reg.rtype == regtype && reg.domain == domain {
                conn.reply(reply_op(BROWSE), &ctx, F_ADD, if reg.ifindex != 0 { reg.ifindex } else { self.ifindex }, ERR_NONE, &browse_body(reg));
            }
        }
    }

    /// a cancelled operation (ctx) or a closed connection (ctx None): its registrations go, browsers hear it
    fn forget(&self, conn: &Conn, ctx: Option<Ctx>) {
        let mut rg = self.reg.lock().unwrap();
        let hit = |k: &Key| k.0 == conn.id && ctx.is_none_or(|c| k.1 == c);
        let mut i = 0;
        while i < rg.regs.len() {
            if hit(&rg.regs[i].0) {
                let (_, reg) = rg.regs.remove(i);
                if reg.live {
                    self.notify(&rg, &reg, false);
                }
            } else {
                i += 1;
            }
        }
        rg.browses.retain(|b| !hit(&b.0));
    }

    fn find(&self, name: &str, regtype: &str, domain: &str) -> Option<Reg> {
        self.reg.lock().unwrap().regs.iter().map(|r| &r.1).find(|r| r.name == name && r.rtype == regtype && r.domain == domain).cloned()
    }

    fn local_hosts(&self) -> HashSet<String> {
        self.reg.lock().unwrap().regs.iter().map(|r| r.1.host.to_lowercase()).collect()
    }

    /// rdata list for SRV / TXT of a registered service's full name, A / AAAA of a registering host; None if the name
    /// is not ours
    fn local_records(&self, name: &str, rrtype: u16) -> Option<Vec<Vec<u8>>> {
        let n = if name.ends_with('.') { name.to_lowercase() } else { (name.to_string() + ".").to_lowercase() };
        let rg = self.reg.lock().unwrap();
        for (_, reg) in &rg.regs {
            let full = (escape_label(&reg.name) + "." + &reg.rtype + &reg.domain).to_lowercase();
            if n == full {
                return Some(match rrtype {
                    T_TXT => vec![reg.txt.clone()],
                    T_SRV => vec![[vec![0, 0, 0, 0], reg.port.clone(), wire_name(&reg.host)].concat()],
                    _ => Vec::new(),
                });
            }
            if n == reg.host.to_lowercase() {
                return Some(match rrtype {
                    T_A => vec![Ipv4Addr::LOCALHOST.octets().to_vec()],
                    T_AAAA => vec![Ipv6Addr::LOCALHOST.octets().to_vec()],
                    _ => Vec::new(),
                });
            }
        }
        None
    }
}

// ---- lookups (worker threads) ----

/// The host's resolver settings, read at the first lookup that needs them
fn conf() -> Option<&'static dns::Conf> {
    static C: OnceLock<Option<dns::Conf>> = OnceLock::new();
    C.get_or_init(|| std::fs::read_to_string("/etc/resolv.conf").ok().and_then(|t| dns::read_conf(&t))).as_ref()
}

/// [(owner, type, rdata, ttl)] for name/rrtype from the host's resolver, the CNAME chain first; [] if the name has no
/// such record; None if the name doesn't exist
fn lookup(name: &str, rrtype: u16) -> Option<Vec<Record>> {
    // (no resolver configuration: no records, so /etc/hosts still answers)
    let Some(c) = conf() else { return Some(Vec::new()) };
    match dns::resolve(c, name, rrtype) {
        Lookup::Records(r) => Some(r),
        Lookup::NxDomain => None,
    }
}

/// getaddrinfo(host, None, family, SOCK_STREAM)'s addresses: /etc/hosts, localhost and the like (nsswitch)
fn system_addrs(host: &str, v6: bool) -> Vec<Vec<u8>> {
    let Ok(c) = std::ffi::CString::new(host) else { return Vec::new() };
    // SAFETY: a zeroed addrinfo is a valid hints struct; getaddrinfo fills res, freed below
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_family = if v6 { libc::AF_INET6 } else { libc::AF_INET };
    hints.ai_socktype = libc::SOCK_STREAM;
    let mut res: *mut libc::addrinfo = std::ptr::null_mut();
    if unsafe { libc::getaddrinfo(c.as_ptr(), std::ptr::null(), &hints, &mut res) } != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut p = res;
    while !p.is_null() {
        // SAFETY: p walks the list getaddrinfo returned; ai_addr matches ai_family
        let ai = unsafe { &*p };
        if ai.ai_family == libc::AF_INET && !v6 {
            let sa = unsafe { &*(ai.ai_addr as *const libc::sockaddr_in) };
            out.push(sa.sin_addr.s_addr.to_ne_bytes().to_vec());
        } else if ai.ai_family == libc::AF_INET6 && v6 {
            let sa = unsafe { &*(ai.ai_addr as *const libc::sockaddr_in6) };
            out.push(sa.sin6_addr.s6_addr.to_vec());
        }
        p = ai.ai_next;
    }
    // SAFETY: res came from getaddrinfo
    unsafe { libc::freeaddrinfo(res) };
    out
}

fn rr(name: &str, t: u16, class: u16, rdata: &[u8], ttl: u32) -> Vec<u8> {
    let mut b = s(name);
    b.extend_from_slice(&t.to_be_bytes());
    b.extend_from_slice(&class.to_be_bytes());
    b.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
    b.extend_from_slice(rdata);
    b.extend_from_slice(&ttl.to_be_bytes());
    b
}

fn dotted(name: &str) -> String {
    if name.ends_with('.') { name.to_string() } else { name.to_string() + "." }
}

fn do_addrinfo(srv: &Server, conn: &Conn, ctx: Ctx, flags: u32, ifindex: u32, proto: u32, host: String) {
    let mut want = Vec::new();
    if proto & 1 != 0 || proto == 0 {
        want.push(T_A);
    }
    if proto & 2 != 0 || proto == 0 {
        want.push(T_AAAA);
    }
    let iface = if ifindex != 0 { ifindex } else { srv.ifindex };
    let hostdot = dotted(&host);
    if srv.local_hosts().contains(&hostdot.to_lowercase()) {
        // a registered service's target: this device
        for &t in &want {
            let rdata = if t == T_A { Ipv4Addr::LOCALHOST.octets().to_vec() } else { Ipv6Addr::LOCALHOST.octets().to_vec() };
            conn.reply(reply_op(ADDRINFO), &ctx, F_ADD, iface, ERR_NONE, &rr(&hostdot, t, 1, &rdata, 120));
        }
        log!("  ->", host, "local service host: loopback");
        return;
    }
    for &t in &want {
        let recs = lookup(&host, t);
        let mut got: Vec<(Vec<u8>, u32)> = recs.iter().flatten().filter(|x| x.rtype == t).map(|x| (x.rdata.clone(), x.ttl)).collect();
        if (recs.is_some() && got.is_empty() && t == T_A) || recs.is_none() {
            // not in DNS: /etc/hosts, localhost and the like (nsswitch), as the Mac's daemon also reads /etc/hosts
            got.extend(system_addrs(&host, t == T_AAAA).into_iter().map(|a| (a, 60)));
        }
        if !got.is_empty() {
            for (rdata, ttl) in &got {
                conn.reply(reply_op(ADDRINFO), &ctx, F_ADD, iface, ERR_NONE, &rr(&hostdot, t, 1, rdata, *ttl));
            }
            log!("  ->", host, t, got.len(), "answers");
        } else if flags & F_RETURN_INTERMEDIATES != 0 || flags & F_TIMEOUT != 0 {
            let err = if recs.is_none() { ERR_NOSUCHNAME } else { ERR_NOSUCHRECORD };
            conn.reply(reply_op(ADDRINFO), &ctx, 0, iface, err, &rr(&hostdot, t, 1, &[], 0));
            log!("  ->", host, t, "negative", err);
        }
    }
}

fn do_query(srv: &Server, conn: &Conn, ctx: Ctx, flags: u32, ifindex: u32, name: String, rrtype: u16, rrclass: u16) {
    let iface = if ifindex != 0 { ifindex } else { srv.ifindex };
    if let Some(local) = srv.local_records(&name, rrtype) {
        for rdata in &local {
            conn.reply(reply_op(QUERY), &ctx, F_ADD, iface, ERR_NONE, &rr(&dotted(&name), rrtype, rrclass, rdata, 120));
        }
        log!("  ->", name, rrtype, local.len(), "local answers");
        if !local.is_empty() || flags & (F_RETURN_INTERMEDIATES | F_TIMEOUT) == 0 {
            return;
        }
    }
    let recs = lookup(&name, rrtype);
    let got: Vec<&Record> = recs.iter().flatten().filter(|x| x.rtype == rrtype || (flags & F_RETURN_INTERMEDIATES != 0 && x.rtype == T_CNAME)).collect();
    if !got.is_empty() {
        for x in &got {
            conn.reply(reply_op(QUERY), &ctx, F_ADD, iface, ERR_NONE, &rr(&x.owner, x.rtype, rrclass, &x.rdata, x.ttl));
        }
        log!("  ->", name, rrtype, got.len(), "answers");
    } else if flags & (F_RETURN_INTERMEDIATES | F_TIMEOUT) != 0 {
        let err = if recs.is_none() { ERR_NOSUCHNAME } else { ERR_NOSUCHRECORD };
        conn.reply(reply_op(QUERY), &ctx, 0, iface, err, &rr(&dotted(&name), rrtype, rrclass, &[], 0));
        log!("  ->", name, rrtype, "negative", err);
    }
}

// ---- a connection's requests ----

/// recvmsg until n bytes came (the SCM_RIGHTS descriptors along with them into fds); None at the end of the stream
fn recv_exact(sock: &UnixStream, n: usize, fds: &mut Vec<OwnedFd>) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        let mut iov = libc::iovec { iov_base: buf[got..].as_mut_ptr() as *mut libc::c_void, iov_len: n - got };
        // SAFETY: CMSG_SPACE is a pure size computation
        let space = unsafe { libc::CMSG_SPACE((16 * 4) as u32) } as usize;
        let mut cbuf = vec![0u64; space.div_ceil(8)];
        // SAFETY: a zeroed msghdr is valid; it points at iov and cbuf, which outlive the call
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cbuf.as_mut_ptr() as *mut libc::c_void;
        msg.msg_controllen = space as _;
        let r = unsafe { libc::recvmsg(sock.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if r < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        // SAFETY: walking the control messages recvmsg filled in
        unsafe {
            let mut c = libc::CMSG_FIRSTHDR(&msg);
            while !c.is_null() {
                if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                    let data = libc::CMSG_DATA(c) as *const i32;
                    let len = (*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                    for i in 0..len / 4 {
                        fds.push(OwnedFd::from_raw_fd(std::ptr::read_unaligned(data.add(i))));
                    }
                }
                c = libc::CMSG_NXTHDR(&msg, c);
            }
        }
        if r == 0 {
            return None;
        }
        got += r as usize;
    }
    Some(buf)
}

struct Request {
    op: u32,
    ipc_flags: u32,
    ctx: Ctx,
    data: Vec<u8>,
    fds: Vec<OwnedFd>,
}

struct Session {
    srv: Arc<Server>,
    conn: Arc<Conn>,
    /// a DNSServiceCreateConnection connection (subordinate requests follow)
    shared: bool,
}

impl Session {
    fn handle(&mut self, req: Request) -> Result<(), ()> {
        let mut r = Reader { d: &req.data, p: 0 };
        // A separate error-return socket (SCM_RIGHTS) means the data starts with its (empty) control path
        let sub_ops = [REG_RECORD, ADD_RECORD, UPDATE_RECORD, REMOVE_RECORD];
        let op = req.op;
        let separate = !req.fds.is_empty() || sub_ops.contains(&op) || (self.shared && op != CANCEL && op != CONNECTION);
        if separate && op != CANCEL && !req.data.is_empty() {
            r.string().map_err(|_| log!("bad request op", op, "(no control path)"))?;
        }
        let mut fds = req.fds.into_iter();
        // (the others are closed as they drop)
        let errsock: Option<UnixStream> = fds.next().map(UnixStream::from);
        let conn = self.conn.clone();
        let answer_error = |err: i32| {
            if req.ipc_flags & IPC_FLAGS_NOERRSD != 0 {
                return;
            }
            match &errsock {
                Some(e) => {
                    let _ = (&*e).write_all(&err.to_be_bytes());
                }
                None => {
                    conn.send(&err.to_be_bytes());
                }
            }
        };
        if let Err(Short) = self.dispatch(op, req.ipc_flags, req.ctx, &mut r, &answer_error) {
            log!("bad request op", op, "(too short)");
            answer_error(ERR_BADPARAM);
        }
        Ok(())
    }

    fn dispatch(&mut self, op: u32, ipc_flags: u32, ctx: Ctx, r: &mut Reader, answer_error: &dyn Fn(i32)) -> Result<(), Short> {
        let (srv, conn) = (self.srv.clone(), self.conn.clone());
        match op {
            CONNECTION | CONNECTION_DELEGATE => {
                self.shared = true;
                log!("connection", if op == CONNECTION_DELEGATE { "delegate" } else { "" });
                answer_error(ERR_NONE);
            }
            CANCEL => {
                log!("cancel", ctx.iter().map(|b| format!("{b:02x}")).collect::<String>());
                conn.cancelled.lock().unwrap().insert(ctx);
                srv.forget(&conn, Some(ctx));
            }
            ADDRINFO => {
                let (flags, ifindex, proto) = (r.u32()?, r.u32()?, r.u32()?);
                let host = r.string()?;
                log!("getaddrinfo", host, format!("flags={flags:#x} proto={proto} if={ifindex}"));
                answer_error(ERR_NONE);
                std::thread::spawn(move || do_addrinfo(&srv, &conn, ctx, flags, ifindex, proto, host));
            }
            QUERY => {
                let (flags, ifindex) = (r.u32()?, r.u32()?);
                let name = r.string()?;
                let (rrtype, rrclass) = (r.u16()?, r.u16()?);
                log!("query", name, rrtype, rrclass, format!("flags={flags:#x}"));
                answer_error(ERR_NONE);
                std::thread::spawn(move || do_query(&srv, &conn, ctx, flags, ifindex, name, rrtype, rrclass));
            }
            GETPROPERTY => {
                let prop = r.string()?;
                log!("getproperty", prop);
                answer_error(ERR_NONE);
                if prop == "DaemonVersion" {
                    conn.send(&[4u32.to_be_bytes(), (2881u32 * 10000 + 1200 + 11).to_be_bytes()].concat());
                } else {
                    conn.send(&0u32.to_be_bytes());
                }
            }
            GETPID => {
                answer_error(ERR_NONE);
                conn.send(&0i32.to_ne_bytes());
            }
            REG_SERVICE => {
                let (_flags, ifindex) = (r.u32()?, r.u32()?);
                let (name, regtype, domain, host) = (r.string()?, r.string()?, r.string()?, r.string()?);
                // network byte order, as the client stub copies it
                let port = r.raw(2);
                let txt = if r.p + 2 <= r.d.len() {
                    let n = r.u16()? as usize;
                    r.raw(n)
                } else {
                    Vec::new()
                };
                let port_n = if port.len() == 2 { u16::from_be_bytes([port[0], port[1]]) } else { 0 };
                log!("register", format!("{name:?}"), regtype, domain, host, port_n, txt.len());
                answer_error(ERR_NONE);
                let name = if name.is_empty() { short_host() } else { name };
                srv.register(&conn, ctx, Reg {
                    name: name.clone(),
                    rtype: norm_type(&regtype),
                    domain: norm_domain(&domain),
                    host: if host.is_empty() { local_host() } else { dotted(&host) },
                    port,
                    txt: if txt.is_empty() { vec![0] } else { txt },
                    ifindex,
                    live: false,
                });
                if ipc_flags & IPC_FLAGS_NOREPLY == 0 {
                    // as mDNSResponder, which answers a registration only once its name is probed (3 probes, 250 ms
                    // apart): an immediate reply raced a client that registers and cancels at once (MCNearbyService-
                    // Advertiser start + stop): it arrived for a registration already torn down and libsystem_dnssd
                    // called its NULL callback (SIGSEGV at pc 0 in DNSServiceProcessResult). reply() drops it once
                    // the client cancelled or closed.
                    let body = [s(&name), s(&dotted(&regtype)), s(if domain.is_empty() { "local." } else { &domain })].concat();
                    std::thread::spawn(move || {
                        std::thread::sleep(REG_PROBE);
                        conn.reply(reply_op(REG_SERVICE), &ctx, F_ADD, ifindex, ERR_NONE, &body);
                    });
                }
            }
            REG_RECORD => {
                log!("register record");
                answer_error(ERR_NONE);
                if ipc_flags & IPC_FLAGS_NOREPLY == 0 {
                    // the reply's context is the record's (create_hdr put its uid there)
                    conn.reply(reply_op(REG_RECORD), &ctx, 0, 0, ERR_NONE, &[]);
                }
            }
            ADD_RECORD | UPDATE_RECORD | REMOVE_RECORD | RECONFIRM | SETDOMAIN | RELEASE => {
                log!("record/domain op", op);
                answer_error(ERR_NONE);
            }
            BROWSE => {
                let (_flags, _ifindex) = (r.u32()?, r.u32()?);
                let (regtype, domain) = (r.string()?, r.string()?);
                // services registered through this daemon (no multicast DNS here)
                log!("browse", regtype, domain);
                answer_error(ERR_NONE);
                srv.browse(&conn, ctx, norm_type(&regtype), norm_domain(&domain));
            }
            RESOLVE => {
                let (_flags, ifindex) = (r.u32()?, r.u32()?);
                let (name, regtype, domain) = (r.string()?, r.string()?, r.string()?);
                let reg = srv.find(&name, &norm_type(&regtype), &norm_domain(&domain));
                log!("resolve", format!("{name:?}"), regtype, domain, "->", if reg.is_some() { "found" } else { "unknown" });
                answer_error(ERR_NONE);
                if let Some(reg) = reg {
                    let full = escape_label(&reg.name) + "." + &reg.rtype + &reg.domain;
                    let body = [s(&full), s(&reg.host), reg.port.clone(), (reg.txt.len() as u16).to_be_bytes().to_vec(), reg.txt.clone()].concat();
                    conn.reply(reply_op(RESOLVE), &ctx, 0, if ifindex != 0 { ifindex } else { reg.ifindex }, ERR_NONE, &body);
                }
            }
            ENUMERATION => {
                let (_flags, _ifindex) = (r.u32()?, r.u32()?);
                answer_error(ERR_NONE);
                conn.reply(reply_op(ENUMERATION), &ctx, F_ADD | F_DEFAULT, 0, ERR_NONE, &s("local."));
            }
            PORT_MAPPING => {
                answer_error(ERR_NONE);
                conn.reply(reply_op(PORT_MAPPING), &ctx, 0, 0, ERR_NATPM_UNSUPPORTED, &[0u8; 13]);
            }
            _ => {
                log!("unsupported op", op);
                answer_error(ERR_NONE);
            }
        }
        Ok(())
    }

    fn run(&mut self, sock: UnixStream) {
        loop {
            let mut fds = Vec::new();
            let Some(hdr) = recv_exact(&sock, 28, &mut fds) else { break };
            let be = |i: usize| u32::from_be_bytes([hdr[i], hdr[i + 1], hdr[i + 2], hdr[i + 3]]);
            let (version, datalen, ipc_flags, op) = (be(0), be(4), be(8), be(12));
            let mut ctx = [0u8; 8];
            ctx.copy_from_slice(&hdr[16..24]);
            if version != VERSION || datalen > 70000 {
                log!("bad header", version, datalen);
                break;
            }
            let data = if datalen > 0 {
                match recv_exact(&sock, datalen as usize, &mut fds) {
                    Some(d) => d,
                    None => break,
                }
            } else {
                Vec::new()
            };
            if self.handle(Request { op, ipc_flags, ctx, data, fds }).is_err() {
                break;
            }
        }
        self.conn.closed.store(true, Ordering::SeqCst);
        self.srv.forget(&self.conn, None);
        let _ = sock.shutdown(std::net::Shutdown::Both);
    }
}

/// `x86sim-ctl mdnsresponder PATH`: serves until killed
pub fn run(path: &Path) -> std::io::Result<()> {
    let ifindex = default_ifindex();
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))?;
    let srv = Arc::new(Server { ifindex, reg: Mutex::new(Registry::default()), next: AtomicU64::new(1) });
    log!("listening on", path.display(), "default interface", ifindex);
    for c in l.incoming() {
        let Ok(c) = c else { continue };
        let Ok(w) = c.try_clone() else { continue };
        let conn = Arc::new(Conn { id: srv.next.fetch_add(1, Ordering::SeqCst), sock: Mutex::new(w), cancelled: Mutex::new(HashSet::new()), closed: AtomicBool::new(false) });
        let mut sess = Session { srv: srv.clone(), conn, shared: false };
        std::thread::spawn(move || sess.run(c));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(norm_type("_Http._tcp,_printer"), "_http._tcp.");
        assert_eq!(norm_type("_x._udp."), "_x._udp.");
        assert_eq!(norm_domain(""), "local.");
        assert_eq!(norm_domain("Local"), "local.");
        assert_eq!(escape_label("My.Svc\\x"), "My\\.Svc\\\\x");
        assert_eq!(wire_name("host.local."), b"\x04host\x05local\x00".to_vec());
    }

    #[test]
    fn reader() {
        let d = b"\0\0\0\x05ab\0\x01";
        let mut r = Reader { d, p: 0 };
        assert_eq!(r.u32().unwrap(), 5);
        assert_eq!(r.string().unwrap(), "ab");
        assert!(r.u16().is_err());
        assert!(r.string().is_err());
    }
}
