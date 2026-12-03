//! A small unicast DNS stub resolver for mdnsresponder's QueryRecord / GetAddrInfo: the host's /etc/resolv.conf
//! servers over UDP (EDNS0 when resolv.conf says `options edns0`), TCP when an answer is truncated, with the retry
//! rules of the resolver the Python service used (a server that fails or answers SERVFAIL / REFUSED is dropped for
//! this lookup, timeouts go round the servers with a growing pause, 10 s in all). The answer section comes back as
//! rrsets (records of one owner and type grouped, the smallest TTL for all), owner names as text with the usual
//! escapes, rdata with compressed names expanded.
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

pub const LIFETIME: f64 = 10.0;
const T_OPT: u16 = 41;

/// The resolver settings of /etc/resolv.conf
#[derive(Clone, Debug)]
pub struct Conf {
    pub nameservers: Vec<IpAddr>,
    pub timeout: f64,
    pub rotate: bool,
    pub edns: bool,
}

pub fn read_conf(text: &str) -> Option<Conf> {
    let mut c = Conf { nameservers: Vec::new(), timeout: 2.0, rotate: false, edns: false };
    for l in text.lines() {
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        let t: Vec<&str> = l.split_whitespace().collect();
        if t.len() < 2 {
            continue;
        }
        match t[0] {
            // (a server that is not an address made the whole configuration fail before; it is skipped)
            "nameserver" => {
                if let Ok(a) = t[1].split('%').next().unwrap_or("").parse() {
                    c.nameservers.push(a);
                }
            }
            "options" => {
                for o in &t[1..] {
                    if *o == "rotate" {
                        c.rotate = true;
                    } else if *o == "edns0" {
                        c.edns = true;
                    } else if o.contains("timeout") {
                        if let Some(v) = o.split(':').nth(1).and_then(|v| v.parse::<i64>().ok()) {
                            c.timeout = v as f64;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    (!c.nameservers.is_empty()).then_some(c)
}

/// The outcome of a lookup: the answer section's records, NXDOMAIN, or nothing (no such record, or no answer at all)
#[derive(Debug, PartialEq)]
pub enum Lookup {
    Records(Vec<Record>),
    NxDomain,
}

/// One answer record: owner name as text ("www.example.com."), type, rdata (names uncompressed), its rrset's TTL
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub owner: String,
    pub rtype: u16,
    pub rdata: Vec<u8>,
    pub ttl: u32,
}

/// The meta types a query may not ask for (ANY, AXFR, OPT, ...): no answer
pub fn is_metatype(t: u16) -> bool {
    t == T_OPT || (249..=255).contains(&t)
}

// ---- names ----

/// A name in presentation form to wire form, made absolute (`\.` and `\DDD` escapes; non-ASCII as UTF-8: the
/// phone's stack sends punycode). None: an empty label, a label over 63 bytes, a name over 255.
pub fn name_to_wire(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut label) = (Vec::new(), Vec::new());
    let b = text.as_bytes();
    let mut i = 0;
    let end = |label: &mut Vec<u8>, out: &mut Vec<u8>| -> Option<()> {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        out.push(label.len() as u8);
        out.append(label);
        Some(())
    };
    while i < b.len() {
        match b[i] {
            b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_digit) => {
                let d = std::str::from_utf8(b.get(i + 1..i + 4)?).ok()?.parse::<u8>().ok()?;
                label.push(d);
                i += 4;
                continue;
            }
            b'\\' => {
                label.push(*b.get(i + 1)?);
                i += 1;
            }
            // "." alone is the root; a final dot ends the name
            b'.' if text == "." => break,
            b'.' => end(&mut label, &mut out)?,
            c => label.push(c),
        }
        i += 1;
    }
    if !label.is_empty() {
        end(&mut label, &mut out)?;
    }
    out.push(0);
    (out.len() <= 255).then_some(out)
}

/// A wire-form name at `off` of a message, compression pointers followed: (labels, offset after the name)
fn read_name(msg: &[u8], mut off: usize) -> Option<(Vec<Vec<u8>>, usize)> {
    let mut labels = Vec::new();
    let mut end = None;
    let mut hops = 0;
    loop {
        let len = *msg.get(off)? as usize;
        if len & 0xC0 == 0xC0 {
            let p = ((len & 0x3F) << 8) | *msg.get(off + 1)? as usize;
            if end.is_none() {
                end = Some(off + 2);
            }
            hops += 1;
            if hops > 64 || p >= msg.len() {
                return None;
            }
            off = p;
            continue;
        }
        if len & 0xC0 != 0 {
            return None;
        }
        if len == 0 {
            return Some((labels, end.unwrap_or(off + 1)));
        }
        labels.push(msg.get(off + 1..off + 1 + len)?.to_vec());
        off += 1 + len;
    }
}

fn labels_wire(labels: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for l in labels {
        out.push(l.len() as u8);
        out.extend_from_slice(l);
    }
    out.push(0);
    out
}

/// A name's presentation form: the special characters and the bytes outside printable ASCII escaped, a final dot
pub fn name_text(labels: &[Vec<u8>]) -> String {
    if labels.is_empty() {
        return ".".into();
    }
    let mut s = String::new();
    for l in labels {
        for &c in l {
            if b"\"().;\\@$".contains(&c) {
                s.push('\\');
                s.push(c as char);
            } else if c > 0x20 && c < 0x7F {
                s.push(c as char);
            } else {
                s.push_str(&format!("\\{c:03}"));
            }
        }
        s.push('.');
    }
    s
}

/// rdata at msg[off..off+len] with the compressed names in it expanded (the types whose rdata carries names)
fn rdata_expanded(msg: &[u8], off: usize, len: usize, rtype: u16) -> Option<Vec<u8>> {
    let rd = msg.get(off..off + len)?;
    let end = off + len;
    let name = |out: &mut Vec<u8>, o: usize| -> Option<usize> {
        let (l, e) = read_name(msg, o).filter(|(_, e)| *e <= end)?;
        out.extend(labels_wire(&l));
        Some(e)
    };
    let mut out = Vec::new();
    let mut o = off;
    let fixed = |out: &mut Vec<u8>, o: &mut usize, n: usize| -> Option<()> {
        out.extend_from_slice(msg.get(*o..*o + n).filter(|_| *o + n <= end)?);
        *o += n;
        Some(())
    };
    // the types a server compresses names in (RFC 1035's, and SRV in practice); others are copied as they are
    match rtype {
        // CNAME NS PTR DNAME MB MG MR
        5 | 2 | 12 | 39 | 7 | 8 | 9 => o = name(&mut out, o)?,
        // MX: preference, exchange
        15 => {
            fixed(&mut out, &mut o, 2)?;
            o = name(&mut out, o)?;
        }
        // SRV: priority, weight, port, target
        33 => {
            fixed(&mut out, &mut o, 6)?;
            o = name(&mut out, o)?;
        }
        // SOA: two names, five numbers
        6 => {
            o = name(&mut out, o)?;
            o = name(&mut out, o)?;
            fixed(&mut out, &mut o, 20)?;
        }
        _ => return Some(rd.to_vec()),
    }
    out.extend_from_slice(msg.get(o..end)?);
    Some(out)
}

// ---- messages ----

fn query_msg(id: u16, qname: &[u8], qtype: u16, edns: bool) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend_from_slice(&id.to_be_bytes());
    m.extend_from_slice(&0x0100u16.to_be_bytes()); // RD
    m.extend_from_slice(&1u16.to_be_bytes());
    m.extend_from_slice(&[0, 0, 0, 0]);
    m.extend_from_slice(&(edns as u16).to_be_bytes());
    m.extend_from_slice(qname);
    m.extend_from_slice(&qtype.to_be_bytes());
    m.extend_from_slice(&1u16.to_be_bytes());
    if edns {
        // OPT: root owner, payload 1232, extended rcode / version / flags 0, no options
        m.extend_from_slice(&[0, 0, 41, 0x04, 0xD0, 0, 0, 0, 0, 0, 0]);
    }
    m
}

enum Reply {
    NoError(Vec<Record>),
    NxDomain,
    YxDomain,
    /// another rcode, or an answer that does not parse / is not for this question: drop this server
    Bad,
    Truncated,
}

fn u16_at(m: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*m.get(o)?, *m.get(o + 1)?]))
}

