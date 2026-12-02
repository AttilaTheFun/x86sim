"""xcodebuild -resultStreamPath: the result stream Xcode 27.2 writes while it tests, one StreamedEvent per line.

Each line is an event in the same typed JSON xcresulttool prints (every value {"_type": {"_name": ...}, "_value": ...},
keys sorted, "/" written "\\/"): the invocation and its action starting, the action log's sections as Xcode opens
them (created, attached to their parent, their messages, their text, closed with their tail), the tests starting and
finishing, their issues, then the action and the invocation finishing.

x86Sim writes it from what goes into the result bundle (xcresult.Writer keeps the objects: the action log, the tests'
summaries, the records), in the order Xcode emits them: a section's text goes to the section and each one around it up
to the test process's (a test case's also to the action's top section, right after its own), as Xcode appends it.
"""
import json
import re

from xcresult import O, Ref, S, I, D, V, SUPER as _SUPER

SUPER = dict(_SUPER, ActionTestSummaryIdentifiableObject=["ActionAbstractTestSummary"])
# a suite whose tests each took less than this: Xcode gets their events in one go (Xcode 27.2: all its tests' starts as
# the suite is announced, their ends after the test bundle's suite ends)
FAST_TEST = 0.0012

PAYLOAD = "AnyStreamedEventPayload"
HEAD_KEYS = ("commandDetails", "domainType", "location", "runnablePath", "runnableUTI", "startTime", "subtitle",
             "suiteName", "testName", "title")
TAIL_KEYS = ("duration", "exitCode", "result", "summary", "testsPassedString", "wasSkipped")


def typ(name, sup=None):
    t = {"_name": name}
    chain = list(sup) if sup is not None else list(SUPER.get(name, []))
    if chain:
        t["_supertype"] = typ(chain[0], chain[1:])
    return t


def typedef(name, chain=None):
    chain = list(SUPER.get(name, [])) if chain is None else chain
    return O("TypeDefinition", name=S(name), supertype=typedef(chain[0], chain[1:]) if chain else None)


def line(name, payload_type, **fields):
    ev = {"_type": {"_name": "StreamedEvent"}, "name": js(S(name)),
          "structuredPayload": js(O(payload_type, **fields), [PAYLOAD])}
    # (NSJSONSerialization: keys sorted, no spaces, "/" escaped, the rest as UTF-8)
    return json.dumps(ev, sort_keys=True, ensure_ascii=False, separators=(",", ":")).replace("/", "\\/")


def part(o, keys, kind):
    """a section's head or tail: its fields of that part, typed <Section>Head / <Section>Tail"""
    f = {k: o.f.get(k) for k in keys if o.f.get(k) is not None}
    if kind == "Tail" and "exitCode" not in f and o.t == "ActivityLogCommandInvocationSection":
        f["exitCode"] = I(0)
    name = o.t + kind
    sup = [] if o.t == "ActivityLogSection" else ["ActivityLogSection" + kind]
    return O(name, **f), sup


