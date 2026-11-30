"""x86Sim XCTest parity suite: the differences from Apple that are tolerated, each with its reason. Every entry must
quote (doc) a phrase of docs/TESTING.md's "Differences from Xcode" section, where the difference is explained to users;
parity.py refuses to run when one does not, and reports entries that matched nothing (stale: delete them).

An entry matches a difference when all its given keys match:
  id         name
  plats      glob of the platform (default *)
  scenarios  glob of the scenario id (default *)
  artifact   glob of the artifact (stdout, summary, test_details, legacy, ...)
  field      regex searched in the field path (JSON artifacts) or "line N" (console)
  apple      regex searched in Apple's value (console: the lines)
  ours       regex searched in ours
  reason     why it can't (yet) match
  doc        phrase of docs/TESTING.md it corresponds to
"""
import fnmatch
import re

ENTRIES = [
]

_used = set()


def match(plat, sid, art, field, apple, ours):
    for e in ENTRIES:
        if not fnmatch.fnmatch(plat, e.get("plats", "*")) or not fnmatch.fnmatch(sid, e.get("scenarios", "*")):
            continue
        if not fnmatch.fnmatch(art, e.get("artifact", "*")):
            continue
        if "field" in e and not re.search(e["field"], field or ""):
            continue
        if "apple" in e and not re.search(e["apple"], apple or ""):
            continue
        if "ours" in e and not re.search(e["ours"], ours or ""):
            continue
        _used.add(e["id"])
        return e
    return None


def unused():
    return [e["id"] for e in ENTRIES if e["id"] not in _used]


def check_docs(path):
    text = open(path, encoding="utf-8").read()
    sec = text.split("### Differences from Xcode", 1)[-1].split("\n## ", 1)[0]
    flat = " ".join(sec.split())
    bad = [e["id"] for e in ENTRIES if " ".join(e["doc"].split()) not in flat]
    if bad:
        raise SystemExit("allowlist entries whose doc phrase is not in docs/TESTING.md's Differences from Xcode: %s"
                         % ", ".join(bad))
    for e in ENTRIES:
        if not e.get("reason"):
            raise SystemExit("allowlist entry %s has no reason" % e["id"])
