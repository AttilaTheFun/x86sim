// The device page's side panel: the overview, then folds that remember whether they are open. Server: share/device.rs
// (detail, logs, features, GPU, simulate), axapi.rs, netapi.rs, inspect.rs, hub/mod.rs (Advanced, install, clone,
// erase), server.rs (pairing, share links).
import * as React from "react";
import { UploadIcon, ZapIcon } from "lucide-react";
import { api, phonePath, upload, withToken, type Phone } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast, copy } from "@/lib/toast";
import { fmtMem, fmtUp, saveText, stamp } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Checkbox } from "@/components/ui/checkbox";
import { Slider } from "@/components/ui/slider";
import { Bar, Busy, ErrorLine, Fold, KV, Pick, Seg, StateBadge, Tip } from "@/components/kit";
import { openDialog } from "@/pages/DeviceDialogs";
import type { View } from "./PhoneView";

type Detail = { phase: string; memory_mb: number | null; cpu_pct: number | null; uptime_s: number | null; screen: [number, number] | null; processes: number | null; procs: { pid: number; name: string; memory_mb: number; cpu_pct: number }[];
  gpu: { pid: number; memory_mb: number; cpu_pct: number; users: number; name?: string; short?: string; driver?: string; buffers?: { summary: string; copying: boolean; shared: number; udmabuf: number; copied: number } } | null; needs_restart: boolean };

const DetailCtx = React.createContext<Detail | null>(null);

function Field({ label, tip, children }: { label: string; tip?: string; children: React.ReactNode }) {
  return <div className="flex flex-col gap-1.5"><Tip text={tip}><span className="self-start text-xs font-medium text-muted-foreground">{label}</span></Tip>{children}</div>;
}
function SwRow({ label, tip, children }: { label: string; tip?: string; children: React.ReactNode }) {
  return <div className="flex items-center gap-2"><Tip text={tip}><span className="flex-1 text-sm">{label}</span></Tip>{children}</div>;
}
function Restart({ v }: { v: View }) {
  const { reloadPhones } = useHub();
  return (
    <div className="flex items-center gap-2 rounded-lg border border-warning/40 bg-warning/8 px-3 py-2 text-sm">
      <span className="flex-1">Restart to apply</span>
      <Button size="xs" variant="outline" onClick={async () => { try { await api(phonePath(v.id, "restart"), {}); toast("Restarting…"); reloadPhones(); } catch (e: any) { toast(e.message, "error"); } }}>Restart now</Button>
    </div>
  );
}

export function SidePanels({ v }: { v: View }) {
  const [detail, setDetail] = React.useState<Detail | null>(null);
  React.useEffect(() => {
    let alive = true;
    const load = () => api<Detail>(phonePath(v.id, "detail")).then((d) => alive && setDetail(d)).catch(() => {});
    load();
    const iv = setInterval(() => !document.hidden && load(), 3000);
    return () => { alive = false; clearInterval(iv); };
  }, [v.id]);
  const p = v.hello?.platform || v.phone?.platform;
  const { me } = useHub();
  return (
    <DetailCtx.Provider value={detail}>
      <Overview />
      {v.control && p === "tvos" ? <Fold id="remote" title="Siri Remote" defaultOpen><Remote v={v} /></Fold> : null}
      {v.control && p === "ios" && v.hello?.two_screens ? <Fold id="hinge" title="Hinge" defaultOpen><HingePanel v={v} /></Fold> : null}
      {v.control && !me.phone && v.phone?.pairable ? <PairFold v={v} /> : null}
      {v.control && p === "ios" ? <Features v={v} /> : null}
      {v.control ? <Gpu v={v} /> : null}
      {v.control ? <Logs v={v} /> : null}
      {v.control && p === "ios" ? <Network v={v} /> : null}
      {v.owner ? <ShareFold v={v} /> : null}
      <Fold id="ax" title="Accessibility"><AxPanel v={v} /></Fold>
      {v.control && p !== "watchos" ? <Fold id="web" title="Web Inspector"><WebPanel v={v} /></Fold> : null}
      <Fold id="perf" title="Performance"><Perf v={v} /></Fold>
      {v.control ? <Simulate v={v} /> : null}
      {v.owner ? <Advanced v={v} /> : null}
      <Fold id="av" title="Sound and stream"><SoundStream v={v} /></Fold>
      {v.control ? <Fold id="keys" title="Keyboard and mouse"><Keys platform={p} /></Fold> : null}
    </DetailCtx.Provider>
  );
}

// ---- overview: memory, CPU, uptime; the GPU helper apart; screen and processes
function Overview() {
  const d = React.useContext(DetailCtx);
  const on = !!d && d.phase !== "Off";
  const g = on ? d!.gpu : null;
  const b = g?.buffers;
  const tile = (l: string, val: string) => <div className="rounded-lg border bg-card px-3 py-2"><div className="text-[11px] text-muted-foreground">{l}</div><div className="text-sm font-semibold tabular-nums">{val}</div></div>;
  return (
    <div className="flex flex-col gap-2 border-b p-4">
      <div className="grid grid-cols-3 gap-2">
        {tile("Memory", on && d!.memory_mb ? fmtMem(d!.memory_mb) : "–")}
        {tile("CPU", on && d!.cpu_pct != null ? Math.round(d!.cpu_pct) + "%" : "–")}
        {tile("Up for", on ? fmtUp(d!.uptime_s) : "–")}
      </div>
      {g ? <Tip text={(g.name ? `${g.name}${g.driver ? ` · ${g.driver}` : ""}\n` : "") + "mtlvk runs every Metal call on Vulkan. It is not in this device's memory."}>
        <span className="self-start text-xs text-muted-foreground">+ {fmtMem(g.memory_mb)} GPU helper{g.short ? ` · ${g.short}` : ""}{g.users > 1 ? ` · ${g.users} devices` : ""}</span></Tip> : null}
      {d?.screen ? <KV k="Screen" v={`${d.screen[0]} × ${d.screen[1]} pixels`} /> : null}
      {on && d!.processes != null ? <KV k="Processes" v={String(d!.processes)} /> : null}
      {b ? <KV k="Buffers" v={<span className={b.copying ? "text-warning-foreground" : ""}>{b.copying ? (b.shared + b.udmabuf > 0 ? "Partly copied" : "Copied") : b.udmabuf > 0 ? "Shared · udmabuf" : "Shared"}</span>} tip={`${b.summary} · shared ${b.shared} · udmabuf ${b.udmabuf} · copied ${b.copied}`} /> : null}
    </div>
  );
}

// ---- Siri Remote (tvOS): the clickpad's directions and its centre, held like keys
function Remote({ v }: { v: View }) {
  const k = (u: number, label: string, title: string) => (
    <Tip text={title}><Button size="sm" variant="outline" className="size-10 p-0"
      onPointerDown={(e) => { e.preventDefault(); (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); v.engine?.send({ t: "key", u, d: true }); }}
      onPointerUp={() => v.engine?.send({ t: "key", u, d: false })} onPointerCancel={() => v.engine?.send({ t: "key", u, d: false })}>{label}</Button></Tip>
  );
  return (
    <div className="grid w-fit grid-cols-3 gap-1.5">
      <span />{k(0x52, "▲", "Up")}<span />
      {k(0x50, "◀", "Left")}{k(0x28, "●", "Select")}{k(0x4f, "▶", "Right")}
      <span />{k(0x51, "▼", "Down")}<span />
    </div>
  );
}

