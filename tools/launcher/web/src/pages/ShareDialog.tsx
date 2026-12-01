// Share (the server's owner): a new link (one device or all, watch only or watch and drive, how long), the tunnels
// that make links reach other machines (Tailscale, Funnel, Cloudflare), and the links handed out. Every link carries a
// token; the page itself stays on this machine unless a tunnel is on.
import * as React from "react";
import { api, withToken, type Phone } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast, copy } from "@/lib/toast";
import { fmtWhen } from "@/lib/format";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Dialog, DialogHeader, DialogPanel, DialogPopup, DialogTitle } from "@/components/ui/dialog";
import { Busy, Dot, Pick, Seg, Tip } from "@/components/kit";

type Tunnel = { kind: string; state: string; url: string | null; error: string | null };
type Urls = { tunnels: Tunnel[]; available: { tailscale: boolean; tailscale_ready: boolean; tailscale_detail: string; cloudflared: boolean } };
type Link = { id: string; role: string; phone: string | null; expires: number | null };
type Made = { role: string; phone: string | null; expires: number; urls: { kind: string; url: string }[] };

const KIND: Record<string, string> = { local: "This machine", lan: "Local network", tailscale: "Tailscale", funnel: "Funnel", cloudflared: "Cloudflare" };

export default function ShareDialog({ phone, onClose }: { phone: string | null; onClose: () => void }) {
  const { phones } = useHub();
  const [dev, setDev] = React.useState(phone || "");
  const [role, setRole] = React.useState<"view" | "control">("view");
  const [ttl, setTtl] = React.useState("3600");
  const [made, setMade] = React.useState<Made | null>(null);
  const [urls, setUrls] = React.useState<Urls | null>(null);
  const [links, setLinks] = React.useState<Link[] | null>(null);
  const [busy, setBusy] = React.useState<string | null>(null);
  const loadUrls = React.useCallback(() => api<Urls>("/api/urls").then(setUrls).catch(() => {}), []);
  const loadLinks = React.useCallback(() => api<Link[]>("/api/links").then(setLinks).catch(() => {}), []);
  React.useEffect(() => { loadUrls(); loadLinks(); const iv = setInterval(loadUrls, 3000); return () => clearInterval(iv); }, [loadUrls, loadLinks]);
  const name = (id: string | null) => (id ? phones.find((p) => p.id === id)?.name || id : "Every device");
  const make = async () => {
    try { setMade(await api<Made>("/api/links", { phone: dev || null, role, ttl_s: Number(ttl) })); loadLinks(); } catch (e: any) { toast(e.message, "error"); }
  };
  const tunnel = async (kind: string, on: boolean) => {
    setBusy(kind);
    try { await api("/api/tunnel", { kind, on }); } catch (e: any) { toast(e.message, "error"); }
    setBusy(null);
    loadUrls();
  };
  const a = urls?.available;
  const rows: [string, string, string, boolean, string][] = a ? [
    ["tailscale", "Tailscale", "your tailnet only", a.tailscale_ready, a.tailscale ? a.tailscale_detail : "Not installed"],
    ["funnel", "Funnel", "public", a.tailscale_ready, "Through Tailscale"],
    ["cloudflared", "Cloudflare", "public", a.cloudflared, a.cloudflared ? "trycloudflare.com" : "Not installed"],
  ] : [];
  const best = made ? made.urls.find((x) => x.kind !== "local") || made.urls[0] : null;
  return (
    <Dialog open onOpenChange={(v) => !v && onClose()}>
      <DialogPopup className="sm:max-w-lg">
        <DialogHeader><DialogTitle>Share</DialogTitle></DialogHeader>
        <DialogPanel className="flex flex-col gap-5">
          <section className="flex flex-col gap-3">
            <h3 className="text-sm font-medium">New link</h3>
            <div className="flex flex-wrap items-center gap-2">
              <Pick value={dev} onChange={setDev} label="Device" className="min-w-48"
                items={[{ value: "", label: "Every device" }, ...phones.map((p: Phone) => ({ value: p.id, label: p.pair ? `${p.name} + ${p.pair.peer_name}` : p.name }))]} />
              <Seg value={role} onChange={setRole} label="Access" items={[["view", "Watch only"], ["control", "Watch and drive"]]} />
              <Pick value={ttl} onChange={setTtl} label="Expires" className="min-w-32"
                items={[["900", "15 min"], ["3600", "1 hour"], ["28800", "8 hours"], ["86400", "1 day"], ["604800", "1 week"]].map(([v, l]) => ({ value: v, label: l }))} />
              <Button onClick={make}>Make link</Button>
            </div>
            {made && best ? (
              <div className="flex gap-3 rounded-lg border p-3">
                <Tip text={"Scan to open " + best.url}><img className="size-28 shrink-0 rounded bg-white p-1" src={withToken("/api/qr.svg?text=" + encodeURIComponent(best.url))} alt="QR code of the link" /></Tip>
                <div className="flex min-w-0 flex-1 flex-col gap-2 text-xs">
                  <span><b>{made.role === "control" ? "Watch and drive" : "Watch only"}</b> · {name(made.phone)} · until {fmtWhen(made.expires)}</span>
                  {made.urls.map((x) => (
                    <div key={x.url} className="flex items-center gap-2">
                      <span className="rounded border px-1.5 py-0.5 text-[11px] text-muted-foreground">{KIND[x.kind] || x.kind}</span>
                      <code className="min-w-0 flex-1 truncate" title={x.url}>{x.url}</code>
                      <Button size="xs" variant="outline" onClick={() => copy(x.url)}>Copy</Button>
                    </div>
                  ))}
                  {made.urls.every((x) => x.kind === "local") ? <Tip text="Turn on a tunnel under Remote access for others"><span className="text-muted-foreground">This machine only</span></Tip> : null}
                </div>
              </div>
            ) : null}
          </section>
          <section className="flex flex-col gap-2">
            <Tip text="Every link carries a token; anyone holding a drive link can use the devices"><h3 className="self-start text-sm font-medium">Remote access</h3></Tip>
            <div className="divide-y rounded-lg border">
              {!urls ? <div className="p-3"><Busy text="Looking…" /></div> : rows.map(([kind, label, scope, ok, detail]) => {
                const t = urls.tunnels.find((x) => x.kind === kind);
                const on = !!t && (t.state === "up" || t.state === "starting");
                const starting = busy === kind || t?.state === "starting";
                const sub = t ? (t.state === "up" ? t.url : t.state === "failed" ? "Failed: " + (t.error || "unknown error") : "Starting…") : detail;
                return (
                  <div key={kind} className="flex items-center gap-3 px-3 py-2.5">
                    <Dot state={t?.state === "up" ? "running" : t?.state === "failed" ? "failed" : starting ? "starting" : "off"} />
                    <div className="min-w-0 flex-1">
                      <div className="text-sm">{label} <span className="text-xs text-muted-foreground">{scope}</span></div>
                      <div className={"truncate text-xs " + (t?.state === "failed" ? "text-destructive-foreground" : "text-muted-foreground")} title={sub || ""}>{sub}</div>
                    </div>
                    {t?.state === "up" && t.url ? <Button size="xs" variant="ghost" onClick={() => copy(t.url!)}>Copy</Button> : null}
                    <Switch aria-label={label} checked={on} disabled={(!ok && !on) || starting || !!busy} onCheckedChange={(v) => tunnel(kind, v)} />
                  </div>
                );
              })}
            </div>
          </section>
          <section className="flex flex-col gap-2">
            <h3 className="text-sm font-medium">Links made</h3>
            <div className="divide-y rounded-lg border">
              {!links ? <div className="p-3"><Busy /></div> : !links.length ? <div className="p-3 text-sm text-muted-foreground">No links yet</div> : links.map((x) => (
                <div key={x.id} className="flex items-center gap-3 px-3 py-2.5 text-sm">
                  <Dot state={x.role === "control" ? "running" : "off"} />
                  <div className="min-w-0 flex-1">
                    <div>{x.role === "control" ? "Watch and drive" : "Watch only"}</div>
                    <div className="truncate text-xs text-muted-foreground">{name(x.phone)} · {x.expires ? "until " + fmtWhen(x.expires) : "until the server stops"}</div>
                  </div>
                  <Button size="xs" variant="destructive-outline" onClick={async () => { await api("/api/links/revoke", { id: x.id }).catch((e) => toast(e.message, "error")); loadLinks(); }}>Revoke</Button>
                </div>
              ))}
            </div>
          </section>
        </DialogPanel>
      </DialogPopup>
    </Dialog>
  );
}
