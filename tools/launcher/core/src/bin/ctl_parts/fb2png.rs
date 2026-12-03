//! x86sim-ctl fb2png [SOURCE] [OUT.png] [DIV]: the device's newest frame as an RGB PNG (`x86sim screenshot`).
//! SOURCE: a .ring file (that ring), `ring` or a path named framebuffer.bgra (the default: $SIMFB_RING_LINUX's ring,
//! else the device's framebuffer.bgra dump when it is under 10 s old), else a dump file ({w, h, stride, seq} u32 +
//! BGRA rows), which is also read as one when the ring has no frame. OUT: default $X86SIM_SCRATCH/frame.png. DIV: each
//! side DIV times smaller (box means). Prints "frame <seq>: <w>x<h> stride <s> (tight <w*4>) -> <out> (<ow>x<oh>)".
//! A pixel buffer shorter than stride * height, or a stride under width * 4, is refused (exit 2): decoding rows at the
//! wrong stride shears the picture into diagonal lines.
use std::path::{Path, PathBuf};
use x86sim_core::{devctl, ring};

pub fn main(a: Vec<String>) -> i32 {
    match run(a) {
        Ok(c) => c,
        Err((m, c)) => {
            eprintln!("{m}");
            c
        }
    }
}

fn run(a: Vec<String>) -> Result<i32, (String, i32)> {
    let data = devctl::config_device().join("data");
    let src = a.first().cloned().unwrap_or_else(|| data.join("framebuffer.bgra").to_string_lossy().into_owned());
    let dst = match a.get(1) {
        Some(d) => PathBuf::from(d),
        None => std::env::var_os("X86SIM_SCRATCH")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("scratch/x86sim"))
            .join("frame.png"),
    };
    let div = match a.get(2) {
        None => 1,
        Some(d) => match d.trim().parse::<u32>() {
            Ok(n) if n >= 1 => n,
            _ => return Err((format!("fb2png: the scale divisor must be a whole number from 1: {d}"), 1)),
        },
    };
    let f = if src.ends_with(".ring") {
        ring::Ring::new(Path::new(&src)).latest()
    } else if src == "ring" || Path::new(&src).file_name().is_some_and(|n| n == "framebuffer.bgra") {
        ring::latest_frame(&ring::default_path(), &data.join("framebuffer.bgra"))
    } else {
        None
    };
    let f = match f {
        Some(f) => f,
        None => {
            let b = std::fs::read(&src).map_err(|e| (format!("fb2png: {src}: {e}"), 1))?;
            ring::parse_dump(&b).ok_or_else(|| (format!("fb2png: {src}: not a frame dump ({} bytes)", b.len()), 1))?
        }
    };
    let need = f.stride as u64 * f.h as u64;
    if (f.bgra.len() as u64) < need {
        return Err((format!("fb2png: pixel buffer {} bytes < stride {} * height {} (= {need}); refusing wrong-stride decode", f.bgra.len(), f.stride, f.h), 2));
    }
    let tight = f.w as u64 * 4;
    if (f.stride as u64) < tight {
        return Err((format!("fb2png: stride {} < width*4 {tight}", f.stride), 2));
    }
    let (ow, oh) = (f.w.div_ceil(div), f.h.div_ceil(div));
    let png = f.png_reduced(0, div).map_err(|e| (format!("fb2png: {e}"), 1))?;
    std::fs::write(&dst, png).map_err(|e| (format!("fb2png: {}: {e}", dst.display()), 1))?;
    println!("frame {}: {}x{} stride {} (tight {tight}) -> {} ({ow}x{oh})", f.seq, f.w, f.h, f.stride, dst.display());
    Ok(0)
}
