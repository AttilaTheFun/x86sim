// Pre-translate: a version's AOT image (share/hub/aot.rs): which version and whose apps, the status with Start /
// Continue / Update / Finish / Redo all / Cancel, the run's progress, the options, and the parts.
import * as React from "react";
import { ZapIcon, RefreshCwIcon, XIcon, PlayIcon, CheckIcon, CircleCheckIcon, SearchIcon } from "lucide-react";
import { api } from "@/lib/api";
import { toast } from "@/lib/toast";
import { ago, fmtMem, fmtS } from "@/lib/format";
import { usePoll } from "@/hooks/use-poll";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Slider } from "@/components/ui/slider";
import { Bar, Busy, Dot, Empty, ErrorLine, FormRow, Page, PageHeader, Pick, Section, Seg, Tip } from "@/components/kit";

type Chunk = { name: string; state: string; reasons: string[]; slot_mb: number };
type Status = { total: number; up_to_date: number; stale: number; missing: number; image_present: boolean; image_current: boolean; dropped: number; translated_mb: number; chunks: Chunk[] | null; error?: string };
type Progress = { state: string; message: string; current: string[]; chunks_done: number; chunks_total: number; elapsed_s: number; eta_s: number | null; pid: number; updated: number };
type View = {
  versions: { root: string; label: string; platform: string }[]; root: string | null; device: string | null; devices: { name: string; dir: string }[];
  status: Status | null; checking: boolean; progress: Progress | null; building: boolean; external: number | null; message: string;
  scope: string; follow_features: boolean; cores: number; max_cores: number; auto: boolean; paused: boolean;
};

const PLAT: Record<string, string> = { ios: "iOS", tvos: "tvOS", watchos: "watchOS", xros: "visionOS" };

