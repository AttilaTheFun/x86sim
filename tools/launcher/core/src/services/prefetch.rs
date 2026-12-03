//! Boot prefetch (Speed 11/14): the boot's hot file pages (the AOT image's .map/.idx, the dyld cache) are often
//! evicted between boots and then come back as thousands of small random faults; this records which ranges a boot
//! touched and reads them back in large sequential reads next time (`x86sim-ctl prefetch`).
//!   record HOTFILE FILE...                  the ranges of each FILE running processes have mapped in (pagemap)
//!   record-seq HOTFILE SECS STEP FILE...    snapshots every STEP s for SECS s: ranges by first-touch time
//!   read HOTFILE...                         read those ranges in first-touch order
//!   apply HOTFILE...                        posix_fadvise(WILLNEED) on them
//! A FILE ending in "/" stands for every mapped file under it. Files whose size changed since the record are skipped.
use super::realpath;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::FileExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

/// merge used runs closer than this (one read instead of many)
const GAP: u64 = 64 << 10;

/// one hot file's entry
#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub ranges: Vec<[u64; 2]>,
    /// (record-seq) [start, end, seconds into the boot]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timed: Vec<(u64, u64, f64)>,
}

pub fn page() -> u64 {
    // SAFETY: sysconf has no preconditions
    (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).max(4096) as u64
}

/// For each file (in the order first wanted): one byte per page, 1 = present in some process's mapping of it
pub fn used_pages(paths: &[String]) -> Vec<(String, Vec<u8>)> {
    let pg = page();
    let mut name: HashMap<String, String> = HashMap::new(); // mapped path -> the name given
    let mut used: Vec<(String, Vec<u8>)> = Vec::new();
    let mut pos: HashMap<String, usize> = HashMap::new();
    let want = |n: &str, mapped: String, name: &mut HashMap<String, String>, pos: &mut HashMap<String, usize>, used: &mut Vec<(String, Vec<u8>)>| {
        name.insert(mapped, n.to_string());
        pos.entry(n.to_string()).or_insert_with(|| {
            used.push((n.to_string(), Vec::new()));
            used.len() - 1
        });
    };
    for p in paths.iter().filter(|p| !p.ends_with('/')) {
        want(p, realpath(p), &mut name, &mut pos, &mut used);
    }
    let dirs: Vec<String> = paths.iter().filter(|p| p.ends_with('/')).map(|p| realpath(p) + "/").collect();
    let pids = std::fs::read_dir("/proc").into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|p| p.parse::<u32>().is_ok());
    for pid in pids {
        let Ok(maps) = std::fs::read_to_string(format!("/proc/{pid}/maps")) else { continue };
        let mut pm: Option<File> = None;
        for l in maps.lines() {
            // address perms offset dev inode path (the path may hold spaces)
            let mut f = l.splitn(6, ' ');
            let (Some(range), _, Some(off), _, _, Some(path)) = (f.next(), f.next(), f.next(), f.next(), f.next(), f.next()) else { continue };
            let path = path.trim_start();
            // a file replaced while mapped: its pages are not the file's on disk
            if path.is_empty() || path.ends_with(" (deleted)") {
                continue;
            }
            if !name.contains_key(path) {
                if !dirs.iter().any(|d| path.starts_with(d.as_str())) {
                    continue;
                }
                want(path, path.to_string(), &mut name, &mut pos, &mut used);
            }
            let Some((lo, hi)) = range.split_once('-').and_then(|(a, b)| Some((u64::from_str_radix(a, 16).ok()?, u64::from_str_radix(b, 16).ok()?))) else { continue };
            let Ok(off) = u64::from_str_radix(off, 16) else { continue };
            if pm.is_none() {
                pm = File::open(format!("/proc/{pid}/pagemap")).ok();
            }
            let Some(pmf) = pm.as_mut() else { break };
            let mut buf = vec![0u8; ((hi - lo) / pg * 8) as usize];
            if pmf.seek(SeekFrom::Start(lo / pg * 8)).is_err() || pmf.read_exact(&mut buf).is_err() {
                continue;
            }
            // pagemap: bit 63 of each entry = present
            let bits: Vec<u8> = buf.chunks_exact(8).map(|c| c[7] >> 7).collect();
            if bits.contains(&1) {
                let mask = &mut used[pos[&name[path]]].1;
                let o = (off / pg) as usize;
                if mask.len() < o + bits.len() {
                    mask.resize(o + bits.len(), 0);
                }
                mask[o..o + bits.len()].iter_mut().zip(&bits).for_each(|(m, b)| *m |= b);
            }
        }
    }
    used
}

