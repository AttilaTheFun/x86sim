// x86Sim hub: a sidebar of pages (Devices, Versions, Pre-translate, Settings, Setup, Develop) for the server's owner,
// a device's page for everyone a link lets in. Keys: 1–6 the pages, n a new device, ? the list of keys.
import * as React from "react";
import { DownloadIcon, HammerIcon, LayoutGridIcon, Settings2Icon, WrenchIcon, ZapIcon, Share2Icon, RefreshCwIcon, MenuIcon, XIcon } from "lucide-react";
import { api, ApiError, startPhone, type Me } from "@/lib/api";
import { HubProvider, useHub } from "@/lib/hub";
import { fmtMem } from "@/lib/format";
import { cn } from "@/lib/utils";
import { ToastProvider } from "@/components/ui/toast";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import { Dialog, DialogPopup, DialogHeader, DialogTitle, DialogPanel } from "@/components/ui/dialog";
import { Dot, Tip, Bar } from "@/components/kit";
import { toast } from "@/lib/toast";
import Devices from "@/pages/Devices";
import Versions from "@/pages/Versions";
import Pretranslate from "@/pages/Pretranslate";
import Settings from "@/pages/Settings";
import Setup from "@/pages/Setup";
import Develop from "@/pages/Develop";
import PhoneView from "@/phone/PhoneView";
import ShareDialog from "@/pages/ShareDialog";

export default function App() {
  const [me, setMe] = React.useState<Me | null>(null);
  const [err, setErr] = React.useState<{ title: string; text: string } | null>(null);
  React.useEffect(() => {
    api<Me>("/api/me").then((m) => {
      setMe(m);
      const p = startPhone || m.phone;
      if (p && !location.hash) location.hash = "#/phone/" + encodeURIComponent(p);
    }).catch((e: ApiError) => setErr(e.status === 401 ? { title: "This link needs a valid token", text: "Expired or revoked" } : { title: "Can't reach the server", text: e.message }));
  }, []);
  return (
    <TooltipProvider delay={400}>
      <ToastProvider position="bottom-center">
        {err ? (
          <div className="grid h-full place-items-center p-8 text-center">
            <div><h2 className="text-base font-semibold">{err.title}</h2><p className="mt-1 text-sm text-muted-foreground">{err.text}</p></div>
          </div>
        ) : me ? (
          <HubProvider me={me}><Shell /></HubProvider>
        ) : null}
      </ToastProvider>
    </TooltipProvider>
  );
}

const PAGES: [string, string, React.ComponentType<{ className?: string }>][] = [
  ["", "Devices", LayoutGridIcon],
  ["versions", "Versions", DownloadIcon],
  ["aot", "Pre-translate", ZapIcon],
  ["settings", "Settings", Settings2Icon],
  ["setup", "Setup", WrenchIcon],
  ["develop", "Develop", HammerIcon],
];

function typing(e: KeyboardEvent) {
  const t = e.target as HTMLElement | null;
  if (!t) return false;
  return t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName) || t.tagName === "CANVAS" || !!t.closest("[role=dialog],[role=menu],[role=listbox]");
}

