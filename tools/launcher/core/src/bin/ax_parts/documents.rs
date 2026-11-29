//! x86sim documents: the Files app's On My iPhone (core documents.rs), as the MCP tool sim_documents.
use anyhow::{bail, Result};
use x86sim_core::{documents, instance};

pub const USAGE: &str = "  documents [list] [--folder F] [--json]
                                       what the Files app's On My iPhone holds (every level, sizes)
  documents add PATH... [--folder F]   copy files or folders from here into it (same name replaced; names
                                       match in any Unicode normalization)
  documents remove PATH                delete a file or folder from it";

pub fn run(inst: &instance::Instance, mut args: Vec<String>) -> Result<()> {
    let json = args.iter().any(|a| a == "--json");
    args.retain(|a| a != "--json");
    let folder = match args.iter().position(|a| a == "--folder") {
        Some(i) if i + 1 < args.len() => {
            let f = args.remove(i + 1);
            args.remove(i);
            f
        }
        Some(_) => bail!("--folder needs a folder"),
        None => String::new(),
    };
    let title = documents::title(inst);
    let show = |v: serde_json::Value| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    match args.first().map(String::as_str) {
        None | Some("list" | "ls") => {
            let (dir, entries) = documents::list(inst, &folder)?;
            if json {
                show(serde_json::json!({"phone": inst.name, "storage": title, "host_dir": dir, "entries": entries}));
            } else {
                println!("{}: {title} ({})", inst.name, dir.display());
                for e in &entries {
                    println!("  {}{}", e.path, if e.folder { "/".into() } else { format!("  {} bytes", e.bytes) });
                }
                if entries.is_empty() {
                    println!("  (empty)");
                }
            }
        }
        Some("add") => {
            let paths: Vec<std::path::PathBuf> = args[1..].iter().map(Into::into).collect();
            let added = documents::add(inst, &paths, &folder)?;
            if json {
                show(serde_json::json!({"phone": inst.name, "storage": title, "added": added}));
            } else {
                for e in &added {
                    println!("{}: added {} to {title}", inst.name, e.path);
                }
            }
        }
        Some("remove" | "rm") => {
            let Some(p) = args.get(1) else { bail!("documents remove PATH") };
            let e = documents::remove(inst, p)?;
            if json {
                show(serde_json::json!({"phone": inst.name, "storage": title, "removed": e}));
            } else {
                println!("{}: removed {} from {title}", inst.name, e.path);
            }
        }
        Some(o) => bail!("documents {o}: list, add or remove\n{USAGE}"),
    }
    Ok(())
}