class Stream:
    def __init__(self, w):
        self.w, self.out, self.n = w, [], 0
        self.info = O("StreamedActionResultInfo", actionIndex=I(w.stream_action_index), resultIndex=I(1))
        self.parent = {}
        self.announced = set()
        self.started_early = set()
        self.after_start, self.after_finish, self.batched = [], [], []
        self.issues = {}   # the test failures by test case ("Class.test()"), as the action's issues list them
        for iss in getattr(w, "issues", None) or []:
            n = iss.f.get("testCaseName")
            if n is not None:
                self.issues.setdefault(n.v, []).append(iss)

    def ev(self, name, payload, **f):
        self.out.append(line(name, payload, **f))

    def advisory(self, progress=None):
        self.ev("advisoryMessage", "AdvisoryMessageEventPayload", message=S("Testing…"),
                progress=D(progress) if progress is not None else None)

    def created(self, o, parent, head=None):
        self.n += 1
        idx = self.n
        h = head or o
        hd, sup = part(h, HEAD_KEYS, "Head")
        self.out.append(line("logSectionCreated", "LogSectionCreatedEventPayload", head=_typed(hd, sup),
                             resultInfo=self.info, sectionIndex=I(idx)))
        self.ev("logSectionAttached", "LogSectionAttachedEventPayload", childSectionIndex=I(idx),
                parentSectionIndex=I(parent), resultInfo=self.info)
        self.parent[idx] = parent
        return idx

    def messages(self, o, idx, only=None):
        for m in (o.f.get("messages") or []) if only is None else only:
            self.ev("logMessageEmitted", "LogMessageEmittedEventPayload", message=m, resultInfo=self.info,
                    sectionIndex=I(idx))

    def closed(self, o, idx):
        tl, sup = part(o, TAIL_KEYS, "Tail")
        self.out.append(line("logSectionClosed", "LogSectionClosedEventPayload", resultInfo=self.info,
                             sectionIndex=I(idx), tail=_typed(tl, sup)))

    def text(self, idx, chain, txt, case_top=False):
        """txt appended to section idx and each of chain (its ancestors up to the process's section); a test case's
        text also to the action's top section, right after its own (Xcode 27.2)"""
        if not txt:
            return
        for i in [idx] + ([1] if case_top else []) + chain:
            self.ev("logTextAppended", "LogTextAppendedEventPayload", resultInfo=self.info, sectionIndex=I(i),
                    text=S(txt))

    # -- the test run ----------------------------------------------------------------------------------------------

    def suite_started(self, o, starts=True):
        name = (o.f.get("suiteName").v if o.f.get("suiteName") else "")
        g = self.w.stream_groups.get(name)
        if g is not None and name not in self.announced:
            self.announced.add(name)
            self.ev("testSuiteStarted", "TestEventPayload", resultInfo=self.info, testIdentifier=started_group(g))
            if starts:
                self.early_starts(o)
        return g

    def early_starts(self, o):
        """a fast suite's tests' starts, all at once"""
        name = (o.f.get("suiteName").v if o.f.get("suiteName") else "")
        if not self.fast(o):
            return
        for k in o.f.get("subsections") or []:
            ident = "%s/%s" % (name, k.f["testName"].v)
            if ident not in self.started_early:
                self.started_early.add(ident)
                self.test_started(ident, k.f["testName"].v)

    def fast(self, o):
        """a class's suite whose tests all ran in under FAST_TEST each"""
        kids = o.f.get("subsections") or []
        if not kids or any(k.f.get("testName") is None for k in kids):
            return False
        return all(k.f.get("duration") is not None and float(k.f["duration"].v) < FAST_TEST for k in kids)

    def test_started(self, ident, test):
        self.ev("testStarted", "TestEventPayload", resultInfo=self.info,
                testIdentifier=O("ActionTestSummaryIdentifiableObject", identifier=S(ident), name=S(test)))

    def flush(self, which):
        q = getattr(self, which)
        setattr(self, which, [])
        for f in q:
            f()

    def suite(self, o, parent, chain, pending, before_end=None, next_suite=None):
        g = self.suite_started(o)
        idx = self.created(o, parent)
        out = o.f.get("emittedOutput").v if o.f.get("emittedOutput") else ""
        kids = o.f.get("subsections") or []
        first = next((k.f["emittedOutput"].v for k in kids if k.f.get("emittedOutput") and k.f["emittedOutput"].v), "")
        last = next((k.f["emittedOutput"].v for k in reversed(kids) if k.f.get("emittedOutput") and k.f["emittedOutput"].v), "")
        head_end = out.find(first) if first else -1
        head_txt = out[:head_end] if head_end > 0 else (out if not kids else _first_line(out))
        tail_start = out.rfind(last) + len(last) if last and out.rfind(last) >= 0 else len(out)
        tail_txt = out[tail_start:] if kids else ""
        self.text(idx, [idx2 for idx2 in chain], head_txt)
        self.messages(o, idx)
        # (Xcode 27.2: the suites a suite starts with are announced together, right after its own first line)
        k0 = kids[0] if kids else None
        while k0 is not None and k0.f.get("testName") is None:
            self.suite_started(k0)
            sub = k0.f.get("subsections") or []
            k0 = sub[0] if sub else None
        if kids and kids[0].f.get("testName") is None:
            self.advisory()
        for j, k in enumerate(kids):
            nxt = kids[j + 1] if j + 1 < len(kids) else next_suite
            if k.f.get("testName") is not None:
                self.case(k, idx, [idx] + chain, pending,
                          next_suite=next_suite if j == len(kids) - 1 else None)
            else:
                self.suite(k, idx, [idx] + chain, pending,
                           next_suite=nxt if nxt is not None and nxt.f.get("testName") is None else None)
        self.flush("after_start")
        self.flush("after_finish")
        if before_end:
            before_end()
        self.text(idx, chain, tail_txt)
        self.closed(o, idx)
        if g is not None:
            pending.append(g)
        name = o.f["suiteName"].v if o.f.get("suiteName") else ""
        if name.endswith(".xctest"):   # (the fast suites' test ends, once the bundle's suite ended)
            self.flush("batched")

    def case(self, o, parent, chain, pending, next_suite=None):
        suite = o.f["suiteName"].v if o.f.get("suiteName") else ""
        test = o.f["testName"].v
        ident = "%s/%s" % (suite, test)
        if ident not in self.started_early:
            self.test_started(ident, test)
        idx = self.created(o, parent, head=_case_head(o))
        out = o.f["emittedOutput"].v if o.f.get("emittedOutput") else ""
        msgs = list(o.f.get("messages") or [])
        for j, (kind, chunk) in enumerate(chunks(out)):
            if kind == "error" and msgs:
                self.messages(o, idx, [msgs.pop(0)])
            self.text(idx, chain, chunk, case_top=True)
            if j == 0:   # (a failed test's end arrives after the next test's first line, Xcode 27.2)
                self.flush("after_start")
        self.messages(o, idx, msgs)
        self.closed(o, idx)
        if next_suite is not None:   # (the next suite is announced as its suite's last test ends)
            self.suite_started(next_suite, starts=False)
        meta = self.w.stream_tests.get(ident)
        issues = self.issues.pop(_case_name(suite, test), [])

        def finished():
            if meta is not None:
                self.ev("testFinished", "TestFinishedEventPayload", resultInfo=self.info, test=meta)

        def emitted():
            for iss in issues:
                self.ev("issueEmitted", "IssueEmittedEventPayload", issue=iss, resultInfo=self.info,
                        severity=S("testFailure"))
        if ident in self.started_early:
            self.batched.append(finished)
            self.after_finish.append(emitted)
        elif issues:   # (its end after the next test's first line, its issues after the next test's end)
            self.after_start.append(finished)
            self.after_finish.append(emitted)
        else:
            finished()
            self.flush("after_finish")
        if next_suite is not None:
            self.early_starts(next_suite)


