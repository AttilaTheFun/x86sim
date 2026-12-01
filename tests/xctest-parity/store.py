"""x86Sim XCTest parity suite: the reference store, Apple's own result bundles of each scenario (what Xcode wrote
about our fixtures on Apple's simulator: data, not Apple binaries), kept outside git: a content-addressed tarball per
platform, apple-<platform>-<sha256[:12]>.tar.xz, in ~/scratch/xctparity/store/ or fetched from
$XCTPARITY_STORE_URL/<name> (a release asset). golden/<platform>/store.json names it (file, sha256, size, what was
stripped). Big attachment payloads (screen recordings, > STRIP_OVER bytes) are cut to nothing, their id, size and
hash listed: the views of those bundles that export attachment files are not self-checked.

The self-check: Apple's stored bundles read again on Linux (xcresulttool in a device, xcrt.py) must give the goldens
exactly (the Mac's reading of the same bundles), so the Linux reader cannot drift.
"""
import hashlib
import json
import os
import shutil
import subprocess
import tarfile
import urllib.request

STRIP_OVER = 1 << 20
EXPORT_VIEWS = ("attachments_manifest", "attachments_files", "diagnostics")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def build(raw_base, plat, sids, store_dir, golden_dir, ctx=None):
    """raw_base/run/<plat>/<sid>/{R.xcresult, argv.json} -> the tarball (with _ctx.json: the Mac run's roots, which
    the masks need); golden/<plat>/store.json"""
    stage = os.path.join(store_dir, "stage-" + plat)
    shutil.rmtree(stage, ignore_errors=True)
    stripped = {}
    for sid in sids:
        src = os.path.join(raw_base, "run", plat, sid)
        b = os.path.join(src, "R.xcresult")
        if not os.path.isdir(b):
            continue
        dst = os.path.join(stage, sid)
        shutil.copytree(b, os.path.join(dst, "R.xcresult"), ignore=shutil.ignore_patterns("database.sqlite3*"))
        for n in ("argv.json",):
            if os.path.exists(os.path.join(src, n)):
                shutil.copy(os.path.join(src, n), dst)
        data = os.path.join(dst, "R.xcresult", "Data")
        for n in sorted(os.listdir(data)) if os.path.isdir(data) else []:
            p = os.path.join(data, n)
            if os.path.getsize(p) > STRIP_OVER:
                stripped.setdefault(sid, []).append({"object": n, "size": os.path.getsize(p), "sha256": sha256(p)})
                open(p, "wb").close()
    os.makedirs(stage, exist_ok=True)
    with open(os.path.join(stage, "_ctx.json"), "w") as f:
        json.dump(ctx or {}, f)
    os.makedirs(store_dir, exist_ok=True)
    tmp = os.path.join(store_dir, "apple-%s.tmp.tar.xz" % plat)
    with tarfile.open(tmp, "w:xz") as t:
        for sid in sorted(os.listdir(stage)):
            t.add(os.path.join(stage, sid), arcname=sid)
    digest = sha256(tmp)
    name = "apple-%s-%s.tar.xz" % (plat, digest[:12])
    os.replace(tmp, os.path.join(store_dir, name))
    shutil.rmtree(stage, ignore_errors=True)
    info = {"file": name, "sha256": digest, "size": os.path.getsize(os.path.join(store_dir, name)),
            "scenarios": sorted(s for s in sids if os.path.isdir(os.path.join(raw_base, "run", plat, s, "R.xcresult"))),
            "stripped": stripped, "strip_over": STRIP_OVER}
    os.makedirs(golden_dir, exist_ok=True)
    with open(os.path.join(golden_dir, "store.json"), "w") as f:
        json.dump(info, f, indent=1, sort_keys=True)
        f.write("\n")
    return info


def ensure(golden_dir, store_dir):
    """the store's files unpacked (store_dir/<name without .tar.xz>/<sid>/...), or None (no store.json, not here and
    not fetchable)"""
    try:
        info = json.load(open(os.path.join(golden_dir, "store.json")))
    except (OSError, ValueError):
        return None, None
    tar = os.path.join(store_dir, info["file"])
    out = tar[:-len(".tar.xz")]
    if os.path.isdir(out):
        return out, info
    if not os.path.exists(tar) and os.environ.get("XCTPARITY_STORE_URL"):
        os.makedirs(store_dir, exist_ok=True)
        url = os.environ["XCTPARITY_STORE_URL"].rstrip("/") + "/" + info["file"]
        with urllib.request.urlopen(url, timeout=120) as r, open(tar + ".part", "wb") as f:
            shutil.copyfileobj(r, f)
        os.replace(tar + ".part", tar)
    if not os.path.exists(tar):
        return None, info
    if sha256(tar) != info["sha256"]:
        raise SystemExit("reference store %s: its sha256 is not store.json's" % tar)
    with tarfile.open(tar) as t:
        t.extractall(out + ".part", filter="data")
    os.replace(out + ".part", out)
    return out, info