/// byte ranges [a, b) of the pages set in mask, runs closer than GAP merged
pub fn ranges_of(mask: &[u8], size: u64, pg: u64) -> Vec<[u64; 2]> {
    let mut ranges: Vec<[u64; 2]> = Vec::new();
    let mut i = 0;
    while i < mask.len() {
        if mask[i] == 0 {
            i += 1;
            continue;
        }
        let s = i;
        while i < mask.len() && mask[i] != 0 {
            i += 1;
        }
        let (a, b) = (s as u64 * pg, (i as u64 * pg).min(size));
        match ranges.last_mut() {
            _ if a >= b => {}
            Some(last) if a - last[1] <= GAP => last[1] = b,
            _ => ranges.push([a, b]),
        }
    }
    ranges
}

/// the files that exist (a glob that matched nothing arrives literally) and the directories
fn existing(files: &[String]) -> Vec<String> {
    files.iter().filter(|f| f.ends_with('/') || Path::new(f.as_str()).exists()).cloned().collect()
}

fn base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn ones(m: &[u8]) -> u64 {
    m.iter().filter(|&&b| b != 0).count() as u64
}

fn write_hot(hot: &str, out: &[Entry]) -> std::io::Result<()> {
    let tmp = format!("{hot}.new");
    std::fs::write(&tmp, serde_json::to_vec(out)?)?;
    std::fs::rename(tmp, hot)
}

pub fn record(hot: &str, files: &[String]) -> std::io::Result<()> {
    let pg = page();
    let mut out = Vec::new();
    for (p, mask) in used_pages(&existing(files)) {
        let Ok(size) = std::fs::metadata(&p).map(|m| m.len()) else { continue };
        let rs = ranges_of(&mask, size, pg);
        let mb: u64 = rs.iter().map(|r| r[1] - r[0]).sum::<u64>() >> 20;
        println!("prefetch: {}: {} MB used, {mb} MB in {} ranges", base(&p), (ones(&mask) * pg) >> 20, rs.len());
        out.push(Entry { path: p, size, ranges: rs, timed: Vec::new() });
    }
    write_hot(hot, &out)
}

