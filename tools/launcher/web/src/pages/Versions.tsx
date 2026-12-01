// Versions: the iOS / tvOS / watchOS / visionOS runtimes on this computer (download, resume, discard, delete,
// pre-translate) and what Apple offers (its catalogue, betas on request), with each download's progress.
import * as React from "react";
import { CloudDownloadIcon, DownloadIcon, LayersIcon, RefreshCwIcon, Trash2Icon, XIcon, ZapIcon, WifiOffIcon, CircleCheckIcon } from "lucide-react";
import { api } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast } from "@/lib/toast";
import { fmtS, gb, plural } from "@/lib/format";
import { usePoll } from "@/hooks/use-poll";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Dialog, DialogFooter, DialogHeader, DialogPanel, DialogPopup, DialogTitle, DialogClose } from "@/components/ui/dialog";
import { Bar, Busy, Page, PageHeader, Row, Section, StateBadge, Tip, Empty } from "@/components/kit";

export type Fetch = { build: string; phase: string; pct: number | null; done_bytes?: number; total_bytes?: number; speed?: number; eta_s?: number | null };
type Installed = { dir: string; build: string; platform: string; version: string; root: string; title: string; scope: string; devices: number; present: boolean; partial: number | null; translated: number | null; total_gb: number | null; fetch: Fetch | null };
type CatItem = { build: string; version: string; title: string; gb: number; beta: boolean; platform: string; scope: string; need: number; fetch: Fetch | null };
type View = { installed: Installed[]; catalogue: { items: CatItem[]; hidden_betas: number; notes: string[]; empty: boolean } | null; checking: boolean };

/** A download's progress under its row: bar, amount, speed, time left, Cancel */
export function FetchProgress({ f, onCancel }: { f: Fetch; onCancel: () => void }) {
  const line = f.phase === "downloading" && f.total_bytes
    ? `${gb(f.done_bytes || 0)} of ${gb(f.total_bytes)}${f.speed ? ` · ${Math.round(f.speed / 1e6)} MB/s` : ""}${f.eta_s != null ? ` · about ${fmtS(f.eta_s)} left` : ""}`
    : f.phase === "downloading" ? "Downloading…" : f.phase === "decrypting" ? "Downloaded · decrypting…" : f.phase === "unpacking" ? "Unpacking…" : "Asking Apple…";
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center gap-2 text-xs text-muted-foreground">
        <span className="flex-1">{line}</span>
        <Tip text="Stop the download; what's downloaded is kept"><Button size="xs" variant="outline" onClick={onCancel}><XIcon />Cancel</Button></Tip>
      </div>
      <Bar value={f.phase === "downloading" && f.pct != null ? f.pct / 100 : null} />
    </div>
  );
}

export async function fetchBuild(build: string, label: string) {
  try { await api("/api/hub/runtimes/fetch", { build, label }); } catch (e: any) { toast(e.message, "error"); }
}
export async function cancelFetch(build: string) {
  try { await api("/api/hub/runtimes/cancel", { build }); toast("Download stopped"); } catch (e: any) { toast(e.message, "error"); }
}