fn u32_at(m: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*m.get(o)?, *m.get(o + 1)?, *m.get(o + 2)?, *m.get(o + 3)?]))
}

fn parse_reply(m: &[u8], id: u16, qname: &[u8], qtype: u16, tcp: bool) -> Reply {
    parse_reply_inner(m, id, qname, qtype, tcp).unwrap_or(Reply::Bad)
}

fn lower(l: &[Vec<u8>]) -> Vec<u8> {
    labels_wire(l).to_ascii_lowercase()
}

fn parse_reply_inner(m: &[u8], id: u16, qname: &[u8], qtype: u16, tcp: bool) -> Option<Reply> {
    let flags = u16_at(m, 2)?;
    if u16_at(m, 0)? != id || flags & 0x8000 == 0 {
        return None;
    }
    let (qd, an, ns, ar) = (u16_at(m, 4)?, u16_at(m, 6)?, u16_at(m, 8)?, u16_at(m, 10)?);
    if flags & 0x0200 != 0 && !tcp {
        return Some(Reply::Truncated);
    }
    let mut o = 12;
    let mut questions = Vec::new();
    for _ in 0..qd {
        let (l, e) = read_name(m, o)?;
        questions.push((lower(&l), u16_at(m, e)?, u16_at(m, e + 2)?));
        o = e + 4;
    }
    let mut rcode = flags & 0xF;
    let mut rrs: Vec<(Vec<Vec<u8>>, u16, u32, Vec<u8>, usize)> = Vec::new();
    for i in 0..(an as usize + ns as usize + ar as usize) {
        let (l, e) = read_name(m, o)?;
        let (t, _c, ttl, len) = (u16_at(m, e)?, u16_at(m, e + 2)?, u32_at(m, e + 4)?, u16_at(m, e + 8)? as usize);
        if e + 10 + len > m.len() {
            return None;
        }
        if t == T_OPT {
            rcode |= ((ttl >> 24) as u16) << 4;
        }
        if i < an as usize {
            let rd = rdata_expanded(m, e + 10, len, t)?;
            rrs.push((l, t, ttl, rd, i));
        }
        o = e + 10 + len;
    }
    // the answer must be for this question (an error answer may come without one)
    let mine = questions.len() == 1 && questions[0] == (qname.to_ascii_lowercase(), qtype, 1);
    if !mine && !(questions.is_empty() && matches!(rcode, 1 | 2 | 4 | 5)) {
        return None;
    }
    Some(match rcode {
        0 => {
            // rrsets: records of one owner (any case) and type together, in the order first seen, duplicates once,
            // the smallest TTL for all
            let mut sets: Vec<(Vec<u8>, u16, u16, Vec<Record>)> = Vec::new();
            for (l, t, ttl, rd, _) in rrs {
                let covers = if t == 46 { u16_at(&rd, 0).unwrap_or(0) } else { 0 };
                let key = lower(&l);
                let i = match sets.iter().position(|s| s.0 == key && s.1 == t && s.2 == covers) {
                    Some(i) => i,
                    None => {
                        sets.push((key, t, covers, Vec::new()));
                        sets.len() - 1
                    }
                };
                let set = &mut sets[i].3;
                let min = set.first().map(|r| r.ttl.min(ttl)).unwrap_or(ttl);
                for r in set.iter_mut() {
                    r.ttl = min;
                }
                if !set.iter().any(|r| r.rdata == rd) {
                    let owner = set.first().map(|r| r.owner.clone()).unwrap_or_else(|| name_text(&l));
                    set.push(Record { owner, rtype: t, rdata: rd, ttl: min });
                }
            }
            Reply::NoError(sets.into_iter().flat_map(|s| s.3).collect())
        }
        3 => Reply::NxDomain,
        6 => Reply::YxDomain,
        _ => return None,
    })
}