// ---- the hinge of a two-screen phone: a slider from folded to flat (85°: the inner screen takes over), the poses
export function HingePanel({ v }: { v: View }) {
  const e = v.engine;
  const [cur, setCur] = React.useState<number>(Number(v.state?.hinge ?? v.hello?.hinge ?? 180));
  const [orient, setOrient] = React.useState<string | null>(v.state?.orientation ?? v.hello?.orientation ?? null);
  const sentAt = React.useRef(0);
  const held = React.useRef(false);
  const pend = React.useRef(0);
  React.useEffect(() => {
    if (!e) return;
    const f = (deg: number, o?: string) => {
      if (o) setOrient(o);
      const since = performance.now() - sentAt.current;
      if (held.current || since < 1000) return;
      setCur((c) => (since < 3000 && Math.abs(deg - c) > 1.5 ? c : deg));
    };
    e.hingeSyncs.add(f);
    return () => { e.hingeSyncs.delete(f); };
  }, [e]);
  const word = (x: number) => (x < 10 ? "closed" : x < 85 ? "half open" : x < 170 ? "open" : "flat");
  const poses = v.hello?.poses || [];
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        <Slider className="flex-1" min={0} max={180} step={1} value={cur} aria-label="Hinge angle"
          onPointerDown={() => { held.current = true; }} onPointerUp={() => { held.current = false; }}
          onValueChange={(x) => {
            const d = Array.isArray(x) ? x[0] : x;
            setCur(d);
            clearTimeout(pend.current);
            const go = () => { sentAt.current = performance.now(); e?.hinge(d); };
            if (performance.now() - sentAt.current >= 40) go(); else pend.current = window.setTimeout(go, 40);
          }} />
        <Tip text="85°: the inner screen takes over above this, the outer one below"><span className="w-28 text-xs text-muted-foreground tabular-nums">{Math.round(cur)}° · {word(cur)}</span></Tip>
      </div>
      <div className="flex flex-wrap gap-1.5">
        {poses.map((ps) => {
          const on = Math.abs(cur - ps.angle) < 1 && (!ps.orientation || !orient || ps.orientation === orient);
          return <Button key={ps.key} size="xs" variant={on ? "default" : "outline"} onClick={() => { sentAt.current = performance.now(); e?.pose(ps); setCur(ps.angle); if (ps.orientation) setOrient(ps.orientation); }}>{ps.label}</Button>;
        })}
        <Button size="xs" variant="ghost" onClick={() => e?.resetView()}>Reset the view</Button>
      </div>
    </div>
  );
}

// ---- Pair: the watch / iPhone pairing (core pairs.rs)
function PairFold({ v }: { v: View }) {
  const { phones, reloadPhones } = useHub();
  const d = v.phone!;
  const mine = d.pairs || [];
  const isWatch = d.platform === "watchos";
  const free = isWatch ? phones.filter((x) => x.platform === "ios" && x.pairable) : phones.filter((x) => x.platform === "watchos" && !(x.pairs || []).length);
  const [sel, setSel] = React.useState<string>(isWatch ? free[0]?.id || "" : "new");
  const act = async (what: string, body: object) => {
    try {
      const r = await api<{ restarting?: string[] }>(phonePath(d.id, what), body);
      toast(r.restarting?.length ? "Restarting " + r.restarting.join(", ") + "…" : what === "pair" ? "Paired" : what === "unpair" ? "Unpaired" : "Done");
    } catch (e: any) { toast(e.message, "error"); }
    reloadPhones();
  };
  return (
    <Fold id="pair" title="Pair" defaultOpen summary={d.pair ? d.pair.peer_name : mine.length ? "Inactive" : ""}>
      {mine.map((pr) => (
        <div key={pr.id} className="flex flex-wrap items-center gap-2 text-sm">
          {pr.peer ? <a href={"#/phone/" + encodeURIComponent(pr.peer)} className="min-w-0 flex-1 truncate font-medium hover:underline" title={pr.id}>{pr.peer_name}</a> : <span className="flex-1 text-muted-foreground">{pr.peer_name}</span>}
          <StateBadge tone={pr.active ? "success" : "secondary"} tip={pr.active ? "The iPhone's active pair" : "Not the iPhone's active pair"}>{pr.active ? "Active" : "Inactive"}</StateBadge>
          {!pr.active ? <Button size="xs" variant="outline" onClick={() => act("pair_activate", { pair: pr.id })}>Make active</Button> : null}
          <Tip text="Start and stop both devices together"><label className="flex items-center gap-1.5 text-xs"><Checkbox checked={pr.together} onCheckedChange={(c) => act("pair_set", { pair: pr.id, together: !!c })} />Together</label></Tip>
          <Button size="xs" variant="destructive-outline" onClick={() => act("unpair", { pair: pr.id })}>Unpair</Button>
        </div>
      ))}
      {d.pair_pending && d.state === "running" ? (
        <div className="flex items-center gap-2"><StateBadge tone="warning" tip="Pairing changed since this device started">Restart pending</StateBadge><Button size="xs" onClick={() => act("pair_apply", {})}>Restart to apply</Button></div>
      ) : null}
      {!(isWatch && mine.length) ? (
        <div className="flex items-center gap-2">
          <Pick value={sel} onChange={setSel} label={isWatch ? "iPhone" : "Watch"} className="min-w-0 flex-1"
            items={[...(isWatch ? [] : [{ value: "new", label: "New watch", title: "A watch made for this iPhone: its watchOS version, the newest model" }]), ...free.map((x: Phone) => ({ value: x.id, label: x.name, title: `${x.model} · ${x.os}` }))]} />
          <Tip text={isWatch ? "Pair with this iPhone" : "Pair a watch (New watch: one made for this iPhone)"}>
            <Button size="sm" disabled={isWatch && !free.length} onClick={() => act("pair", isWatch ? { phone: sel } : { watch: sel })}>Pair</Button>
          </Tip>
        </div>
      ) : null}
    </Fold>
  );
}

// ---- Features (iPhone, iPad): the set, each switch, what it saves; restart to apply
type Feat = { id: string; title: string; desc: string; tech: string; enabled: boolean; default: boolean; cost_mb: number };
function Features({ v }: { v: View }) {
  const [f, setF] = React.useState<{ preset: string; features: Feat[]; needs_restart: boolean; running: boolean } | null>(null);
  const load = React.useCallback(() => api(phonePath(v.id, "features")).then(setF).catch((e) => toast(e.message, "error")), [v.id]);
  React.useEffect(() => { load(); }, [load]);
  const set = async (b: object) => { try { setF(await api(phonePath(v.id, "features"), b)); } catch (e: any) { toast(e.message, "error"); } };
  const off = f?.features.filter((x) => !x.enabled) || [];
  const name = f ? ({ full: "Full set", lean: "Lean set", minimal: "Minimal set" } as Record<string, string>)[f.preset] || (off.length ? "Custom" : "Everything on") : "";
  const saving = f ? f.features.filter((x) => !x.enabled && x.default).reduce((a, x) => a + x.cost_mb, 0) : 0;
  return (
    <Fold id="features" title="Features" summary={f ? <Tip text={off.length ? "Off: " + off.map((x) => x.title).join(", ") : ""}><span>{off.length ? `${name} · ${off.length} off` : name}</span></Tip> : null}>
      {!f ? <Busy text="Reading…" /> : (
        <>
          <Seg value={f.preset} onChange={(preset) => set({ preset })} items={[["full", "Full"], ["lean", "Lean"], ["minimal", "Minimal"]]} />
          <div className="flex flex-col gap-1">
            {f.features.map((x) => {
              const i = x.desc.indexOf("Off:");
              const what = i >= 0 ? x.desc.slice(0, i).trim() : x.desc, lose = i >= 0 ? x.desc.slice(i + 4).trim() : "";
              return (
                <div key={x.id} className="flex items-center gap-2 py-0.5">
                  <Tip text={[what, lose ? "Off: " + lose : "", x.tech ? "\n" + x.tech : ""].filter(Boolean).join("\n")}><span className="flex-1 truncate text-sm">{x.title}</span></Tip>
                  {x.cost_mb > 0 ? <span className="text-xs text-muted-foreground tabular-nums">{x.cost_mb} MB</span> : null}
                  <Switch checked={x.enabled} aria-label={x.title} onCheckedChange={(on) => set({ id: x.id, on })} />
                </div>
              );
            })}
          </div>
          {saving > 0 ? <span className="text-xs text-muted-foreground">Saving {saving} MB</span> : null}
          {f.needs_restart && f.running ? <Restart v={v} /> : null}
        </>
      )}
    </Fold>
  );
}