def _typed(o, sup):
    """an O whose JSON type gets the given supertype chain (a head / tail)"""
    return _Sup(o, sup)


class _Sup(O):
    __slots__ = ("sup",)

    def __init__(self, o, sup):
        super().__init__(o.t, **o.f)
        self.sup = sup


def js(x, sup=None):
    """a value in the stream's typed JSON (a head's / tail's supertype rides on its _Sup). By shape, not class: the
    writer may be xcresult.py run as a script, whose classes are __main__'s"""
    if isinstance(x, list):
        d = {"_type": {"_name": "Array"}}
        if x:
            d["_values"] = [js(e) for e in x]
        return d
    if hasattr(x, "v") and hasattr(x, "t") and not hasattr(x, "f"):
        return {"_type": {"_name": x.t}, "_value": x.v}
    if hasattr(x, "id") and hasattr(x, "target"):
        return js(O("Reference", id=S(x.id), targetType=typedef(x.target) if x.target else None))
    if hasattr(x, "f") and hasattr(x, "t"):
        d = {"_type": typ(x.t, getattr(x, "sup", None) if isinstance(x, _Sup) else sup)}
        for k, v in x.f.items():
            if v is not None:
                d[k] = js(v)
        return d
    raise TypeError("cannot encode %r" % (x,))