pub fn record_seq(hot: &str, secs: f64, step: f64, files: &[String]) -> std::io::Result<()> {
    let pg = page();
    let files = existing(files);
    let mut seen: HashMap<String, Vec<u8>> = HashMap::new();
    // path -> [(step, pages first present then)], paths in the order they first had any
    let mut first: Vec<(String, Vec<(u64, Vec<u8>)>)> = Vec::new();
    let t0 = Instant::now();
    loop {
        let t = t0.elapsed().as_secs_f64();
        let k = (t / step) as u64;
        for (p, mask) in used_pages(&files) {
            let s = seen.entry(p.clone()).or_default();
            let new: Vec<u8> = mask.iter().enumerate().map(|(i, &c)| c & !s.get(i).copied().unwrap_or(0)).collect();
            if new.contains(&1) {
                let i = first.iter().position(|f| f.0 == p).unwrap_or_else(|| {
                    first.push((p.clone(), Vec::new()));
                    first.len() - 1
                });
                first[i].1.push((k, new));
                s.resize(s.len().max(mask.len()), 0);
                s.iter_mut().zip(&mask).for_each(|(a, b)| *a |= b);
            }
        }
        if t >= secs {
            break;
        }
        std::thread::sleep(Duration::from_secs_f64((step - (t0.elapsed().as_secs_f64() - t)).max(0.0)));
    }
    let (mut out, mut total) = (Vec::new(), 0u64);
    for (p, buckets) in first {
        let Ok(size) = std::fs::metadata(&p).map(|m| m.len()) else { continue };
        let timed: Vec<(u64, u64, f64)> = buckets.iter().flat_map(|(k, m)| ranges_of(m, size, pg).into_iter().map(move |r| (r[0], r[1], *k as f64 * step))).collect();
        let mut ranges: Vec<[u64; 2]> = timed.iter().map(|r| [r.0, r.1]).collect();
        ranges.sort();
        let n: u64 = buckets.iter().map(|b| ones(&b.1)).sum();
        total += n;
        if n * pg >= 4 << 20 {
            let per: Vec<String> = buckets.iter().map(|(k, m)| format!("{:.0}s:{}", *k as f64 * step, (ones(m) * pg) >> 20)).collect();
            println!("prefetch: {}: {} MB used by {secs:.0} s, {}", base(&p), (n * pg) >> 20, per.join(" "));
        }
        out.push(Entry { path: p, size, ranges, timed });
    }
    println!("prefetch: {} files, {} MB by {secs:.0} s", out.len(), (total * pg) >> 20);
    write_hot(hot, &out)
}

/// The entries of a hot file whose file is still there at the recorded size, opened
fn open_entries(hot: &str) -> Option<Vec<(File, Entry)>> {
    let entries: Vec<Entry> = serde_json::from_slice(&std::fs::read(hot).ok()?).ok()?;
    Some(entries.into_iter().filter_map(|e| File::open(&e.path).ok().filter(|f| f.metadata().is_ok_and(|m| m.len() == e.size)).map(|f| (f, e))).collect())
}

/// `read`: the ranges read in first-touch order; None without a readable hot file
pub fn read_ordered(hot: &str) -> Option<u64> {
    let files = open_entries(hot)?;
    let mut work: Vec<(f64, usize, u64, u64)> = Vec::new();
    for (i, (_, e)) in files.iter().enumerate() {
        if e.timed.is_empty() {
            work.extend(e.ranges.iter().map(|r| (0.0, i, r[0], r[1])));
        } else {
            work.extend(e.timed.iter().map(|r| (r.2, i, r.0, r.1)));
        }
    }
    work.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let (mut total, mut buf) = (0u64, vec![0u8; 1 << 20]);
    for (_, i, mut a, b) in work {
        while a < b {
            let n = ((b - a) as usize).min(buf.len());
            match files[i].0.read_at(&mut buf[..n], a) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    a += n as u64;
                    total += n as u64;
                }
            }
        }
    }
    Some(total)
}

/// `apply`: WILLNEED on the saved ranges; None without a readable hot file
pub fn apply(hot: &str) -> Option<u64> {
    let mut total = 0;
    for (f, e) in open_entries(hot)? {
        for r in &e.ranges {
            // SAFETY: a valid open fd; fadvise only hints the kernel
            unsafe { libc::posix_fadvise(f.as_raw_fd(), r[0] as i64, (r[1] - r[0]) as i64, libc::POSIX_FADV_WILLNEED) };
            total += r[1] - r[0];
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_merge_close_runs() {
        let pg = 4096;
        let mut m = vec![0u8; 64];
        m[..2].fill(1);
        m[5] = 1; // within GAP of the first run: merged
        m[40] = 1; // over 64 KB away: its own range
        assert_eq!(ranges_of(&m, 1 << 30, pg), vec![[0, 6 * pg], [40 * pg, 41 * pg]]);
        // cut at the file's size; a run past it is dropped
        assert_eq!(ranges_of(&m, 41 * pg - 100, pg), vec![[0, 6 * pg], [40 * pg, 41 * pg - 100]]);
        assert_eq!(ranges_of(&m, 2 * pg, pg), vec![[0, 2 * pg]]);
    }
}