// ---- GPU: the GPU this device renders on; applies at the next start
function Gpu({ v }: { v: View }) {
  const [g, setG] = React.useState<{ gpu: string; label: string; metal: boolean; choices: { value: string; label: string }[]; renders_on: string | null; needs_restart: boolean; running: boolean } | null>(null);
  React.useEffect(() => { api(phonePath(v.id, "gpu")).then(setG).catch(() => {}); }, [v.id]);
  const set = async (gpu: string) => { try { const r = await api<any>(phonePath(v.id, "gpu"), { gpu }); setG(r); toast("GPU: " + r.label); } catch (e: any) { toast(e.message, "error"); } };
  return (
    <Fold id="gpu" title="GPU" summary={g?.label}>
      {!g ? <Busy text="Reading…" /> : (
        <>
          <Field label="GPU" tip="MTLVK_DEVICE_ID: the GPU Metal runs on; devices on the same GPU share one helper · Applies at next start">
            <Tip text="Auto: a discrete GPU first · CPU: no GPU, slow"><span><Pick value={g.gpu} onChange={set} disabled={!g.metal} label="GPU" className="w-full"
              items={[...(g.choices.some((c) => c.value === g.gpu) ? [] : [{ value: g.gpu, label: g.label }]), ...g.choices]} /></span></Tip>
          </Field>
          {g.renders_on ? <KV k="Now" v={g.renders_on} /> : null}
          {g.needs_restart && g.running ? <Restart v={v} /> : null}
        </>
      )}
    </Fold>
  );
}

// ---- Logs: a live tail, filtered by text or process and by group
const GROUPS = ["System", "Translator", "Boot", "Graphics", "Memory"];
type Line = { n: number; group: string; source: string; time: string; text: string };
function Logs({ v }: { v: View }) {
  const [open, setOpen] = React.useState(false);
  return <Fold id="logs" title="Logs" onOpen={setOpen}>{open ? <LogsBody v={v} /> : null}</Fold>;
}
function LogsBody({ v }: { v: View }) {
  const [lines, setLines] = React.useState<Line[]>([]);
  const [group, setGroup] = React.useState("");
  const [q, setQ] = React.useState("");
  const [qq, setQq] = React.useState("");
  const [paused, setPaused] = React.useState(false);
  const [groups, setGroups] = React.useState<string[]>([]);
  const [msg, setMsg] = React.useState("Reading…");
  const box = React.useRef<HTMLDivElement>(null);
  const last = React.useRef(0);
  const gen = React.useRef(0);
  React.useEffect(() => { const t = setTimeout(() => setQq(q.trim()), 250); return () => clearTimeout(t); }, [q]);
  React.useEffect(() => {
    gen.current++;
    const g = gen.current;
    last.current = 0;
    setLines([]);
    setMsg("Reading…");
    let busy = false;
    const poll = async () => {
      if (busy || paused || document.hidden) return;
      busy = true;
      try {
        const r = await api<{ last: number; groups: string[]; lines: Line[] }>(phonePath(v.id, "logs?") + new URLSearchParams({ after: String(last.current), group, q: qq }));
        if (g !== gen.current) return;
        if (r.last < last.current) { last.current = 0; setLines([]); return; }
        last.current = r.last;
        setGroups(r.groups);
        if (r.lines.length) {
          const el = box.current;
          const stick = !el || el.scrollHeight - el.scrollTop - el.clientHeight < 40;
          setLines((o) => [...o, ...r.lines].slice(-2000));
          if (stick) requestAnimationFrame(() => { if (box.current) box.current.scrollTop = box.current.scrollHeight; });
        } else setMsg(qq || group ? "Nothing matches" : "Nothing yet");
      } catch (e: any) { if (g === gen.current) setMsg(e.message); } finally { busy = false; }
    };
    poll();
    const iv = setInterval(poll, 1000);
    return () => clearInterval(iv);
  }, [v.id, group, qq, paused]);
  const text = () => lines.map((l) => `${l.source}: ${l.text}`).join("\n");
  return (
    <>
      <div className="flex flex-wrap items-center gap-1.5">
        <Tip text="Show only lines with this text, or from this process"><Input size="sm" className="min-w-0 flex-1" placeholder="Filter text or process" value={q} onChange={(e) => setQ(e.target.value)} aria-label="Filter logs" /></Tip>
        <Pick value={group} onChange={setGroup} label="Which logs" className="min-w-28"
          items={[{ value: "", label: "All logs" }, ...GROUPS.map((g) => ({ value: g, label: g, disabled: !groups.includes(g) && g !== group }))]} />
      </div>
      <div className="flex flex-wrap gap-1.5">
        <Tip text={paused ? "Follow new lines again" : "Stop following new lines"}><Button size="xs" variant={paused ? "default" : "outline"} onClick={() => setPaused(!paused)}>{paused ? "Follow" : "Pause"}</Button></Tip>
        <Tip text="Copy the lines shown"><Button size="xs" variant="outline" onClick={() => copy(text())}>Copy</Button></Tip>
        <Tip text="Save the lines shown as a text file"><Button size="xs" variant="outline" onClick={() => saveText(`x86Sim logs ${v.hello?.name || v.id} ${stamp()}.txt`, text() + "\n")}>Save</Button></Tip>
        <Tip text="Clear the lines shown here (the log files stay)"><Button size="xs" variant="outline" onClick={() => { setLines([]); setMsg("Nothing new yet"); }}>Clear</Button></Tip>
      </div>
      <div ref={box} role="log" className="h-72 overflow-auto rounded-lg border bg-muted/40 p-2 font-mono text-[11px] leading-snug">
        {lines.length ? lines.map((l) => {
          const low = l.text.toLowerCase();
          return (
            <div key={l.n} className="flex gap-2" title={`${l.source} · ${l.group}`}>
              <span className="shrink-0 text-muted-foreground">{l.time}</span>
              <span className="shrink-0 text-info-foreground">{l.source}</span>
              <span className={cn("min-w-0 break-words", /error|fail|crash/.test(low) ? "text-destructive-foreground" : low.includes("warn") ? "text-warning-foreground" : "")}>{l.text}</span>
            </div>
          );
        }) : <div className="text-muted-foreground">{msg}</div>}
      </div>
    </>
  );
}