fn rand_id() -> u16 {
    let mut b = [0u8; 2];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        return (t ^ std::process::id()) as u16;
    }
    u16::from_be_bytes(b)
}

fn udp(ns: IpAddr, msg: &[u8], timeout: Duration) -> std::io::Result<Vec<u8>> {
    let bind: SocketAddr = if ns.is_ipv4() { "0.0.0.0:0".parse().unwrap() } else { "[::]:0".parse().unwrap() };
    let s = UdpSocket::bind(bind)?;
    s.connect(SocketAddr::new(ns, 53))?;
    s.set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
    s.send(msg)?;
    let mut buf = vec![0u8; 65535];
    let n = s.recv(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

fn tcp(ns: IpAddr, msg: &[u8], timeout: Duration) -> std::io::Result<Vec<u8>> {
    let t = timeout.max(Duration::from_millis(1));
    let mut s = TcpStream::connect_timeout(&SocketAddr::new(ns, 53), t)?;
    s.set_read_timeout(Some(t))?;
    s.set_write_timeout(Some(t))?;
    let mut out = (msg.len() as u16).to_be_bytes().to_vec();
    out.extend_from_slice(msg);
    s.write_all(&out)?;
    let mut l = [0u8; 2];
    s.read_exact(&mut l)?;
    let mut buf = vec![0u8; u16::from_be_bytes(l) as usize];
    s.read_exact(&mut buf)?;
    Ok(buf)
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
}

/// Resolves `name` / `qtype` (class IN, no search list) with `conf`: the answer section, NxDomain, or no records
/// (`Records(vec![])`) when the name has none of the type, every server failed or the lifetime ran out
pub fn resolve(conf: &Conf, name: &str, qtype: u16) -> Lookup {
    let none = Lookup::Records(Vec::new());
    if is_metatype(qtype) {
        return none;
    }
    let Some(qname) = name_to_wire(name) else { return none };
    let start = Instant::now();
    let mut servers = conf.nameservers.clone();
    if conf.rotate {
        let r = rand_id() as usize;
        let n = servers.len().max(1);
        servers.rotate_left(r % n);
    }
    let mut current = servers.clone();
    let mut backoff = 0.1f64;
    loop {
        // the next server (a round over all of them, then a pause before the next round)
        if current.is_empty() {
            if servers.is_empty() {
                return none;
            }
            current = servers.clone();
            std::thread::sleep(Duration::from_secs_f64(backoff));
            backoff = (backoff * 2.0).min(2.0);
        }
        let ns = current.remove(0);
        let mut use_tcp = false;
        loop {
            let left = LIFETIME - start.elapsed().as_secs_f64();
            if left <= 0.0 {
                return none;
            }
            let timeout = Duration::from_secs_f64(left.min(conf.timeout));
            let id = rand_id();
            let msg = query_msg(id, &qname, qtype, conf.edns);
            let r = if use_tcp { tcp(ns, &msg, timeout) } else { udp(ns, &msg, timeout) };
            match r {
                Err(e) if is_timeout(&e) => break,
                Err(_) => {
                    servers.retain(|s| *s != ns);
                    break;
                }
                Ok(m) => match parse_reply(&m, id, &qname, qtype, use_tcp) {
                    Reply::NoError(recs) => return Lookup::Records(recs),
                    Reply::NxDomain => return Lookup::NxDomain,
                    Reply::YxDomain => return none,
                    Reply::Truncated => {
                        use_tcp = true;
                        continue;
                    }
                    Reply::Bad => {
                        servers.retain(|s| *s != ns);
                        break;
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_to_wire() {
        let hex = |v: Option<Vec<u8>>| v.map(|v| v.iter().map(|b| format!("{b:02x}")).collect::<String>());
        assert_eq!(hex(name_to_wire("ExAmple.com")).as_deref(), Some("074578416d706c6503636f6d00"));
        assert_eq!(hex(name_to_wire("a\\.b.c.")).as_deref(), Some("03612e62016300"));
        assert_eq!(hex(name_to_wire("\\065bc.d")).as_deref(), Some("03416263016400"));
        assert_eq!(hex(name_to_wire("")).as_deref(), Some("00"));
        assert_eq!(hex(name_to_wire(".")).as_deref(), Some("00"));
        assert_eq!(name_to_wire("a..b"), None);
        assert_eq!(name_to_wire(".a"), None);
        assert_eq!(name_to_wire(&"x".repeat(64)), None);
    }

    #[test]
    fn text_of_names() {
        assert_eq!(name_text(&[b"a.b".to_vec(), b"x y".to_vec(), b"com".to_vec()]), "a\\.b.x\\032y.com.");
        assert_eq!(name_text(&[]), ".");
    }

    #[test]
    fn reply_rrsets() {
        // www.a. CNAME b.a. (compressed), b.a. A x2 with TTLs 300 / 60, a duplicate, on question www.a. A
        let q = name_to_wire("www.a.").unwrap();
        let mut m = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, 4, 0, 0, 0, 0];
        m.extend_from_slice(&q);
        m.extend_from_slice(&[0, 1, 0, 1]);
        // CNAME: owner ptr 12, rdata "b" + ptr to "a." (offset 16)
        m.extend_from_slice(&[0xC0, 12, 0, 5, 0, 1, 0, 0, 0, 100, 0, 4, 1, b'b', 0xC0, 16]);
        let b_at = (m.len() - 4) as u8;
        m.extend_from_slice(&[0xC0, b_at, 0, 1, 0, 1, 0, 0, 1, 44, 0, 4, 1, 2, 3, 4]);
        m.extend_from_slice(&[0xC0, b_at, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 5, 6, 7, 8]);
        m.extend_from_slice(&[0xC0, b_at, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 5, 6, 7, 8]);
        let Reply::NoError(r) = parse_reply(&m, 0x1234, &q, 1, false) else { panic!() };
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].owner.as_str(), r[0].rtype, r[0].rdata.clone(), r[0].ttl), ("www.a.", 5, vec![1, b'b', 1, b'a', 0], 100));
        assert_eq!((r[1].owner.as_str(), r[1].ttl, r[2].ttl), ("b.a.", 60, 60));
        assert!(matches!(parse_reply(&m, 0x1235, &q, 1, false), Reply::Bad));
        m[2] |= 0x02; // TC
        assert!(matches!(parse_reply(&m, 0x1234, &q, 1, false), Reply::Truncated));
    }

    #[test]
    fn conf() {
        let c = read_conf("# x\nnameserver 127.0.0.53\noptions edns0 trust-ad timeout:3\nsearch a b\n").unwrap();
        assert_eq!(c.nameservers, vec!["127.0.0.53".parse::<IpAddr>().unwrap()]);
        assert!(c.edns);
        assert_eq!(c.timeout, 3.0);
        assert!(read_conf("search x\n").is_none());
    }
}
