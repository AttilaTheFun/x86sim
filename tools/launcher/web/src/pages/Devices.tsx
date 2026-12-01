// Devices: every device as a card (its live screen, state, memory, CPU, GPU) or a row; search, device type, sort,
// grid / list. The owner adds devices, and has a menu per device (open, start / stop, restart, rename, remove) and a
// keyboard cursor (arrows or hjkl, Enter, s, r, F2, Delete). An .app / .ipa / .xcarchive dropped on a running device
// installs it. The pools (x86sim pool) below, when there is one.
import * as React from "react";
import { EllipsisIcon, PlusIcon, SearchIcon } from "lucide-react";
import { api, phonePath, upload, withToken, type Phone } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast } from "@/lib/toast";
import { fmtMem, fmtUp, stateLabel } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Menu, MenuItem, MenuPopup, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { Dot, Page, PageHeader, Pick, Seg, StateBadge, Tip } from "@/components/kit";
import { DeviceDialogHost, openDialog } from "@/pages/DeviceDialogs";
import Pools from "@/pages/Pools";

const KINDS: [string, string][] = [["all", "All"], ["iphone", "iPhone"], ["ipad", "iPad"], ["tv", "TV"], ["watch", "Watch"], ["vision", "Vision"]];
const kindOf = (p: Phone) => (p.platform === "tvos" ? "tv" : p.platform === "watchos" ? "watch" : p.platform === "xros" ? "vision" : p.ipad ? "ipad" : "iphone");
const KIND_ORDER: Record<string, number> = { iphone: 0, ipad: 1, tv: 2, watch: 3, vision: 4 };
const SORTS: [string, string][] = [["name", "Name"], ["kind", "Device type"], ["newest", "Newest first"], ["oldest", "Oldest first"], ["memory", "Memory"], ["cpu", "CPU"], ["uptime", "Recently started"]];
const byName = (a: Phone, b: Phone) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
const SORTERS: Record<string, (a: Phone, b: Phone) => number> = {
  name: byName,
  kind: (a, b) => KIND_ORDER[kindOf(a)] - KIND_ORDER[kindOf(b)] || byName(a, b),
  newest: (a, b) => (b.created || 0) - (a.created || 0) || byName(a, b),
  oldest: (a, b) => (a.created || 0) - (b.created || 0) || byName(a, b),
  memory: (a, b) => (b.memory_mb || 0) - (a.memory_mb || 0) || byName(a, b),
  cpu: (a, b) => (b.cpu_pct || 0) - (a.cpu_pct || 0) || byName(a, b),
  uptime: (a, b) => (a.uptime_s ?? Infinity) - (b.uptime_s ?? Infinity) || byName(a, b),
};
// the side a device type's corner radius is a fraction of: the upright width (a TV's and a Vision Pro's is the long side)
const cornerSide = (platform: string, w: number, h: number) => (platform === "tvos" || platform === "xros" ? Math.max(w, h) : Math.min(w, h));

type Pref = { q: string; kind: string; sort: string; view: "grid" | "list" };
const PREF = "x86sim.dash";
function loadPref(): Pref {
  const d: Pref = { q: "", kind: "all", sort: "name", view: "grid" };
  try { Object.assign(d, JSON.parse(localStorage.getItem(PREF) || "{}")); } catch {}
  return d;
}

export async function power(p: Phone, what: "start" | "stop" | "restart") {
  try {
    await api(phonePath(p.id, what), {});
    toast(`${what === "start" ? "Starting" : what === "stop" ? "Stopping" : "Restarting"} ${p.name}`);
  } catch (e: any) { toast(e.message, "error"); }
}