// ---- Network: an app's requests (host/simnet), capture on / off, details, mocks
type NetEntry = { id: string; ts: number; end_ts?: number; pending?: boolean; status?: number | null; kind?: string; method: string; url: string; duration_ms?: number | null; mock?: string; line: string };
function Network({ v }: { v: View }) {
  const [open, setOpen] = React.useState(false);
  return <Fold id="network" title="Network" onOpen={setOpen}>{open ? <NetBody v={v} /> : null}</Fold>;
}
function NetBody({ v }: { v: View }) {
  const base = phonePath(v.id, "net/");
  const [apps, setApps] = React.useState<{ bundle_id: string; name: string; user: boolean }[]>([]);
  const [cap, setCap] = React.useState("");
  const [filter, setFilter] = React.useState("");
  const [ff, setFf] = React.useState("");
  const [app, setApp] = React.useState("");
  const [entries, setEntries] = React.useState<NetEntry[]>([]);
  const [meta, setMeta] = React.useState<{ apps: string[]; captures: { app: string }[]; mocks: string[] }>({ apps: [], captures: [], mocks: [] });
  const [sel, setSel] = React.useState<string | null>(null);
  const [detail, setDetail] = React.useState<any>(null);
  const last = React.useRef(0);
  const gen = React.useRef(0);
  const listRef = React.useRef<HTMLDivElement>(null);
  const nameOf = (b: string) => apps.find((a) => a.bundle_id === b)?.name || b;
  const loadApps = () => api<{ apps: any[] }>(base + "apps").then((r) => setApps(r.apps)).catch(() => {});
  React.useEffect(() => { loadApps(); }, [v.id]); // eslint-disable-line react-hooks/exhaustive-deps
  React.useEffect(() => { const t = setTimeout(() => setFf(filter.trim()), 250); return () => clearTimeout(t); }, [filter]);
  React.useEffect(() => {
    gen.current++;
    const g = gen.current;
    last.current = 0;
    setEntries([]);
    let busy = false;
    let cur: NetEntry[] = [];
    const poll = async () => {
      if (busy || document.hidden) return;
      busy = true;
      try {
        const r = await api<any>(base + "log?" + new URLSearchParams({ after: String(last.current), filter: ff, app }));
        if (g !== gen.current) return;
        const byId = new Map(cur.map((e) => [e.id, e]));
        for (const e of r.entries) byId.set(e.id, e);
        cur = [...byId.values()].sort((a, b) => a.ts - b.ts).slice(-500);
        const pend = cur.filter((e) => e.pending);
        const ends = cur.filter((e) => !e.pending).map((e) => e.end_ts ?? e.ts);
        last.current = pend.length ? Math.min(...pend.map((e) => e.ts)) - 1e-3 : ends.length ? Math.max(last.current, ...ends) : last.current;
        const el = listRef.current;
        const stick = !el || el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        setEntries(cur);
        setMeta({ apps: r.apps, captures: r.captures, mocks: r.mocks });
        if (stick) requestAnimationFrame(() => { if (listRef.current) listRef.current.scrollTop = listRef.current.scrollHeight; });
      } catch {} finally { busy = false; }
    };
    poll();
    const iv = setInterval(poll, 1500);
    return () => clearInterval(iv);
  }, [v.id, ff, app]); // eslint-disable-line react-hooks/exhaustive-deps
  const capture = async (bundle: string, on: boolean, relaunch: boolean) => {
    if (!bundle) return toast("Choose an app");
    try {
      const r = await api<any>(base + "capture", { app: bundle, on, relaunch });
      toast(on ? (r.hooked === false ? "Capture on · Hook not started" : `Capturing ${nameOf(bundle)}`) : `Capture off for ${nameOf(bundle)}`);
    } catch (e: any) { toast(e.message, "error"); }
  };
  const show = async (id: string) => {
    setSel(id);
    try { setDetail(await api(base + "request?id=" + encodeURIComponent(id))); } catch (e: any) { toast(e.message, "error"); }
  };
  const lines = (es: NetEntry[]) => es.map((e) => e.line).join("\n");
  const mine = apps.filter((a) => a.user);
  const r = detail;
  const q = (t: string) => "'" + String(t).replace(/'/g, "'\\''") + "'";
  const curl = () => r ? ["curl -X " + (r.method || "GET"), q(r.url), ...Object.entries(r.req_headers || {}).map(([k, val]) => "-H " + q(`${k}: ${val}`)), ...(r.req_body != null && !r.req_body_b64 ? ["--data-raw " + q(r.req_body)] : [])].join(" ") : "";
  const kv = (o: any) => <pre className="max-h-40 overflow-auto rounded bg-muted p-2 text-[11px] whitespace-pre-wrap">{Object.entries(o || {}).map(([k, val]) => `${k}: ${val}`).join("\n") || "–"}</pre>;
  const bodyOf = (b: string | null, b64: boolean, size: number, trunc: boolean) => <pre className="max-h-40 overflow-auto rounded bg-muted p-2 text-[11px] whitespace-pre-wrap">{b == null ? (size ? `${size} bytes (not kept)` : "–") : b64 ? `(${size} bytes, base64${trunc ? ", cut" : ""})\n` + b.slice(0, 4000) : b + (trunc ? "\n… (cut)" : "")}</pre>;
  const t = r?.timing || {};
  return (
    <>
      {meta.captures.map((c) => (
        <div key={c.app} className="flex items-center gap-2 text-sm"><span className="flex-1 truncate" title={c.app}>{nameOf(c.app)}</span>
          <Tip text="Capture off for this app"><Button size="xs" variant="outline" onClick={() => capture(c.app, false, false)}>Stop</Button></Tip></div>
      ))}
      <div className="flex items-center gap-1.5" onPointerDown={loadApps}>
        <Pick value={cap} onChange={setCap} label="App to capture" className="min-w-0 flex-1" placeholder={mine.length ? "Choose an app" : "No installed apps"}
          items={mine.map((a) => ({ value: a.bundle_id, label: a.name, title: a.bundle_id }))} />
        <Tip text="Its requests from a fresh launch, HTTPS in the clear (URLSession; other stacks as connections)"><Button size="sm" variant="outline" onClick={() => capture(cap, true, true)}>Capture + relaunch</Button></Tip>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <Tip text="Words, status:4xx, method:POST, error"><Input size="sm" className="min-w-0 flex-1" placeholder="Filter" value={filter} onChange={(e) => setFilter(e.target.value)} aria-label="Filter requests" /></Tip>
        <Pick value={app} onChange={setApp} label="Which app" className="min-w-28" items={[{ value: "", label: "All apps" }, ...meta.apps.map((a) => ({ value: a, label: nameOf(a), title: a }))]} />
      </div>
      <div className="flex flex-wrap gap-1.5">
        <Tip text="Copy the requests shown"><Button size="xs" variant="outline" onClick={() => copy(lines(entries))}>Copy</Button></Tip>
        <Tip text="Save the requests shown as a text file"><Button size="xs" variant="outline" onClick={() => saveText(`x86Sim requests ${v.hello?.name || v.id} ${stamp()}.txt`, lines(entries) + "\n")}>Save</Button></Tip>
        <Tip text="Empty the recorded requests"><Button size="xs" variant="outline" onClick={async () => { try { await api(base + "clear", { app: app || undefined }); setEntries([]); last.current = 0; } catch (e: any) { toast(e.message, "error"); } }}>Clear</Button></Tip>
      </div>
      <div ref={listRef} role="list" className="max-h-72 overflow-auto rounded-lg border font-mono text-[11px]">
        {entries.length ? entries.map((e) => {
          const st = e.pending ? "…" : e.status != null ? String(e.status) : e.kind === "conn" ? "conn" : "ERR";
          const bad = !e.pending && ((e.status ?? 0) >= 400 || (e.status == null && e.kind !== "conn"));
          return (
            <div key={e.id} role="listitem" title={e.line} onClick={() => show(e.id)} className={cn("grid cursor-pointer grid-cols-[2.5rem_3rem_1fr_3.5rem] gap-2 px-2 py-1 hover:bg-accent", sel === e.id && "bg-accent")}>
              <span className={bad ? "text-destructive-foreground" : (e.status ?? 0) >= 300 ? "text-warning-foreground" : ""}>{st}</span>
              <span>{e.method}</span>
              <span className={cn("truncate", e.mock && "text-info-foreground")}>{(e.mock ? `[${e.mock}] ` : "") + e.url}</span>
              <span className="text-right text-muted-foreground">{e.duration_ms != null ? Math.round(e.duration_ms) + " ms" : ""}</span>
            </div>
          );
        }) : <div className="p-2 text-muted-foreground">{filter || app ? "Nothing matches" : "No requests yet"}</div>}
      </div>
      {r ? (
        <div className="flex flex-col gap-1.5 text-xs">
          <div className="font-medium break-all">{r.method || r.proto || ""} {r.url || `${r.host}:${r.port}`}</div>
          {r.kind !== "conn" ? <div className="flex gap-1.5"><Button size="xs" variant="outline" onClick={() => copy(r.url)}>Copy URL</Button><Button size="xs" variant="outline" onClick={() => copy(curl())}>Copy as curl</Button></div> : null}
          <div className="text-muted-foreground">{[r.status != null ? "status " + r.status : null, r.error ? `${r.error.domain} ${r.error.code}: ${r.error.text}` : null, r.protocol, r.remote, r.mock ? "mock " + r.mock : null, r.redirect_to ? "→ " + r.redirect_to : null].filter(Boolean).join(" · ")}</div>
          <span className="font-medium">Timing (ms)</span>
          <pre className="rounded bg-muted p-2 text-[11px]">{["dns", "connect", "tls", "send", "wait", "receive", "first_byte", "total"].filter((k) => t[k] != null).map((k) => `${k} ${t[k]}`).join("  ") || (r.duration_ms != null ? `duration ${r.duration_ms}` : "–")}</pre>
          {r.kind === "conn" ? <><span className="font-medium">Bytes</span><pre className="rounded bg-muted p-2 text-[11px]">out {r.bytes_out}  in {r.bytes_in}</pre></> : (
            <>
              <span className="font-medium">Request headers</span>{kv(r.req_headers)}
              <span className="font-medium">Request body</span>{bodyOf(r.req_body, r.req_body_b64, r.req_body_size, r.req_body_truncated)}
              <span className="font-medium">Response headers</span>{kv(r.resp_headers)}
              <span className="font-medium">Response body</span>{bodyOf(r.resp_body, r.resp_body_b64, r.resp_body_size, r.resp_body_truncated)}
            </>
          )}
        </div>
      ) : null}
      {meta.mocks.length ? <span className="text-xs text-muted-foreground">Mocks: {meta.mocks.join(" · ")}</span> : null}
    </>
  );
}

// ---- Share: this device's links and the tunnels that make them reach other machines
function ShareFold({ v }: { v: View }) {
  const [info, setInfo] = React.useState<{ up: string[]; mine: number } | null>(null);
  const load = React.useCallback(async () => {
    try {
      const [u, l] = await Promise.all([api<any>("/api/urls"), api<any[]>("/api/links")]);
      const up = u.tunnels.filter((t: any) => t.state === "up").map((t: any) => ({ tailscale: "Tailscale", funnel: "Funnel", cloudflared: "Cloudflare" } as Record<string, string>)[t.kind] || t.kind);
      setInfo({ up, mine: l.filter((x) => !x.phone || x.phone === v.id).length });
    } catch {}
  }, [v.id]);
  return (
    <Fold id="share" title="Share" summary={info?.up.join(", ")} onOpen={(o) => o && load()}>
      {info ? <><KV k="Reachable" v={info.up.length ? info.up.join(", ") : "This machine only"} /><KV k="Links" v={info.mine ? `${info.mine} for this device` : "None yet"} /></> : <Busy />}
      <Button size="sm" className="self-start" onClick={() => window.dispatchEvent(new CustomEvent("x86sim:share", { detail: v.id }))}>Make a link…</Button>
    </Fold>
  );
}

// ---- the Accessibility Inspector: point at an element on the screen (its frame and properties), its actions, the audit
type AxEl = { ref: string; role: string; label: string; frame: [number, number, number, number]; offscreen?: boolean; covered?: boolean; layer?: string; properties: [string, string][]; actions: string[] };
type AxTree = { platform: string; screen: [number, number]; elements: AxEl[]; front: string[]; ms: number; hidden: unknown[] };
type Finding = { severity: string; rule: string; ref?: string; message: string; fix: string; frame: [number, number, number, number] };
function AxPanel({ v }: { v: View }) {
  const base = phonePath(v.id, "ax/");
  const [on, setOn] = React.useState(false);
  const [all, setAll] = React.useState(false);
  const [dyn, setDyn] = React.useState(false);
  const [tree, setTree] = React.useState<AxTree | null>(null);
  const [sel, setSel] = React.useState<AxEl | null>(null);
  const [hover, setHover] = React.useState<AxEl | null>(null);
  const [status, setStatus] = React.useState("");
  const [audit, setAudit] = React.useState<any>(null);
  const [auditing, setAuditing] = React.useState(false);
  const [mark, setMark] = React.useState<Finding | null>(null);
  const treeRef = React.useRef<AxTree | null>(null);
  treeRef.current = tree;
  const isXr = tree?.platform === "xros";
  const refresh = React.useCallback(async () => {
    try {
      const t = await api<AxTree>(base + "tree");
      setTree(t);
      setSel((s) => (s ? t.elements.find((e) => e.ref === s.ref) || null : null));
      setStatus(`${t.elements.length} elements · ${t.front.join(", ")} · ${t.ms} ms` + (t.hidden.length ? ` · ${t.hidden.length} hidden from VoiceOver` : ""));
    } catch (e: any) { setStatus(e.message); }
  }, [base]);
  React.useEffect(() => {
    if (!on) { setSel(null); setHover(null); setStatus(""); return; }
    refresh();
    const iv = setInterval(refresh, 2500);
    return () => clearInterval(iv);
  }, [on, refresh]);
  // the layer over the screen: frames drawn, pointing picks an element (touches pause meanwhile)
  React.useEffect(() => {
    const layer = document.getElementById("axlayer");
    if (!layer) return;
    layer.hidden = !on && !mark;
    layer.classList.toggle("live", on);
    const sc = () => treeRef.current?.screen || [1, 1];
    const box = (f: number[], cls: string, label?: string) => {
      const [sw, sh] = sc();
      const b = document.createElement("div");
      b.className = "axbox " + cls;
      Object.assign(b.style, { left: (f[0] / sw) * 100 + "%", top: (f[1] / sh) * 100 + "%", width: (f[2] / sw) * 100 + "%", height: (f[3] / sh) * 100 + "%" });
      if (label) { const s = document.createElement("span"); s.textContent = label; b.append(s); }
      return b;
    };
    const kids: HTMLElement[] = [];
    if (tree && !isXr) {
      if (all) for (const e of tree.elements) if (!e.offscreen && e.role !== "webview") kids.push(box(e.frame, "all"));
      if (mark) kids.push(box(mark.frame, "mark " + mark.severity, mark.rule));
      if (hover && hover !== sel) kids.push(box(hover.frame, "hover", `${hover.role}${hover.label ? " · " + hover.label.slice(0, 40) : ""}`));
      if (sel) kids.push(box(sel.frame, "sel", "@" + sel.ref));
    }
    layer.replaceChildren(...kids);
    const rank = (l?: string) => ({ system: 0, status: 1, window: 2, app: 3 } as Record<string, number>)[l || ""] ?? 4;
    const at = (x: number, y: number) => {
      let best: AxEl | null = null, bk: number[] | null = null;
      for (const e of treeRef.current?.elements || []) {
        const f = e.frame;
        if (e.offscreen || e.covered || x < f[0] || y < f[1] || x > f[0] + f[2] || y > f[1] + f[3]) continue;
        const k = [rank(e.layer), e.role === "webview" ? 1 : 0, f[2] * f[3]];
        if (!bk || k[0] < bk[0] || (k[0] === bk[0] && (k[1] < bk[1] || (k[1] === bk[1] && k[2] < bk[2])))) { best = e; bk = k; }
      }
      return best;
    };
    const pt = (ev: PointerEvent): [number, number] => { const r = layer.getBoundingClientRect(), [sw, sh] = sc(); return [((ev.clientX - r.left) / r.width) * sw, ((ev.clientY - r.top) / r.height) * sh]; };
    const move = (ev: PointerEvent) => { const e = at(...pt(ev)); setHover((h) => (h?.ref === e?.ref ? h : e)); };
    const leave = () => setHover(null);
    const down = (ev: PointerEvent) => { ev.preventDefault(); ev.stopPropagation(); setSel(at(...pt(ev))); setMark(null); };
    layer.addEventListener("pointermove", move);
    layer.addEventListener("pointerleave", leave);
    layer.addEventListener("pointerdown", down);
    return () => { layer.removeEventListener("pointermove", move); layer.removeEventListener("pointerleave", leave); layer.removeEventListener("pointerdown", down); };
  }, [on, all, tree, sel, hover, mark, isXr]);
  React.useEffect(() => () => { const l = document.getElementById("axlayer"); if (l) { l.hidden = true; l.replaceChildren(); } }, []);
  const act = (action: string, arg?: string) => {
    if (!sel && action !== "escape" && action !== "magic_tap") return;
    setStatus(action + "…");
    api<any>(base + "action", { target: sel ? "@" + sel.ref : "", action, arg }).then((r) => { setStatus(r.did); setTimeout(refresh, 300); }).catch((e) => setStatus(e.message));
  };
  const runAudit = async () => {
    setAuditing(true);
    try { setAudit(await api(base + "audit" + (dyn ? "?dynamic_type=1" : ""))); if (!tree) setTree(await api(base + "tree")); } catch (e: any) { toast(e.message, "error"); }
    setAuditing(false);
  };
  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <Tip text="Point at an element; touches pause meanwhile"><Button size="sm" variant={on ? "default" : "outline"} onClick={() => setOn(!on)}>Inspect</Button></Tip>
        <Tip text="Accessibility audit of the app in front"><Button size="sm" variant="outline" disabled={auditing} onClick={runAudit}>{auditing ? (dyn ? "Auditing · about 10 s…" : "Auditing…") : "Run audit"}</Button></Tip>
        <Tip text="Draw every element's frame"><label className="flex items-center gap-1.5 text-xs"><Checkbox checked={all} onCheckedChange={(c) => { setAll(!!c); if (c && !on) setOn(true); }} />All frames</label></Tip>
        {v.control ? <Tip text="Also checks the largest text size; the device's changes for a few seconds"><label className="flex items-center gap-1.5 text-xs"><Checkbox checked={dyn} onCheckedChange={(c) => setDyn(!!c)} />Dynamic Type</label></Tip> : null}
      </div>
      {status ? <span className="text-xs text-muted-foreground">{status}</span> : null}
      {on && !sel ? <Tip text={isXr ? "Pick one from the list; frames are in window points" : "Point at one on the screen"}><span className="self-start text-xs text-muted-foreground">Nothing selected</span></Tip> : null}
      {sel ? (
        <div className="flex flex-col gap-2">
          <div className="flex items-center gap-2 text-sm"><b className="truncate">{sel.label || "(no label)"}</b><StateBadge tone="outline">{sel.role}</StateBadge></div>
          <table className="text-xs"><tbody>{sel.properties.map(([k, val]) => <tr key={k}><th className="pe-3 text-left align-top font-normal whitespace-nowrap text-muted-foreground">{k}</th><td className="break-all">{val}</td></tr>)}</tbody></table>
          {v.control && sel.actions.length ? (
            <div className="flex flex-wrap gap-1.5">
              {sel.actions.flatMap((a) => a.startsWith("custom:") ? [<Tip key={a} text="Custom action"><Button size="xs" variant="outline" onClick={() => act("custom", a.slice(7))}>{a.slice(7)}</Button></Tip>]
                : a === "scroll" ? ([["up", "↑"], ["down", "↓"], ["left", "←"], ["right", "→"]] as const).map(([d, t]) => <Tip key={d} text={"VoiceOver three-finger swipe " + d}><Button size="xs" variant="outline" onClick={() => act("scroll", d)}>Scroll {t}</Button></Tip>)
                : a.includes(" ") ? [] : [<Button key={a} size="xs" variant="outline" onClick={() => act(a)}>{a.replace("_", " ")}</Button>])}
            </div>
          ) : null}
        </div>
      ) : null}
      {on && isXr && tree ? (
        <div className="max-h-56 overflow-auto rounded border text-xs">
          {tree.elements.filter((e) => e.role !== "webview").slice(0, 300).map((e) => <div key={e.ref} onClick={() => setSel(e)} className={cn("cursor-pointer px-2 py-1 hover:bg-accent", sel?.ref === e.ref && "bg-accent")}><code>@{e.ref}</code> {e.role} {e.label}</div>)}
        </div>
      ) : null}
      {audit ? (
        <div className="flex flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2 text-xs">
            <b>{audit.errors} errors · {audit.warnings} warnings · {audit.infos} info</b><span className="text-muted-foreground">({audit.checked} elements of {audit.apps.join(", ")})</span>
            <Button size="xs" variant="outline" onClick={() => copy(JSON.stringify(audit, null, 1))}>Copy JSON</Button>
            <Button size="xs" variant="ghost" onClick={() => { setAudit(null); setMark(null); }}>Close</Button>
          </div>
          {audit.findings.length ? audit.findings.map((f: Finding, i: number) => (
            <div key={i} className="cursor-pointer rounded border p-2 text-xs hover:bg-accent" onClick={() => { setMark(f); if (f.ref && tree) { const e = tree.elements.find((x) => x.ref === f.ref); if (e) setSel(e); } }}>
              <div className="flex items-center gap-1.5"><StateBadge tone={f.severity === "error" ? "error" : f.severity === "warning" ? "warning" : "info"}>{({ error: "Error", warning: "Warning", info: "Info" } as Record<string, string>)[f.severity] || f.severity}</StateBadge><code>{f.rule}</code>{f.ref ? <code>@{f.ref}</code> : null}</div>
              <div className="mt-1">{f.message}</div>
              <div className="mt-0.5 text-muted-foreground">Fix: {f.fix}</div>
            </div>
          )) : <span className="text-xs text-muted-foreground">No issues</span>}
          {audit.notes.map((n: string, i: number) => <span key={i} className="text-xs text-muted-foreground">{n}</span>)}
        </div>
      ) : null}
    </>
  );
}