function Shell() {
  const { me, route, go, hub, phones } = useHub();
  const owner = me.owner;
  const [help, setHelp] = React.useState(false);
  const [share, setShare] = React.useState<string | null | false>(false);
  const [nav, setNav] = React.useState(false);
  const page = route[0] || "";
  // the first visit with nothing set up yet: the setup steps
  const sent = React.useRef(false);
  React.useEffect(() => {
    if (hub && !sent.current) {
      sent.current = true;
      if (hub.setup_needed && !location.hash) go("#/setup");
    }
  }, [hub, go]);
  // Settings › Open a device when it starts
  const prev = React.useRef<Record<string, string>>({});
  React.useEffect(() => {
    if (hub?.hub.open_on_start && page === "") {
      const started = phones.find((p) => p.state === "starting" && prev.current[p.id] === "off");
      if (started) go("#/phone/" + encodeURIComponent(started.id));
    }
    prev.current = Object.fromEntries(phones.map((p) => [p.id, p.state]));
  }, [phones, hub, page, go]);
  React.useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey || typing(e)) return;
      if (e.key === "?") { e.preventDefault(); setHelp(true); return; }
      if (!owner) return;
      const n = "123456".indexOf(e.key);
      if (n >= 0) { e.preventDefault(); go("#/" + PAGES[n][0]); return; }
      if (e.key === "n") { e.preventDefault(); if (page !== "") go("#/"); window.dispatchEvent(new CustomEvent("x86sim:add")); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [owner, page, go]);
  React.useEffect(() => { setNav(false); }, [page]);
  React.useEffect(() => {
    const open = (e: Event) => setShare((e as CustomEvent).detail ?? null);
    window.addEventListener("x86sim:share", open);
    return () => window.removeEventListener("x86sim:share", open);
  }, []);

  const content = page === "phone" && route[1] ? <PhoneView key={route[1]} id={route[1]} />
    : !owner ? <Devices />
    : page === "versions" ? <Versions />
    : page === "aot" ? <Pretranslate />
    : page === "settings" ? <Settings />
    : page === "setup" ? <Setup />
    : page === "develop" ? <Develop />
    : <Devices />;

  return (
    <div className="flex h-full">
      {owner ? (
        <>
          <aside className={cn("fixed inset-y-0 left-0 z-40 flex w-52 shrink-0 flex-col border-r bg-sidebar text-sidebar-foreground transition-transform md:static md:translate-x-0", nav ? "translate-x-0" : "-translate-x-full")}>
            <div className="flex h-12 items-center gap-2 px-4">
              <img src="icon.png" alt="" className="size-5 rounded" />
              <span className="font-semibold text-foreground">x86Sim</span>
              <div className="grow" />
              <Button size="icon-sm" variant="ghost" className="md:hidden" aria-label="Close" onClick={() => setNav(false)}><XIcon /></Button>
            </div>
            <nav className="flex flex-col gap-0.5 px-2">
              {PAGES.map(([k, label, Icon], i) => {
                const on = k === "" ? page === "" || page === "phone" : page === k;
                const badge = k === "" ? (phones.length ? String(phones.length) : "") : k === "aot" && hub?.aot.building ? "•" : "";
                return (
                  <a key={k} href={"#/" + k} className={cn("flex h-8 items-center gap-2.5 rounded-md px-2.5 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring", on ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground" : "hover:bg-sidebar-accent/60 hover:text-sidebar-accent-foreground")}>
                    <Icon className="size-4" />
                    <span className="flex-1">{label}</span>
                    {badge ? <span className="text-xs text-muted-foreground">{badge}</span> : null}
                    <Kbd className="hidden lg:inline-flex">{i + 1}</Kbd>
                  </a>
                );
              })}
            </nav>
            <div className="grow" />
            <SidebarFoot />
          </aside>
          {nav ? <div className="fixed inset-0 z-30 bg-black/30 md:hidden" onClick={() => setNav(false)} /> : null}
        </>
      ) : null}
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-12 shrink-0 items-center gap-2 border-b px-3 sm:px-4">
          {owner ? <Button size="icon-sm" variant="ghost" className="md:hidden" aria-label="Pages" onClick={() => setNav(true)}><MenuIcon /></Button> : <span className="font-semibold">x86Sim</span>}
          <div id="crumb" className="flex min-w-0 flex-1 items-center gap-2" />
          <div id="acts" className="flex items-center gap-2" />
          {!owner ? <span className="rounded-md border px-2 py-0.5 text-xs text-muted-foreground">{me.role === "control" ? "Watch and drive" : "Watch only"}</span> : null}
          {owner ? (
            <Tip text="Links and remote access"><Button size="sm" variant="outline" onClick={() => setShare(page === "phone" ? route[1] : null)}><Share2Icon />Share</Button></Tip>
          ) : null}
        </header>
        <main className="min-h-0 flex-1 overflow-y-auto">{content}</main>
      </div>
      <HelpDialog open={help} onOpenChange={setHelp} page={page} owner={owner} />
      {owner && share !== false ? <ShareDialog phone={share} onClose={() => setShare(false)} /> : null}
    </div>
  );
}

function SidebarFoot() {
  const { hub, reloadHub } = useHub();
  if (!hub) return null;
  const u = hub.update;
  const act = async (what: string) => {
    try { await api(`/api/hub/update/${what}`, {}); reloadHub(); if (what === "restart") toast("Restarting x86Sim…"); } catch (e: any) { toast(e.message, "error"); }
  };
  return (
    <div className="flex flex-col gap-2 border-t p-3 text-xs">
      {u.check && u.phase === "available" && u.release ? <Button size="sm" onClick={() => act("download")}><DownloadIcon />Update to {u.release.tag}</Button> : null}
      {u.phase === "downloading" && u.release ? <div className="flex flex-col gap-1"><span>Downloading {u.release.tag} · {Math.round((u.progress || 0) * 100)}%</span><Bar value={u.progress || 0} /></div> : null}
      {u.phase === "ready" && u.release ? (
        <Tip text={hub.running ? "Running devices keep running" : ""}><Button size="sm" onClick={() => act("restart")}><RefreshCwIcon />Restart for {u.release.tag}</Button></Tip>
      ) : null}
      {hub.aot.building ? <span className="text-muted-foreground">Pre-translating{hub.aot.progress?.chunks_total ? ` · ${Math.round((hub.aot.progress.chunks_done / hub.aot.progress.chunks_total) * 100)}%` : ""}</span> : null}
      <span className="flex items-center gap-2 text-muted-foreground">
        <Dot state={hub.running ? "running" : "off"} />
        {hub.running ? `${hub.running} running · ${fmtMem(hub.memory_mb)}` : "Nothing running"}
      </span>
      <span className="flex items-center gap-1.5 text-muted-foreground"><Kbd>?</Kbd>keys</span>
    </div>
  );
}

const KEYS: Record<string, [string, string][]> = {
  "": [["n", "add a device"], ["Enter", "open the device under the cursor"], ["←↑↓→ / hjkl", "move between devices"], ["s", "start / stop it"], ["r", "restart it"], ["F2", "rename it"], ["Delete", "remove it (when off)"]],
  phone: [["Click the screen", "keys go to the device; click outside to get them back"], ["Alt + drag", "pinch / rotate"], ["Shift + drag", "two-finger pan"], ["Wheel", "scroll"], ["F1 – F4", "home, lock, volume"], ["Ctrl+V", "paste into the device"]],
  versions: [], aot: [], settings: [], setup: [], develop: [],
};
function HelpDialog({ open, onOpenChange, page, owner }: { open: boolean; onOpenChange: (v: boolean) => void; page: string; owner: boolean }) {
  const rows: [string, string][] = [...(owner ? [["1 – 6", "Devices, Versions, Pre-translate, Settings, Setup, Develop"], ["n", "add a device"]] as [string, string][] : []), ["?", "this list"], ...(KEYS[page] || [])];
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogPopup className="sm:max-w-md">
        <DialogHeader><DialogTitle>Keys</DialogTitle></DialogHeader>
        <DialogPanel>
          <div className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
            {rows.map(([k, v]) => <React.Fragment key={k}><Kbd className="justify-self-start">{k}</Kbd><span className="text-muted-foreground">{v}</span></React.Fragment>)}
          </div>
        </DialogPanel>
      </DialogPopup>
    </Dialog>
  );
}