export default function Devices() {
  const { me, phones, hub, go, reloadPhones } = useHub();
  const control = me.role === "control", owner = me.owner;
  const [pref, setPref] = React.useState<Pref>(loadPref);
  const [cursor, setCursor] = React.useState<string | null>(null);
  const [tick, setTick] = React.useState(0);
  const set = (p: Partial<Pref>) => setPref((o) => { const n = { ...o, ...p }; try { localStorage.setItem(PREF, JSON.stringify(n)); } catch {} return n; });
  React.useEffect(() => setTick((t) => t + 1), [phones]);
  const thumbs = !hub || hub.hub.thumbnails;
  const cardW = hub?.hub.card_w || 250;
  const counts: Record<string, number> = { all: phones.length };
  for (const p of phones) counts[kindOf(p)] = (counts[kindOf(p)] || 0) + 1;
  const kind = pref.kind !== "all" && !counts[pref.kind] ? "all" : pref.kind;
  const q = pref.q.trim().toLowerCase();
  const shown = phones.filter((p) => (kind === "all" || kindOf(p) === kind) && (!q || p.name.toLowerCase().includes(q) || p.model.toLowerCase().includes(q)));
  const sort = SORTERS[pref.sort] || byName;
  const on = shown.filter((p) => p.state !== "off").sort(sort);
  const off = shown.filter((p) => p.state === "off").sort(["kind", "newest", "oldest"].includes(pref.sort) ? sort : byName);
  const order = [...on, ...off];
  const running = phones.filter((p) => p.state === "running");

  // the keyboard cursor
  React.useEffect(() => {
    if (!control) return;
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (e.ctrlKey || e.metaKey || e.altKey || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName) || t.closest("[role=dialog],[role=menu],[role=listbox]")) return;
      const i = cursor ? order.findIndex((p) => p.id === cursor) : -1;
      const cols = pref.view === "list" ? 1 : Math.max(1, Math.floor((document.querySelector("[data-devgrid]")?.clientWidth || 800) / (cardW + 16)));
      const move = (d: number) => { e.preventDefault(); const n = order[Math.max(0, Math.min(order.length - 1, i < 0 ? 0 : i + d))]; if (n) setCursor(n.id); };
      const cur = i >= 0 ? order[i] : null;
      switch (e.key) {
        case "ArrowRight": case "l": return move(1);
        case "ArrowLeft": case "h": return move(-1);
        case "ArrowDown": case "j": return move(cols);
        case "ArrowUp": case "k": return move(-cols);
        case "Escape": return setCursor(null);
        case "Enter": if (cur) { e.preventDefault(); go("#/phone/" + encodeURIComponent(cur.id)); } return;
        case "s": if (cur) { e.preventDefault(); power(cur, cur.state === "off" ? "start" : "stop").then(reloadPhones); } return;
        case "r": if (cur && cur.state === "running") { e.preventDefault(); power(cur, "restart").then(reloadPhones); } return;
        case "F2": if (cur && owner) { e.preventDefault(); openDialog("rename", cur); } return;
        case "Delete": if (cur && owner && cur.state === "off" && !cur.default) { e.preventDefault(); openDialog("remove", cur); } return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [control, owner, cursor, order, pref.view, cardW, go, reloadPhones]);

  return (
    <Page wide>
      <PageHeader title="Devices" sub={phones.length ? `${phones.length} · ${running.length} running${running.length ? " · " + fmtMem(running.reduce((a, p) => a + (p.memory_mb || 0), 0)) : ""}` : ""}>
        {owner ? <Tip text="Add an iPhone, iPad, Apple TV, Apple Watch or Vision Pro (n)"><Button onClick={() => openDialog("add")}><PlusIcon />Add device</Button></Tip> : null}
      </PageHeader>
      <div className="mb-5 flex flex-wrap items-center gap-2">
        <div className="relative w-full sm:w-64">
          <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input value={pref.q} onChange={(e) => set({ q: e.target.value })} placeholder="Search name or model" aria-label="Search devices" className="ps-8" size="sm" />
        </div>
        <Seg label="Device type" value={kind} onChange={(k) => set({ kind: k })} items={KINDS.filter(([k]) => k === "all" || counts[k]).map(([k, t]) => [k, `${t} ${counts[k] || 0}`])} />
        <div className="grow" />
        <Pick value={pref.sort} onChange={(s) => set({ sort: s })} items={SORTS.map(([v, l]) => ({ value: v, label: l }))} label="Sort" className="min-w-36" />
        <Seg label="View" value={pref.view} onChange={(v) => set({ view: v })} items={[["grid", "Grid", "Cards"], ["list", "List", "Rows"]]} />
      </div>
      {!shown.length ? <div className="py-16 text-center text-sm text-muted-foreground">{phones.length ? "Nothing matches" : "No devices"}</div> : null}
      {[["running", on], ["off", off]].map(([title, list]) => (list as Phone[]).length ? (
        <section key={title as string} className="mb-6">
          <h2 className="mb-2 flex items-center gap-2 text-sm font-medium text-muted-foreground">{title === "running" ? "Running" : "Off"}<span className="text-xs">{(list as Phone[]).length}</span></h2>
          {pref.view === "grid" ? (
            <div data-devgrid className="grid gap-4" style={{ gridTemplateColumns: `repeat(auto-fill, minmax(${cardW}px, 1fr))` }}>
              {(list as Phone[]).map((p) => <Card key={p.id} p={p} thumbs={thumbs} tick={tick} cursor={cursor === p.id} />)}
            </div>
          ) : (
            <div className="divide-y rounded-xl border bg-card">{(list as Phone[]).map((p) => <ListRow key={p.id} p={p} thumbs={thumbs} tick={tick} cursor={cursor === p.id} />)}</div>
          )}
        </section>
      ) : null)}
      {owner && hub?.pools ? <Pools /> : null}
      {owner ? <DeviceDialogHost /> : null}
    </Page>
  );
}

/** A device's live screen as a small picture, renewed each poll while it runs (the next picture loads before it shows) */
function Thumb({ p, width, tick, thumbs }: { p: Phone; width: number; tick: number; thumbs: boolean }) {
  const [src, setSrc] = React.useState<string | null>(null);
  const loading = React.useRef(false);
  const live = p.state === "running" || p.state === "starting";
  React.useEffect(() => {
    if (!live || !thumbs || loading.current) return;
    loading.current = true;
    const im = new Image();
    im.onload = () => { setSrc(im.src); loading.current = false; };
    im.onerror = () => { loading.current = false; };
    im.src = withToken(`${phonePath(p.id, "thumb.jpg")}?w=${width}&n=${tick}`);
  }, [tick, live, thumbs, p.id, width]);
  const ar = p.screen?.[0] > 0 && p.screen?.[1] > 0 ? p.screen[0] / p.screen[1] : 9 / 19.5;
  const rr = typeof p.corner === "number" && p.screen?.[0] ? (p.corner * cornerSide(p.platform, p.screen[0], p.screen[1])) / p.screen[0] : 0.1;
  return (
    <div className="relative grid h-full max-h-full place-items-center overflow-hidden bg-black text-xs text-neutral-400 shadow-[0_0_0_3px_var(--bezel)]"
      style={{ aspectRatio: String(ar), borderRadius: `${rr * 100}% / ${rr * 100 * ar}%` }}>
      {live && thumbs && src ? <img src={src} alt="" className="absolute inset-0 size-full object-cover" draggable={false} /> : <span>{live ? stateLabel(p.state) : p.installed ? "Off" : "No runtime"}</span>}
    </div>
  );
}

function Badges({ p }: { p: Phone }) {
  return (
    <>
      {p.pair ? <StateBadge tone="outline" tip={`Paired with ${p.pair.peer_name}${p.pair_pending ? " · restart pending" : ""}`}>⇄ {p.pair.peer_name}</StateBadge> : p.pairs?.length ? <StateBadge tone="outline" tip="Paired, not active">⇄ Inactive</StateBadge> : null}
      {p.needs_restart ? <StateBadge tone="warning" tip="Settings changed: restart to apply">Restart to apply</StateBadge> : null}
      {p.fetch ? <StateBadge tone="info">{p.fetch.phase === "downloading" && p.fetch.pct != null ? `Downloading · ${Math.round(p.fetch.pct)}%` : p.fetch.phase === "decrypting" ? "Decrypting…" : p.fetch.phase === "unpacking" ? "Unpacking…" : "Downloading…"}</StateBadge> : !p.installed ? <StateBadge tone="warning" tip="Its version is not on this computer">Not installed</StateBadge> : null}
    </>
  );
}

function Actions({ p }: { p: Phone }) {
  const { me, go, reloadPhones } = useHub();
  const control = me.role === "control";
  const live = p.state === "running" || p.state === "starting";
  const act = (w: "start" | "stop" | "restart") => (e: React.MouseEvent) => { e.stopPropagation(); power(p, w).then(reloadPhones); };
  return (
    <div className="flex items-center gap-1" onClick={(e) => e.stopPropagation()}>
      {control && p.state === "off" && p.installed ? <Tip text="Start this device (s)"><Button size="xs" variant="outline" onClick={act("start")}>Start</Button></Tip> : null}
      {control && live ? <Tip text="Shut this device down. Its apps and data are kept. (s)"><Button size="xs" variant="outline" onClick={act("stop")}>Stop</Button></Tip> : null}
      {me.owner ? (
        <Menu>
          <MenuTrigger render={<Button size="icon-xs" variant="ghost" aria-label="More" />}><EllipsisIcon /></MenuTrigger>
          <MenuPopup align="end">
            <MenuItem onClick={() => go("#/phone/" + encodeURIComponent(p.id))}>Open</MenuItem>
            {p.state === "running" ? <MenuItem onClick={() => power(p, "restart").then(reloadPhones)}>Restart</MenuItem> : null}
            <MenuItem onClick={() => window.open("#/phone/" + encodeURIComponent(p.id), "x86sim-" + p.id, "popup,width=520,height=980")}>Open in own window</MenuItem>
            <MenuSeparator />
            <MenuItem onClick={() => openDialog("rename", p)}>Rename…</MenuItem>
            <MenuItem disabled={p.state !== "off"} onClick={() => openDialog("clone", p)}>Clone…</MenuItem>
            <MenuItem disabled={p.state !== "off" || p.default} onClick={() => openDialog("remove", p)} variant="destructive">Remove…</MenuItem>
          </MenuPopup>
        </Menu>
      ) : null}
    </div>
  );
}

/** Dropping an app file on a running device installs it (owner only) */
function useDrop(p: Phone) {
  const { me } = useHub();
  const [over, setOver] = React.useState(false);
  if (!me.owner) return { over: false, props: {} };
  return {
    over,
    props: {
      onDragOver: (e: React.DragEvent) => { if (e.dataTransfer.types.includes("Files")) { e.preventDefault(); setOver(true); } },
      onDragLeave: () => setOver(false),
      onDrop: async (e: React.DragEvent) => {
        e.preventDefault();
        setOver(false);
        const f = e.dataTransfer.files[0];
        if (!f) return;
        if (p.state !== "running") return toast(`Start ${p.name} first`, "warning");
        if (!/\.(ipa|zip|app|xcarchive)$/i.test(f.name)) return toast(`${f.name} is not an .app, .ipa or .xcarchive`, "warning");
        toast(`Installing ${f.name} on ${p.name}…`);
        try { const r = await upload<{ message: string }>(phonePath(p.id, "install"), f); toast(r.message, "success"); } catch (er: any) { toast(er.message, "error"); }
      },
    },
  };
}

function Card({ p, thumbs, tick, cursor }: { p: Phone; thumbs: boolean; tick: number; cursor: boolean }) {
  const { go } = useHub();
  const drop = useDrop(p);
  const open = () => go("#/phone/" + encodeURIComponent(p.id));
  return (
    <div {...drop.props} className={cn("group flex cursor-pointer flex-col overflow-hidden rounded-xl border bg-card transition-shadow hover:shadow-md", cursor && "ring-2 ring-ring", drop.over && "ring-2 ring-info")} onClick={open}>
      <div className="flex h-64 items-center justify-center bg-[var(--stage)] p-4"><Thumb p={p} width={320} tick={tick} thumbs={thumbs} /></div>
      <div className="flex flex-col gap-1 border-t p-3">
        <div className="flex min-h-7 items-center gap-2">
          <Dot state={p.state} />
          <a href={"#/phone/" + encodeURIComponent(p.id)} className="min-w-0 flex-1 truncate text-sm font-semibold" title={p.name} onClick={(e) => e.stopPropagation()}>{p.name}</a>
          <Actions p={p} />
        </div>
        <div className="truncate text-xs text-muted-foreground" title={`${p.model} · ${p.os}`}>{p.model} · {p.os}</div>
        <div className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground tabular-nums">
          {p.state === "running" && p.memory_mb ? <Tip text={p.gpu?.name}><span>{fmtMem(p.memory_mb)} · {Math.round(p.cpu_pct || 0)}% CPU{p.gpu ? ` · ${p.gpu.short}` : ""}</span></Tip> : null}
          <Badges p={p} />
        </div>
      </div>
    </div>
  );
}

function ListRow({ p, thumbs, tick, cursor }: { p: Phone; thumbs: boolean; tick: number; cursor: boolean }) {
  const { go } = useHub();
  const drop = useDrop(p);
  return (
    <div {...drop.props} className={cn("flex cursor-pointer items-center gap-3 px-3 py-2 hover:bg-accent/50", cursor && "bg-accent", drop.over && "ring-2 ring-info")} onClick={() => go("#/phone/" + encodeURIComponent(p.id))}>
      <div className="flex h-14 w-10 shrink-0 items-center justify-center"><Thumb p={p} width={120} tick={tick} thumbs={thumbs} /></div>
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2"><Dot state={p.state} /><span className="truncate text-sm font-medium">{p.name}</span><Badges p={p} /></div>
        <div className="truncate text-xs text-muted-foreground">{p.model} · {p.os}</div>
      </div>
      <span className="hidden w-28 text-xs text-muted-foreground sm:inline">{stateLabel(p.state)}{p.state === "running" ? ` · ${fmtUp(p.uptime_s)}` : ""}</span>
      <span className="hidden w-40 text-xs text-muted-foreground tabular-nums sm:inline">{p.state === "running" && p.memory_mb ? `${fmtMem(p.memory_mb)} · ${Math.round(p.cpu_pct || 0)}% CPU` : ""}</span>
      <Actions p={p} />
    </div>
  );
}