// ---- Web Inspector: the device's inspectable pages, each with an Inspect link (share/inspect.rs)
function WebPanel({ v }: { v: View }) {
  const [pages, setPages] = React.useState<{ title: string; url: string; href: string; app: string }[] | null>(null);
  const [err, setErr] = React.useState("");
  const [busy, setBusy] = React.useState(false);
  const find = async () => {
    setBusy(true); setErr("");
    try {
      const r = await fetch(withToken(`/api/web/${encodeURIComponent(v.id)}`), { credentials: "same-origin" });
      const j = await r.json();
      if (!r.ok) throw new Error(j.error || r.status);
      if (j.ui_error) setErr(j.ui_error);
      setPages(j.apps.flatMap((a: any) => a.pages.map((pg: any) => ({ ...pg, app: a.name || a.bundle }))));
    } catch (e: any) { setErr("Web Inspector: " + e.message); }
    setBusy(false);
  };
  return (
    <>
      <Tip text="Safari pages and inspectable web views, in Web Inspector"><Button size="sm" variant="outline" className="self-start" disabled={busy} onClick={find}>{busy ? "Looking…" : "Find web pages"}</Button></Tip>
      {err ? <ErrorLine text={err} /> : null}
      {pages && !pages.length ? <Tip text="Open one in Safari, or an app whose WKWebView sets isInspectable"><span className="self-start text-xs text-muted-foreground">No inspectable pages</span></Tip> : null}
      {pages?.map((pg) => (
        <div key={pg.href} className="flex items-center gap-2 text-xs">
          <Button size="xs" variant="outline" render={<a href={pg.href} target="_blank" rel="noopener" />}>Inspect</Button>
          <span className="truncate" title={pg.url}>{pg.title || "(untitled)"} · {pg.app}</span>
        </div>
      ))}
    </>
  );
}

