// The dialogs that change the device list (owner only; share/hub/mod.rs): add, rename, remove, clone, erase. One host
// for all of them (DeviceDialogHost) listens for "x86sim:dialog" events, so a card's menu, a key or the device page can
// open them.
import * as React from "react";
import { DownloadIcon } from "lucide-react";
import { api, phonePath, type Phone } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast } from "@/lib/toast";
import { gb } from "@/lib/format";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Dialog, DialogFooter, DialogHeader, DialogPanel, DialogPopup, DialogTitle, DialogClose } from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Busy, Pick, Tip, Bar } from "@/components/kit";

export type DialogKind = "add" | "rename" | "remove" | "clone" | "erase";
export function openDialog(kind: DialogKind, phone?: Phone) {
  window.dispatchEvent(new CustomEvent("x86sim:dialog", { detail: { kind, phone } }));
}

export function DeviceDialogHost() {
  const [d, setD] = React.useState<{ kind: DialogKind; phone?: Phone } | null>(null);
  React.useEffect(() => {
    const on = (e: Event) => setD((e as CustomEvent).detail);
    const add = () => setD({ kind: "add" });
    window.addEventListener("x86sim:dialog", on);
    window.addEventListener("x86sim:add", add);
    return () => { window.removeEventListener("x86sim:dialog", on); window.removeEventListener("x86sim:add", add); };
  }, []);
  const close = () => setD(null);
  if (!d) return null;
  if (d.kind === "add") return <AddDevice onClose={close} />;
  if (!d.phone) return null;
  if (d.kind === "rename") return <Rename phone={d.phone} onClose={close} />;
  if (d.kind === "remove") return <Remove phone={d.phone} onClose={close} />;
  if (d.kind === "clone") return <Clone phone={d.phone} onClose={close} />;
  return <Erase phone={d.phone} onClose={close} />;
}

type Model = {
  name: string; id: string; platform: string; platform_name: string;
  runtimes: { root: string; build: string; label: string; present: boolean; fits: boolean; preferred: boolean }[];
  download: { build: string; label: string; fetch: { phase: string; pct: number | null } | null } | null;
};