export default function Versions() {
  const { go } = useHub();
  const [betas, setBetas] = React.useState(false);
  const { data, reload } = usePoll<View>(`/api/hub/runtimes${betas ? "?betas=1" : ""}`, 1500);
  const [del, setDel] = React.useState<Installed | null>(null);
  const [discard, setDiscard] = React.useState<Installed | null>(null);
  const check = async () => { try { await api("/api/hub/runtimes/check", {}); reload(); } catch (e: any) { toast(e.message, "error"); } };
  const pretranslate = async (r: Installed) => {
    try { await api("/api/hub/aot/select", { root: r.root }); go("#/aot"); } catch (e: any) { toast(e.message, "error"); }
  };
  const cat = data?.catalogue;
  return (
    <Page>
      <PageHeader title="Versions">
        <Tip text="Ask Apple for its current list"><Button variant="outline" disabled={!data || data.checking} onClick={check}><RefreshCwIcon />{data?.checking ? "Checking…" : "Check for updates"}</Button></Tip>
      </PageHeader>
      <Section title="On this computer">
        {!data ? <div className="p-4"><Busy text="Reading…" /></div> : !data.installed.length ? <Empty>No version yet</Empty> : data.installed.map((r) => {
          const detail = [r.scope, `Build ${r.build}`, plural(r.devices, "device"), r.translated ? `${(r.translated / 1e9).toFixed(1)} GB translated` : ""].filter(Boolean).join(" · ");
          return (
            <Row key={r.dir} icon={<LayersIcon />} title={r.title} detail={detail}
              trailing={<>
                {!r.fetch && !r.present ? <StateBadge tone="warning">{r.partial != null ? "Stopped" : "Files missing"}</StateBadge> : null}
                {r.present ? (
                  <>
                    <Tip text="Get this version's apps ready ahead of time"><Button size="sm" variant="outline" onClick={() => pretranslate(r)}><ZapIcon />Pre-translate</Button></Tip>
                    <Tip text="Delete this version (asks first)"><Button size="sm" variant="ghost" onClick={() => setDel(r)}><Trash2Icon />Delete</Button></Tip>
                  </>
                ) : !r.fetch ? (
                  <>
                    <Button size="sm" onClick={() => fetchBuild(r.build, r.title).then(reload)}><DownloadIcon />{r.partial != null ? "Resume" : "Download"}</Button>
                    {r.partial != null ? <Tip text="Delete what was downloaded"><Button size="sm" variant="ghost" onClick={() => setDiscard(r)}>Discard</Button></Tip> : null}
                  </>
                ) : null}
              </>}
              below={r.fetch ? <FetchProgress f={r.fetch} onCancel={() => cancelFetch(r.build).then(reload)} />
                : r.partial != null && !r.present ? <span className="text-xs text-muted-foreground">{r.total_gb ? `${(r.partial / 1e9).toFixed(1)} of ${r.total_gb.toFixed(1)} GB` : gb(r.partial)}</span> : null} />
          );
        })}
      </Section>
      <Section title="Available from Apple" actions={
        <Tip text={cat?.notes.join("\n\n")}><label className="flex items-center gap-2 text-xs text-muted-foreground">Show betas<Switch checked={betas} onCheckedChange={setBetas} /></label></Tip>
      }>
        {!cat ? <div className="p-4"><Busy text="Asking Apple…" /></div>
          : cat.empty ? <div className="flex items-center gap-2 p-4 text-sm text-muted-foreground"><WifiOffIcon className="size-4" />Couldn't reach Apple</div>
          : !cat.items.length ? <div className="flex items-center gap-2 p-4 text-sm text-muted-foreground"><CircleCheckIcon className="size-4 text-success" />Nothing new</div>
          : cat.items.map((c) => (
            <Row key={c.build} icon={<CloudDownloadIcon />} title={c.title}
              detail={[c.scope, `Build ${c.build} · ${c.gb.toFixed(1)} GB download`, c.need ? `${plural(c.need, "device")} need${c.need === 1 ? "s" : ""} it` : ""].filter(Boolean).join(" · ")}
              trailing={!c.fetch ? <Button size="sm" variant={c.need ? "default" : "outline"} onClick={() => fetchBuild(c.build, c.title).then(reload)}><DownloadIcon />Download</Button> : null}
              below={c.fetch ? <FetchProgress f={c.fetch} onCancel={() => cancelFetch(c.build).then(reload)} /> : null} />
          ))}
        {cat && !betas && cat.hidden_betas > 0 ? <div className="px-4 py-2.5 text-xs text-muted-foreground">{plural(cat.hidden_betas, "beta")} hidden</div> : null}
      </Section>
      {del ? <DeleteVersion r={del} onClose={() => { setDel(null); reload(); }} /> : null}
      {discard ? (
        <Dialog open onOpenChange={(v) => !v && setDiscard(null)}>
          <DialogPopup className="sm:max-w-sm">
            <DialogHeader><DialogTitle>Discard the {gb(discard.partial || 0)} downloaded so far?</DialogTitle></DialogHeader>
            <DialogFooter>
              <DialogClose render={<Button variant="ghost" />}>Keep</DialogClose>
              <Button variant="destructive" onClick={async () => {
                try { await api("/api/hub/runtimes/discard", { build: discard.build }); toast(`Discarded the stopped ${discard.title} download`); } catch (e: any) { toast(e.message, "error"); }
                setDiscard(null); reload();
              }}>Discard</Button>
            </DialogFooter>
          </DialogPopup>
        </Dialog>
      ) : null}
    </Page>
  );
}