// ---- Performance: the screen's rate, who uses what; a 5 s CPU profile
function Perf({ v }: { v: View }) {
  const d = React.useContext(DetailCtx);
  if (!d || d.phase === "Off") return <span className="text-sm text-muted-foreground">Off</span>;
  const f = v.fps();
  const max = Math.max(1, ...d.procs.map((p) => p.memory_mb));
  return (
    <>
      {v.control ? <Tip text="5 s CPU profile of the app in front (speedscope JSON)"><Button size="sm" variant="outline" className="self-start" render={<a href={withToken(phonePath(v.id, "profile.json") + "?secs=5")} download />}>Profile 5 s</Button></Tip> : null}
      <KV k="Screen updates" v={f > 0 ? f + " fps" : "Idle"} />
      <div className="flex flex-col text-xs">
        <div className="grid grid-cols-[1fr_4rem_4rem_2.5rem] gap-2 pb-1 text-muted-foreground"><span>process</span><span /><span className="text-right">memory</span><span className="text-right">cpu</span></div>
        {d.procs.map((p) => (
          <div key={p.pid} className="grid grid-cols-[1fr_4rem_4rem_2.5rem] items-center gap-2 py-0.5" title={`${p.name} · pid ${p.pid}`}>
            <span className="truncate">{p.name}</span>
            <span className="h-1 rounded bg-muted"><span className="block h-1 rounded bg-primary/70" style={{ width: `${Math.max(3, (p.memory_mb / max) * 100)}%` }} /></span>
            <span className="text-right tabular-nums">{Math.round(p.memory_mb)} MB</span>
            <span className={cn("text-right tabular-nums", p.cpu_pct > 50 && "text-warning-foreground")}>{Math.round(p.cpu_pct)}%</span>
          </div>
        ))}
        {d.processes != null && d.processes > d.procs.length ? <span className="pt-1 text-muted-foreground">and {d.processes - d.procs.length} smaller ones</span> : null}
        {d.gpu ? (
          <div className="grid grid-cols-[1fr_4rem_4rem_2.5rem] items-center gap-2 border-t pt-1" title={`Metal on Vulkan, outside this device's memory · pid ${d.gpu.pid}`}>
            <span className="truncate">GPU helper (mtlvk){d.gpu.users > 1 ? ` · shared by ${d.gpu.users}` : ""}</span><span />
            <span className="text-right tabular-nums">{Math.round(d.gpu.memory_mb)} MB</span><span className="text-right tabular-nums">{Math.round(d.gpu.cpu_pct)}%</span>
          </div>
        ) : null}
      </div>
    </>
  );
}