function AddDevice({ onClose }: { onClose: () => void }) {
  const { reloadPhones, go } = useHub();
  const [models, setModels] = React.useState<Model[] | null>(null);
  const [model, setModel] = React.useState<string | null>(null);
  const [rt, setRt] = React.useState<string | null>(null);
  const [name, setName] = React.useState("");
  const [busy, setBusy] = React.useState(false);
  const load = React.useCallback(() => api<Model[]>("/api/hub/models").then(setModels).catch((e) => toast(e.message, "error")), []);
  React.useEffect(() => { load(); const iv = setInterval(load, 3000); return () => clearInterval(iv); }, [load]);
  const m = models?.find((x) => x.name === model) || models?.[0];
  // the newest installed version that takes the model (one made for it first: the iPhone Duo's own build)
  React.useEffect(() => {
    if (!m) return;
    if (!model) setModel(m.name);
    const ok = m.runtimes.filter((r) => r.present && r.fits);
    if (!ok.some((r) => r.root === rt)) setRt((ok.find((r) => r.preferred) || ok[ok.length - 1])?.root ?? null);
  }, [m, model, rt]);
  const can = !!m && !!rt && m.runtimes.some((r) => r.root === rt && r.present && r.fits) && !busy;
  const create = async () => {
    if (!can || !m) return;
    setBusy(true);
    try {
      const r = await api<{ id: string; name: string }>("/api/hub/devices", { model: m.name, runtime: rt, name });
      toast(`${r.name} added`);
      reloadPhones();
      onClose();
      go("#/phone/" + encodeURIComponent(r.id));
    } catch (e: any) { toast(e.message, "error"); setBusy(false); }
  };
  const fetch = async (build: string, label: string) => {
    try { await api("/api/hub/runtimes/fetch", { build, label }); load(); } catch (e: any) { toast(e.message, "error"); }
  };
  const platforms = ["ios", "tvos", "watchos", "xros"];
  const items = (models || []).slice().sort((a, b) => platforms.indexOf(a.platform) - platforms.indexOf(b.platform))
    .map((x) => ({ value: x.name, label: x.name, group: x.platform_name }));
  return (
    <Dialog open onOpenChange={(v) => !v && !busy && onClose()}>
      <DialogPopup className="sm:max-w-md">
        <DialogHeader><DialogTitle>Add a device</DialogTitle></DialogHeader>
        <form className="contents" onSubmit={(e) => { e.preventDefault(); create(); }}>
          <DialogPanel className="grid gap-4">
            {!models ? <Busy text="Reading…" /> : (
              <>
                <Field>
                  <FieldLabel>Model</FieldLabel>
                  <Pick value={m?.name ?? null} onChange={setModel} items={items} label="Model" size="default" className="w-full" />
                </Field>
                <Field>
                  <FieldLabel>{m?.platform_name ?? "iOS"} version</FieldLabel>
                  {m && m.runtimes.some((r) => r.present && r.fits) ? (
                    <Pick value={rt} onChange={setRt} size="default" className="w-full" label="Version" placeholder="Pick one"
                      items={m.runtimes.map((r) => ({ value: r.root, label: r.present ? r.label : `${r.label} · not installed`, disabled: !(r.present && r.fits) }))} />
                  ) : m?.download ? (
                    m.download.fetch ? (
                      <div className="flex w-full flex-col gap-1 text-xs text-muted-foreground">
                        <span>{m.download.label} · {m.download.fetch.phase === "downloading" && m.download.fetch.pct != null ? `Downloading · ${Math.round(m.download.fetch.pct)}%` : m.download.fetch.phase === "decrypting" ? "Decrypting…" : m.download.fetch.phase === "unpacking" ? "Unpacking…" : "Downloading…"}</span>
                        <Bar value={m.download.fetch.pct != null ? m.download.fetch.pct / 100 : null} />
                      </div>
                    ) : (
                      <div className="flex items-center gap-3 text-sm"><span className="text-muted-foreground">Not installed</span>
                        <Button type="button" size="sm" variant="outline" onClick={() => fetch(m.download!.build, m.download!.label)}><DownloadIcon />Download {m.download.label}</Button></div>
                    )
                  ) : (
                    <div className="flex items-center gap-3 text-sm"><span className="text-muted-foreground">Not installed</span>
                      <Button type="button" size="sm" variant="outline" onClick={() => { onClose(); go("#/versions"); }}>Versions</Button></div>
                  )}
                </Field>
                <Field>
                  <FieldLabel>Name</FieldLabel>
                  <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="Optional" maxLength={60} />
                </Field>
              </>
            )}
          </DialogPanel>
          <DialogFooter>
            {busy ? <Busy text="Setting it up…" /> : null}
            <DialogClose render={<Button type="button" variant="ghost" disabled={busy} />}>Cancel</DialogClose>
            <Tip text={can ? "First start takes a few minutes" : "Pick an installed version first"}><Button type="submit" disabled={!can}>Add device</Button></Tip>
          </DialogFooter>
        </form>
      </DialogPopup>
    </Dialog>
  );
}

function Rename({ phone, onClose }: { phone: Phone; onClose: () => void }) {
  const { reloadPhones } = useHub();
  const [name, setName] = React.useState(phone.name);
  const save = async () => {
    try { await api(phonePath(phone.id, "rename"), { name }); toast(`Renamed to ${name.trim()}`); reloadPhones(); onClose(); } catch (e: any) { toast(e.message, "error"); }
  };
  return (
    <Dialog open onOpenChange={(v) => !v && onClose()}>
      <DialogPopup className="sm:max-w-sm">
        <DialogHeader><DialogTitle>Rename device</DialogTitle></DialogHeader>
        <form className="contents" onSubmit={(e) => { e.preventDefault(); save(); }}>
          <DialogPanel><Input autoFocus value={name} onChange={(e) => setName(e.target.value)} maxLength={60} aria-label="Name" /></DialogPanel>
          <DialogFooter>
            <DialogClose render={<Button type="button" variant="ghost" />}>Cancel</DialogClose>
            <Button type="submit" disabled={!name.trim() || name.trim() === phone.name}>Rename</Button>
          </DialogFooter>
        </form>
      </DialogPopup>
    </Dialog>
  );
}