type Plan = { label: string; build: string; runtime_bytes: number; caches_bytes: number; devices: { id: string; name: string; state: string }[]; blocker: string | null; kept: string[]; runtime: { path: string }[]; caches: { path: string }[] };

function DeleteVersion({ r, onClose }: { r: Installed; onClose: () => void }) {
  const [plan, setPlan] = React.useState<Plan | null>(null);
  const [busy, setBusy] = React.useState(false);
  const load = React.useCallback(() => api<Plan>(`/api/hub/runtimes/plan?build=${encodeURIComponent(r.build)}`).then(setPlan).catch((e) => toast(e.message, "error")), [r.build]);
  // measured once (a runtime is tens of GB to walk); again while something it waits for (a running device) goes away
  const blocked = React.useRef(false);
  blocked.current = !!plan?.blocker;
  React.useEffect(() => { load(); const iv = setInterval(() => blocked.current && load(), 4000); return () => clearInterval(iv); }, [load]);
  const run = plan?.devices.filter((d) => d.state !== "off") || [];
  const go = async (all: boolean) => {
    setBusy(true);
    try { const x = await api<{ message: string }>("/api/hub/runtimes/delete", { build: r.build, all }); toast(x.message); onClose(); } catch (e: any) { toast(e.message, "error"); setBusy(false); }
  };
  const stop = async () => { try { await api("/api/hub/runtimes/stop-devices", { build: r.build }); toast("Stopping"); } catch (e: any) { toast(e.message, "error"); } };
  return (
    <Dialog open onOpenChange={(v) => !v && !busy && onClose()}>
      <DialogPopup className="sm:max-w-md">
        <DialogHeader><DialogTitle>Delete {r.title}?</DialogTitle></DialogHeader>
        <DialogPanel className="flex flex-col gap-2 text-sm">
          {!plan ? <Busy text="Measuring…" /> : (
            <>
              {plan.devices.length ? <Tip text="They can't start until it is downloaded again"><span className="text-muted-foreground">Used by {plan.devices.map((d) => d.name).join(", ")}</span></Tip> : null}
              {plan.blocker ? <div className="flex items-center gap-2 text-xs text-warning-foreground"><span className="flex-1">{plan.blocker}</span>{run.length ? <Button size="xs" variant="outline" onClick={stop}>{run.length > 1 ? "Stop them" : "Stop it"}</Button> : null}</div> : null}
            </>
          )}
        </DialogPanel>
        <DialogFooter>
          {busy ? <Busy text="Deleting…" /> : null}
          <DialogClose render={<Button variant="ghost" disabled={busy} />}>Cancel</DialogClose>
          <Tip text="Pre-translated code stays, so a new download starts fast"><Button variant="destructive-outline" disabled={!plan || !!plan.blocker || busy} onClick={() => go(false)}>Version only{plan ? ` · ${gb(plan.runtime_bytes)}` : ""}</Button></Tip>
          <Tip text="Also its pre-translated code and caches; data other versions use stays"><Button variant="destructive" disabled={!plan || !!plan.blocker || busy} onClick={() => go(true)}>Everything{plan ? ` · ${gb(plan.runtime_bytes + plan.caches_bytes)}` : ""}</Button></Tip>
        </DialogFooter>
      </DialogPopup>
    </Dialog>
  );
}