// ---- Simulate: appearance, text size, contrast, fidelity, the keyboard; clone and erase (owner, device off)
const SIZES: [string, string][] = [["extra-small", "XS"], ["small", "S"], ["medium", "M"], ["large", "L"], ["extra-large", "XL"], ["extra-extra-large", "XXL"], ["extra-extra-extra-large", "XXXL"]];
function Simulate({ v }: { v: View }) {
  const [open, setOpen] = React.useState(false);
  const [s, setS] = React.useState<{ phase: string; appearance: string; content_size: string; increase_contrast: boolean; fidelity: string; hw_keyboard: boolean } | null>(null);
  const [busy, setBusy] = React.useState(false);
  React.useEffect(() => { if (open) api(phonePath(v.id, "simulate")).then(setS).catch((e) => toast(e.message, "error")); }, [open, v.id]);
  const set = async (b: object, said: string) => {
    setBusy(true);
    try { setS(await api(phonePath(v.id, "simulate"), b)); toast(said); } catch (e: any) { toast("Couldn't do it: " + e.message, "error"); }
    setBusy(false);
  };
  const running = s?.phase === "Running", off = s?.phase === "Off";
  const idle = !busy && (running || off);
  return (
    <Fold id="simulate" title="Simulate" onOpen={setOpen}>
      {!s ? <Busy text="Reading…" /> : (
        <>
          {!running || busy ? <Tip text={off ? "The device is off: these settings take effect when it starts" : ""}><span className="self-start text-xs text-muted-foreground">{busy ? "Working…" : off ? "Applies at next start" : "Starting or stopping"}</span></Tip> : null}
          <Field label="Appearance" tip="Features › Toggle Appearance"><Seg value={s.appearance} disabled={!idle} onChange={(a) => set({ appearance: a }, `${a === "dark" ? "Dark" : "Light"} appearance`)} items={[["light", "Light"], ["dark", "Dark"]]} /></Field>
          <Field label="Text size" tip="Dynamic Type">
            <div className="overflow-x-auto"><Seg value={s.content_size} disabled={!idle} onChange={(c) => set({ content_size: c }, "Text size " + SIZES.find((x) => x[0] === c)?.[1])} items={SIZES} /></div>
            {!SIZES.some(([x]) => x === s.content_size) && s.content_size.startsWith("accessibility") ? <span className="text-xs text-muted-foreground">Now {s.content_size}</span> : null}
          </Field>
          <SwRow label="Increase Contrast" tip="Settings › Accessibility › Display & Text Size"><Switch checked={s.increase_contrast} disabled={!idle} onCheckedChange={(on) => set({ increase_contrast: on }, "Increase Contrast " + (on ? "on" : "off"))} /></SwRow>
          <Field label="Fidelity" tip="Fast: 2x scale, Reduce Transparency and Motion on. High: the model's own scale and every effect. Scale changes at next start">
            <Seg value={s.fidelity} disabled={!idle} onChange={(f) => set({ fidelity: f }, `Fidelity ${f} (the scale at the next start)`)} items={[["fast", "Fast"], ["high", "High"]]} />
          </Field>
          <SwRow label="Connect Hardware Keyboard" tip="Ctrl+Shift+K · Off: the on-screen keyboard shows on every text field"><Switch checked={s.hw_keyboard} disabled={!idle} onCheckedChange={(on) => set({ hw_keyboard: on }, "Hardware keyboard " + (on ? "connected" : "disconnected"))} /></SwRow>
          <div className="flex flex-wrap gap-1.5">
            <Tip text="Ctrl+K · Needs a focused text field"><Button size="xs" variant="outline" disabled={!running} onClick={() => v.engine?.send({ t: "sys", a: "soft_keyboard" })}>Toggle Software Keyboard</Button></Tip>
            {v.owner && v.phone ? (
              <>
                <Tip text={off ? "" : "Stop it first"}><Button size="xs" variant="outline" disabled={!off} onClick={() => openDialog("clone", v.phone)}>Clone…</Button></Tip>
                <Tip text={off ? "" : "Stop it first"}><Button size="xs" variant="destructive-outline" disabled={!off} onClick={() => openDialog("erase", v.phone)}>Erase…</Button></Tip>
              </>
            ) : null}
          </div>
        </>
      )}
    </Fold>
  );
}