function Remove({ phone, onClose }: { phone: Phone; onClose: () => void }) {
  const { reloadPhones, go, route } = useHub();
  const [plan, setPlan] = React.useState<{ bytes: number; paths: string[]; running: boolean; default: boolean } | null>(null);
  const [busy, setBusy] = React.useState(false);
  React.useEffect(() => { api(phonePath(phone.id, "remove")).then(setPlan).catch((e) => toast(e.message, "error")); }, [phone.id]);
  const go2 = async () => {
    setBusy(true);
    try {
      const r = await api<{ message: string }>(phonePath(phone.id, "remove"), {});
      toast(r.message);
      reloadPhones();
      onClose();
      if (route[0] === "phone") go("#/");
    } catch (e: any) { toast(e.message, "error"); setBusy(false); }
  };
  return (
    <Dialog open onOpenChange={(v) => !v && !busy && onClose()}>
      <DialogPopup className="sm:max-w-sm">
        <DialogHeader><DialogTitle>Remove {phone.name}?</DialogTitle></DialogHeader>
        <DialogPanel className="text-sm text-muted-foreground">
          {!plan ? <Busy text="Measuring…" /> : (
            <Tip text={plan.paths.join("\n")}><span>Apps, data and settings · {plan.bytes < 1e6 ? "under 1 MB" : gb(plan.bytes)}</span></Tip>
          )}
        </DialogPanel>
        <DialogFooter>
          <DialogClose render={<Button variant="ghost" disabled={busy} />}>Cancel</DialogClose>
          <Tip text={plan?.default ? "The main device stays" : plan?.running ? "Stop it first" : ""}>
            <Button variant="destructive" disabled={!plan || plan.running || plan.default || busy} onClick={go2}>Remove</Button>
          </Tip>
        </DialogFooter>
      </DialogPopup>
    </Dialog>
  );
}

function Clone({ phone, onClose }: { phone: Phone; onClose: () => void }) {
  const { reloadPhones } = useHub();
  const [name, setName] = React.useState(`${phone.name} copy`);
  const [busy, setBusy] = React.useState(false);
  const save = async () => {
    setBusy(true);
    try { const r = await api<{ message: string }>(phonePath(phone.id, "clone"), { name }); toast(r.message); reloadPhones(); onClose(); } catch (e: any) { toast(e.message, "error"); setBusy(false); }
  };
  return (
    <Dialog open onOpenChange={(v) => !v && !busy && onClose()}>
      <DialogPopup className="sm:max-w-sm">
        <DialogHeader><DialogTitle>Clone {phone.name}</DialogTitle></DialogHeader>
        <form className="contents" onSubmit={(e) => { e.preventDefault(); save(); }}>
          <DialogPanel><Field><FieldLabel>Name of the copy</FieldLabel><Input autoFocus value={name} onChange={(e) => setName(e.target.value)} maxLength={60} /></Field></DialogPanel>
          <DialogFooter>
            {busy ? <Busy text="Cloning…" /> : null}
            <DialogClose render={<Button type="button" variant="ghost" disabled={busy} />}>Cancel</DialogClose>
            <Button type="submit" disabled={!name.trim() || busy}>Clone</Button>
          </DialogFooter>
        </form>
      </DialogPopup>
    </Dialog>
  );
}

function Erase({ phone, onClose }: { phone: Phone; onClose: () => void }) {
  const [busy, setBusy] = React.useState(false);
  const go2 = async () => {
    setBusy(true);
    try { const r = await api<{ message: string }>(phonePath(phone.id, "erase"), {}); toast(r.message); onClose(); } catch (e: any) { toast(e.message, "error"); setBusy(false); }
  };
  return (
    <Dialog open onOpenChange={(v) => !v && !busy && onClose()}>
      <DialogPopup className="sm:max-w-sm">
        <DialogHeader><DialogTitle>Erase all content and settings of {phone.name}?</DialogTitle></DialogHeader>
        <DialogFooter>
          {busy ? <Busy text="Erasing…" /> : null}
          <DialogClose render={<Button variant="ghost" disabled={busy} />}>Cancel</DialogClose>
          <Button variant="destructive" disabled={busy} onClick={go2}>Erase</Button>
        </DialogFooter>
      </DialogPopup>
    </Dialog>
  );
}