def _first_line(s):
    i = s.find("\n")
    return s if i < 0 else s[:i + 1]


def _case_head(o):
    """a test case's head as Xcode opens it: no location yet"""
    f = dict(o.f)
    f.pop("location", None)
    return O(o.t, **f)


def _case_name(suite, test):
    return "%s.%s" % (suite, test)


def chunks(out):
    """a test case's output as Xcode receives it (Xcode 27.2): its "started" line, each failure's line on its own (its
    message first), and the rest up to its end line together"""
    lines = out.splitlines(keepends=True)
    if not lines:
        return []
    res = [("start", lines[0])]
    pending = ""
    for ln in lines[1:]:
        if re.search(r":\d+: error: ", ln):
            if pending:
                res.append(("text", pending))
                pending = ""
            res.append(("error", ln))
        else:
            pending += ln
    if pending:
        res.append(("text", pending))
    return res


def started_group(g):
    """a suite's summary as its testSuiteStarted says it: no subtests, no time yet"""
    f = dict(g.f)
    f.update(duration=D(0.0), subtests=[])
    for k in ("activitySummaries", "documentation", "expectedFailures", "failureSummaries", "tags", "trackedIssues",
              "warningSummaries"):
        f.setdefault(k, [])
        if f[k] is None:
            f[k] = []
    return O(g.t, **f)


def worker_head(o):
    """a test process's section as Xcode opens it: titled with the process's name (its pid comes later)"""
    f = dict(o.f)
    if f.get("title") is not None:
        f["title"] = S(re.sub(r" \(\d+\)$", "", f["title"].v))
    return O(o.t, **f)