// ---- Advanced (owner): the boot settings, the device's paths and ids, install an app, rename, remove
type Boot = { metal: string; mem_max: string; jobs: string; extra_env: string; share_mtlvk: boolean; gpu: string; scaling: string };
function Advanced({ v }: { v: View }) {
  const { go } = useHub();
  const [open, setOpen] = React.useState(false);
  const [d, setD] = React.useState<{ settings: Boot; facts: Record<string, string>; runtime_root: string; dir: string; default: boolean } | null>(null);
  const [mem, setMem] = React.useState<string | null>(null);
  const [env, setEnv] = React.useState<string | null>(null);
  const [path, setPath] = React.useState("");
  const [up, setUp] = React.useState<number | null>(null);
  const fileRef = React.useRef<HTMLInputElement>(null);
  React.useEffect(() => { if (open) api(phonePath(v.id, "settings")).then(setD).catch((e) => toast(e.message, "error")); }, [open, v.id]);
  const save = async (b: Partial<Boot>) => {
    try { const r = await api<{ settings: Boot }>(phonePath(v.id, "settings"), b); setD((o) => (o ? { ...o, settings: r.settings } : o)); toast("Saved · applies at next start"); } catch (e: any) { toast(e.message, "error"); }
  };
  const install = async (b: { file?: File; path?: string }) => {
    if (v.phone?.state !== "running") return toast(`Start ${v.phone?.name} first`, "warning");
    try {
      const r = b.file ? await upload<{ message: string }>(phonePath(v.id, "install"), b.file, setUp) : await api<{ message: string }>(phonePath(v.id, "install"), { path: b.path });
      toast(r.message, "success");
    } catch (e: any) { toast(e.message, "error"); }
    setUp(null);
  };
  const s = d?.settings;
  return (
    <Fold id="adv" title="Advanced" onOpen={setOpen}>
      {!d || !s ? <Busy text="Reading…" /> : (
        <>
          <Field label="Graphics" tip="X86SIM_METAL · Applies at next start"><Seg value={s.metal} onChange={(metal) => save({ metal })} items={[["all", "GPU"], ["backboardd", "System only"], ["0", "Software"]]} /></Field>
          <Field label="Background services" tip="A64_JOBS · Full adds widgets; Slim and Minimal are for tests · Applies at next start">
            <Seg value={s.jobs} onChange={(jobs) => save({ jobs })} items={[["std", "Standard"], ["full", "Full"], ["slim", "Slim"], ["min", "Minimal"]]} />
          </Field>
          <Field label="Memory cap" tip="X86SIM_MEM_MAX (systemd MemoryMax), e.g. 6G · Applies at next start">
            <Input size="sm" className="w-32" placeholder="No cap" value={mem ?? s.mem_max} onChange={(e) => setMem(e.target.value)} onBlur={() => { if (mem !== null && mem !== s.mem_max) save({ mem_max: mem.trim() }); setMem(null); }} onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()} />
          </Field>
          <SwRow label="Share the GPU helper" tip="A64_MTLVK_SOCKET: one mtlvk for all running devices · Applies at next start"><Switch checked={s.share_mtlvk} onCheckedChange={(share_mtlvk) => save({ share_mtlvk })} /></SwRow>
          <Field label="Extra environment" tip="A64_ENV for launchd_sim · Applies at next start">
            <Input size="sm" className="font-mono" placeholder="KEY=value …" value={env ?? s.extra_env} onChange={(e) => setEnv(e.target.value)} onBlur={() => { if (env !== null && env !== s.extra_env) save({ extra_env: env }); setEnv(null); }} onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()} />
          </Field>
          <Field label="Install an app" tip=".app, .ipa or .xcarchive · drop one on the device's card, pick a file, or give a path on this machine">
            <div className="flex flex-wrap items-center gap-1.5">
              <input ref={fileRef} type="file" accept=".ipa,.zip" className="hidden" onChange={(e) => { const f = e.target.files?.[0]; if (f) install({ file: f }); e.target.value = ""; }} />
              <Button size="xs" variant="outline" onClick={() => fileRef.current?.click()}><UploadIcon />File…</Button>
              <Input size="sm" className="min-w-0 flex-1 font-mono" placeholder="/path/to/App.app" value={path} onChange={(e) => setPath(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && path.trim()) install({ path: path.trim() }); }} />
            </div>
            {up !== null ? <Bar value={up} /> : null}
          </Field>
          <div className="flex flex-col gap-1">{Object.entries(d.facts).map(([k, val]) => <KV key={k} k={k} v={String(val)} tip={String(val)} mono />)}</div>
          <div className="flex flex-wrap gap-1.5">
            <Tip text="Open Pre-translate for this device's version and apps"><Button size="xs" variant="outline" onClick={async () => { try { await api("/api/hub/aot/select", { root: d.runtime_root, device: d.dir }); go("#/aot"); } catch (e: any) { toast(e.message, "error"); } }}><ZapIcon />Pre-translate this version</Button></Tip>
            {v.phone ? <Button size="xs" variant="outline" onClick={() => openDialog("rename", v.phone)}>Rename…</Button> : null}
            {v.phone ? <Tip text={d.default ? "The main device stays" : v.phone.state !== "off" ? "Stop it first" : ""}><Button size="xs" variant="destructive-outline" disabled={d.default || v.phone.state !== "off"} onClick={() => openDialog("remove", v.phone)}>Remove device…</Button></Tip> : null}
          </div>
        </>
      )}
    </Fold>
  );
}

// ---- Sound and stream: volume and the microphone (this browser), the picture's quality, codec and rate
function SoundStream({ v }: { v: View }) {
  const e = v.engine;
  const [, force] = React.useReducer((x) => x + 1, 0);
  if (!e) return null;
  return (
    <>
      <Field label="Volume" tip="This browser only">
        <div className="flex items-center gap-3">
          <Slider className="flex-1" min={0} max={1} step={0.05} defaultValue={e.volume} onValueChange={(x) => e.setVolume(Array.isArray(x) ? x[0] : x)} aria-label="Volume" />
          {v.control ? <Tip text={e.canMic ? "Your microphone into the device" : "Needs HTTPS or localhost"}><Button size="xs" variant={v.mic ? "default" : "outline"} disabled={!e.canMic} onClick={() => (v.mic ? e.micStop() : e.micStart())}>{v.mic ? "Mic on" : "Mic off"}</Button></Tip> : null}
        </div>
      </Field>
      <Field label="Picture">
        <div className="flex flex-wrap gap-1.5">
          <Seg value={e.quality} onChange={(q) => { e.setQuality(q); force(); }} label="Quality" items={[[0, "Low"], [1, "Medium"], [2, "High"]]} />
          <Seg value={e.codec} onChange={(c) => { e.setCodec(c); force(); }} label="Codec" items={[["h264", "H.264", e.canH264 ? "" : "Needs HTTPS or localhost"], ["jpeg", "JPEG"]]} disabled={false} />
          <Seg value={e.fps} onChange={(f) => { e.setFps(f); force(); }} label="Frame rate" items={[[15, "15 fps"], [30, "30 fps"], [60, "60 fps"]]} />
        </div>
        <pre className="text-[11px] whitespace-pre-wrap text-muted-foreground">{v.stats}</pre>
      </Field>
    </>
  );
}

function Keys({ platform }: { platform?: string }) {
  let l: [string, string, string?][];
  if (platform === "xros") l = [["Mouse", "the system pointer: hover, click, drag"], ["Wheel", "scroll where it points"], ["Keys", "the keyboard", "Click the screen first"], ["Ctrl+V", "paste"]];
  else {
    l = [["Click / drag", "touch"], ["Alt + drag", "pinch / rotate"], ["Shift + drag", "two-finger pan"], ["Wheel", platform === "watchos" ? "Digital Crown" : platform === "tvos" ? "swipe the remote" : "scroll"], ["Keys", "the device's keyboard", "Click the screen first; in the app window (x86sim open) every key goes to the device"], ["Ctrl+V", "paste"], ["F1 / F2 / F3 / F4", platform === "tvos" ? "TV / play / vol" : "home / lock / vol"]];
    if (platform === "tvos") l.splice(0, 3, ["Arrows, Enter, Esc", "remote: move, select, back"], ["Click", "select"]);
  }
  return (
    <div className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs">
      {l.map(([a, b, tip]) => <React.Fragment key={a}><b className="font-medium">{a}</b><Tip text={tip}><span className="justify-self-start text-muted-foreground">{b}</span></Tip></React.Fragment>)}
    </div>
  );
}