export default function Pretranslate() {
  const { data: v, reload, set } = usePoll<View>("/api/hub/aot", 2000);
  const [confirm, setConfirm] = React.useState(false);
  const [q, setQ] = React.useState("");
  const [attention, setAttention] = React.useState(true);
  const [cores, setCores] = React.useState<number | null>(null);
  const post = async (what: string, body: object = {}) => {
    try { const r = await api<View>(`/api/hub/aot/${what}`, body); set({ ...v!, ...r, status: r.status?.chunks === null && v?.status ? { ...r.status, chunks: v.status.chunks } : r.status }); reload(); } catch (e: any) { toast(e.message, "error"); }
  };
  if (!v) return <Page><PageHeader title="Pre-translate" /><Busy text="Reading…" /></Page>;
  if (!v.versions.length) return <Page><PageHeader title="Pre-translate" /><Section><Empty>No version yet</Empty></Section></Page>;
  const s = v.status && !v.status.error ? v.status : null;
  const need = s ? s.stale + s.missing : 0;
  const several = new Set(v.versions.map((x) => x.platform)).size > 1;
  const p = v.progress;
  let head: string, line: string, tone: string;
  if (v.building) { head = "Pre-translating"; line = p && p.chunks_total > 0 ? `${p.chunks_done} of ${p.chunks_total} parts done` : "Getting ready…"; tone = "text-info"; }
  else if (s && s.total === 0) { head = "Nothing to translate yet"; line = "Start a device first"; tone = "text-muted-foreground"; }
  else if (s && s.image_current && need === 0) { head = "Ready"; line = `${s.total} parts`; tone = "text-success"; }
  else if (s && need === 0) { head = "Almost ready"; line = "Needs Finish"; tone = "text-warning"; }
  else if (s && !v.auto && s.image_present) { head = "Out of date"; line = `${need} of ${s.total} parts to redo`; tone = "text-warning"; }
  else if (s && !v.auto) { head = "Not translated"; line = `${s.total} parts to translate`; tone = "text-muted-foreground"; }
  else if (s && v.paused) { head = "Paused"; line = s.image_present ? `${need} of ${s.total} parts to redo` : `${s.total} parts to translate`; tone = "text-warning"; }
  else if (s && s.image_present) { head = "Update queued"; line = `${need} of ${s.total} parts to redo`; tone = "text-muted-foreground"; }
  else if (s) { head = "Queued"; line = `${s.total} parts to translate`; tone = "text-muted-foreground"; }
  else if (v.status?.error) { head = "Couldn't check"; line = ""; tone = "text-destructive"; }
  else { head = "Checking…"; line = ""; tone = "text-muted-foreground"; }
  const empty = !!s && s.total === 0;
  const resumable = !!p && (p.state === "cancelled" || p.state === "error");
  let main: [string, React.ReactNode, string];
  if (empty) main = ["Start", <ZapIcon />, "Nothing to translate yet"];
  else if (resumable && need > 0) main = ["Continue", <PlayIcon />, "Pick up where the last run stopped"];
  else if (need > 0 && s && s.up_to_date > 0) main = ["Update", <RefreshCwIcon />, "Translate only what changed"];
  else if (need === 0 && s && !s.image_current) main = ["Finish", <CheckIcon />, "Put the translated parts together"];
  else if (need === 0 && s) main = ["Up to date", <CheckIcon />, "Nothing to do"];
  else main = ["Start", <ZapIcon />, "Translate now"];
  const can = !empty && (need > 0 || (!!s && !s.image_current));
  const live = v.building;
  const frac = p && p.chunks_total > 0 ? p.chunks_done / p.chunks_total : 0;
  const chunks = (s?.chunks || []).filter((c) => (!attention || c.state !== "up-to-date") && (!q || c.name.toLowerCase().includes(q.toLowerCase())));
  return (
    <Page>
      <PageHeader title="Pre-translate" />
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <Tip text="Version to pre-translate">
          <span><Pick value={v.root} disabled={live} label="Version" className="min-w-56" onChange={(root) => post("select", { root })}
            items={v.versions.map((x) => ({ value: x.root, label: x.label, group: several ? PLAT[x.platform] || x.platform : undefined }))} /></span>
        </Tip>
        <span className="ms-2 text-sm text-muted-foreground">Apps from</span>
        <Tip text="Which device's apps and feature choices to follow">
          <span><Pick value={v.device || ""} label="Apps from" className="min-w-44" onChange={(device) => post("select", { root: v.root, device })}
            items={[{ value: "", label: "System only" }, ...v.devices.map((d) => ({ value: d.dir, label: d.name })), ...(v.device && !v.devices.some((d) => d.dir === v.device) ? [{ value: v.device, label: v.device.split("/").pop()!.replace(/^device-a64-?/, "") || "Main device" }] : [])]} /></span>
        </Tip>
      </div>
      <section className="mb-3 rounded-xl border bg-card p-4">
        <div className="flex flex-wrap items-center gap-3">
          <div className="grid size-9 place-items-center rounded-lg border bg-muted"><ZapIcon className={cn("size-4", tone)} /></div>
          <div className="min-w-0 flex-1">
            <div className="text-sm font-semibold">{head}</div>
            {line ? <div className="text-xs text-muted-foreground">{line}</div> : null}
          </div>
          {v.checking ? <Busy /> : <Tip text="Check again"><Button size="icon-sm" variant="ghost" aria-label="Check again" onClick={() => post("refresh")}><RefreshCwIcon /></Button></Tip>}
          {live ? (
            <Tip text={v.external ? "Stop the run started elsewhere" : !v.auto ? "Stop this run" : "Automatic runs pause until the hub restarts"}><Button variant="outline" onClick={() => post("cancel")}><XIcon />Cancel</Button></Tip>
          ) : (
            <>
              <Tip text="Translate every part again, from scratch"><Button variant="outline" disabled={empty} onClick={() => setConfirm(true)}>Redo all</Button></Tip>
              <Tip text={main[2]}><Button disabled={!can} onClick={() => post("start", { full: false })}>{main[1]}{main[0]}</Button></Tip>
            </>
          )}
        </div>
        {confirm && !live ? (
          <div className="mt-3 flex flex-wrap items-center gap-2 rounded-lg border bg-muted p-2.5 text-sm">
            <Tip text={`Takes a while on ${v.cores} cores`}><span className="flex-1">Redo all {s?.total || 0} parts?</span></Tip>
            <Button size="sm" variant="ghost" onClick={() => setConfirm(false)}>Cancel</Button>
            <Tip text="Start over now"><Button size="sm" onClick={() => { setConfirm(false); post("start", { full: true }); }}>Redo all</Button></Tip>
          </div>
        ) : null}
        {v.message ? <div className="mt-2"><ErrorLine text={v.message} /></div> : null}
        {p && !live && p.state === "done" ? (
          <div className="mt-3 flex items-center gap-2 border-t pt-3 text-xs text-muted-foreground">
            <CircleCheckIcon className="size-4 text-success" />
            <Tip text={p.message}><span className="flex-1">{p.chunks_total === 0 ? "Last run · Nothing to do" : `Last run · ${p.chunks_done} part${p.chunks_done === 1 ? "" : "s"} · ${fmtS(p.elapsed_s)}`}</span></Tip>
            <span>{ago(p.updated)}</span>
          </div>
        ) : p && (live || p.state === "cancelled" || p.state === "error") ? (
          <div className="mt-4 flex flex-col gap-2">
            <div className="flex items-baseline gap-3">
              <span className="text-lg font-semibold tabular-nums">{Math.round(frac * 100)}%</span>
              <span className="flex-1 text-xs text-muted-foreground">{p.state === "planning" ? "Looking at what changed…" : p.state === "assembling" ? "Putting it together…" : `${p.chunks_done} of ${p.chunks_total} parts`}</span>
              <Tip text={live ? "" : p.message}><span className="text-xs text-muted-foreground">{live ? (p.eta_s != null ? `about ${fmtS(p.eta_s)} left` : `${fmtS(p.elapsed_s)} so far`) : p.state === "cancelled" ? `Stopped ${ago(p.updated)}` : `Failed ${ago(p.updated)}`}</span></Tip>
            </div>
            <Bar value={frac} />
            {live && p.current.length ? <Tip text={p.current.join("\n")}><span className="truncate text-xs text-muted-foreground">Working on {p.current.map((c) => c.split("/").pop()).join(", ")}</span></Tip> : null}
            {!live && p.state === "error" && p.message ? <ErrorLine text={p.message} /> : null}
          </div>
        ) : null}
      </section>
      {v.status?.error ? <Section><div className="p-4"><ErrorLine text={v.status.error} /></div></Section> : s && s.total > 0 ? (
        <Tip text={s.dropped ? `${s.dropped} more parts get ready on first use` : ""}><div className="mb-6 text-xs text-muted-foreground">{fmtMem(s.translated_mb)} translated</div></Tip>
      ) : null}
      <Section title="Options">
        <FormRow label="How much" tip="Common and More follow what devices use; Everything covers it all">
          <Seg value={v.scope} disabled={live} onChange={(scope) => post("options", { scope })} items={[["hot", "Common"], ["loaded", "More"], ["all", "Everything"]]} />
        </FormRow>
        <FormRow label="Speed" tip="CPU cores">
          <span className="w-16 text-right text-sm tabular-nums">{cores ?? v.cores} cores</span>
          <Slider className="w-48" min={1} max={v.max_cores} value={cores ?? v.cores} disabled={live}
            onValueChange={(x) => setCores(Array.isArray(x) ? x[0] : x)} onValueCommitted={(x) => { const c = Array.isArray(x) ? x[0] : x; setCores(null); post("options", { cores: c }); }} />
        </FormRow>
        <FormRow label="Automatic" tip="Update on its own after a device stops and every 30 min, while the hub is open · Off: only when you press Start or Update">
          <Switch checked={v.auto} onCheckedChange={async (on) => { try { await api("/api/hub/settings", { aot_auto: on }); reload(); } catch (e: any) { toast(e.message, "error"); } }} />
        </FormRow>
        <FormRow label="Skip turned-off features">
          <Switch checked={v.follow_features} disabled={live} onCheckedChange={(f) => post("options", { follow_features: f })} />
        </FormRow>
      </Section>
      {s && s.total > 0 && s.chunks ? (
        <Section title="Parts" actions={
          <div className="flex flex-wrap items-center gap-3">
            <label className="flex items-center gap-2 text-xs text-muted-foreground">Only what needs work<Switch checked={attention} onCheckedChange={setAttention} /></label>
            <div className="relative w-52"><SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" /><Input size="sm" className="ps-7" placeholder="Search" value={q} onChange={(e) => setQ(e.target.value)} /></div>
          </div>
        }>
          {chunks.length ? (
            <div className="max-h-[60vh] overflow-y-auto">
              <table className="w-full text-xs">
                <thead className="sticky top-0 bg-card text-muted-foreground"><tr><th className="px-4 py-2 text-left font-medium">status</th><th className="py-2 text-left font-medium">name</th><th className="py-2 pe-4 text-right font-medium">size</th><th className="hidden py-2 text-left font-medium sm:table-cell">note</th></tr></thead>
                <tbody>
                  {chunks.slice(0, 400).map((c) => {
                    const [t, st] = c.state === "up-to-date" ? ["Ready", "running"] : c.state === "stale" ? ["Out of date", "starting"] : c.state === "failed" ? ["Failed", "failed"] : ["Missing", "off"];
                    return (
                      <tr key={c.name} className="border-t hover:bg-accent/40" title={`${c.name}\n${c.reasons.join("\n")}`}>
                        <td className="px-4 py-1.5 whitespace-nowrap"><span className="inline-flex items-center gap-1.5"><Dot state={st} />{t}</span></td>
                        <td className="max-w-64 truncate py-1.5 font-medium">{c.name.split("/").pop()}</td>
                        <td className="py-1.5 pe-4 text-right tabular-nums">{c.slot_mb.toFixed(1)} MB</td>
                        <td className="hidden max-w-80 truncate py-1.5 pe-4 text-muted-foreground sm:table-cell">{c.reasons.join("; ")}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          ) : <div className="flex items-center gap-2 p-4 text-sm text-muted-foreground">{attention && !q ? <><CircleCheckIcon className="size-4 text-success" />Everything is ready</> : "Nothing matches"}</div>}
        </Section>
      ) : null}
    </Page>
  );
}