def stream(w, root_id):
    """the result stream's lines for Writer w (after its write(); root_id: the bundle's root record)"""
    st = Stream(w)
    st.ev("invocationStarted", "InvocationStartedEventPayload", metadata=w.stream_meta)
    rec = w.stream_record
    head = O("ActionRecordHead", **{k: v for k, v in rec.f.items()
                                    if k in ("runDestination", "schemeCommandName", "schemeTaskName", "startedTime",
                                             "title")})
    st.ev("actionStarted", "ActionStartedEventPayload", actionInfo=O("StreamedActionInfo", actionIndex=I(w.stream_action_index)),
          head=head)
    top = w.stream_log
    if top is not None:
        one = st.created(top, 0)
        tops = top.f.get("subsections") or []
        launch = next((x for x in tops if x.f.get("title") and x.f["title"].v == "Launch actions"), None)
        cov = next((x for x in tops if x.f.get("domainType") and
                    x.f["domainType"].v == "com.apple.dt.IDE.UnitTestLogSection.Coverage"), None)
        rest = [x for x in tops if x is not launch and x is not cov]
        ids = {}
        for x in [launch, cov] + rest:
            if x is not None:
                ids[id(x)] = st.created(x, one)
        st.messages(top, one)
        if cov is not None:
            st.messages(cov, ids[id(cov)])
        launches = list((launch.f.get("subsections") or [])) if launch is not None else []
        pending = []

        def target_launch(name):
            for x in list(launches):
                if x.f.get("title") and x.f["title"].v == "Launch %s" % name:
                    launches.remove(x)
                    return x
            return None

        def run_target(tg, parent):
            ti = st.created(tg, parent)
            name = tg.f["title"].v.replace("Test target ", "", 1) if tg.f.get("title") else ""
            lx = target_launch(name)
            lx_open = []
            for wk in tg.f.get("subsections") or []:
                wi = st.created(wk, ti, head=worker_head(wk))
                st.messages(wk, wi)
                kids = wk.f.get("subsections") or []
                diag = [k for k in kids if k.t == "ActivityLogCommandInvocationSection"]
                for d in diag:
                    di = st.created(d, wi)
                    st.messages(d, di)
                    st.closed(d, di)
                st.advisory()
                if lx is not None and not lx_open:
                    li = st.created(lx, ids[id(launch)])
                    st.messages(lx, li)
                    subs = lx.f.get("subsections") or []
                    for j, sub in enumerate(subs):
                        si = st.created(sub, li)
                        st.messages(sub, si)
                        if j < len(subs) - 1:
                            st.closed(sub, si)
                        else:
                            lx_open.append((sub, si))
                    lx_open.append((lx, li))
                    st.advisory()
                def close_launch():
                    for o, i in lx_open:
                        if o is not None:
                            st.closed(o, i)
                    lx_open[:] = [(None, None)]
                for k in kids:
                    if k in diag:
                        continue
                    st.suite(k, wi, [wi], pending, before_end=close_launch)
                close_launch()
                st.closed(wk, wi)
            st.closed(tg, ti)

        for x in rest:
            xi = ids[id(x)]
            st.messages(x, xi)
            for tg in x.f.get("subsections") or []:
                if tg.f.get("title") and tg.f["title"].v.startswith("Test target "):
                    run_target(tg, xi)
                else:
                    gi = st.created(tg, xi)
                    st.messages(tg, gi)
                    for t2 in tg.f.get("subsections") or []:
                        run_target(t2, gi)
                    st.closed(tg, gi)
            if x.f.get("title") and x.f["title"].v.startswith("Test target "):
                pass
            st.advisory(1.0)
            st.advisory()
            st.advisory(1.0)
            st.closed(x, xi)
        st.advisory(1.0)
        for g in pending:
            st.ev("testSuiteFinished", "TestEventPayload", resultInfo=st.info, testIdentifier=g)
        if cov is not None:
            ci = ids[id(cov)]
            subs = cov.f.get("subsections") or []
            held = None
            for sub in subs:
                si = st.created(sub, ci)
                st.messages(sub, si)
                if sub.f.get("title") and sub.f["title"].v == "Pre-processing target built products":
                    held = (sub, si)
                    continue
                st.closed(sub, si)
            if held:
                st.closed(*held)
        if launch is not None:
            st.closed(launch, ids[id(launch)])
        if cov is not None:
            st.closed(cov, ids[id(cov)])
    act = w.stream_action
    res = {k: v for k, v in act.f.items() if k not in ("logRef", "diagnosticsRef")}
    if res.get("coverage") is not None:   # (the stream's coverage: whether there is any, not where)
        res["coverage"] = O(res["coverage"].t, hasCoverageData=res["coverage"].f.get("hasCoverageData"))
    tail = O("ActionRecordTail", actionResult=O(act.t, **res),
             buildResult=O(w.stream_build.t, **{k: v for k, v in w.stream_build.f.items() if k != "logRef"}),
             endedTime=rec.f.get("endedTime"))
    st.ev("actionFinished", "ActionFinishedEventPayload", actionInfo=O("StreamedActionInfo", actionIndex=I(w.stream_action_index)),
          tail=tail)
    if top is not None:
        st.closed(top, 1)
    st.ev("invocationFinished", "InvocationFinishedEventPayload",
          recordRef=Ref(root_id, "ActionsInvocationRecord"))
    return st.out


def write(w, root_id, path):
    with open(path, "w", encoding="utf-8") as f:
        for ln in stream(w, root_id):
            f.write(ln + "\n")
