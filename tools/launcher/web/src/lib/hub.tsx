// What every page shares: who this is (/api/me), the device list (polled), the hub's state (owner only: what runs,
// background work, messages from it), the route (#/…) and the look.
import * as React from "react";
import { api, ApiError, type Me, type Phone } from "@/lib/api";
import { toast } from "@/lib/toast";

export type HubSettings = {
  thumbnails: boolean; open_on_start: boolean; card_w: number; sort: string; check_updates: boolean; channel: string; appearance: string; aot_auto: boolean;
};
export type HubState = {
  running: number; memory_mb: number; n: number; messages: { n: number; text: string }[];
  aot: { building: boolean; progress: any };
  update: { supported: boolean; version: string; phase: string; release: { tag: string } | null; progress: number | null; check: boolean };
  setup_needed: boolean; hub: HubSettings; local: boolean; pools: boolean;
};

type Ctx = {
  me: Me;
  phones: Phone[];
  reloadPhones: () => void;
  hub: HubState | null;
  reloadHub: () => void;
  route: string[];
  go: (hash: string) => void;
};
const HubCtx = React.createContext<Ctx | null>(null);
export const useHub = () => React.useContext(HubCtx)!;

function parseRoute(): string[] {
  const h = location.hash.replace(/^#\/?/, "");
  return h ? h.split("/").map(decodeURIComponent) : [];
}

export function HubProvider({ me, children }: { me: Me; children: React.ReactNode }) {
  const [phones, setPhones] = React.useState<Phone[]>([]);
  const [hub, setHub] = React.useState<HubState | null>(null);
  const [route, setRoute] = React.useState(parseRoute);
  const seen = React.useRef(0);
  const first = React.useRef(true);
  const loadPhones = React.useCallback(async () => {
    try { setPhones(await api<Phone[]>("/api/phones")); } catch (e) { if (e instanceof ApiError && e.status === 401) location.reload(); }
  }, []);
  const loadHub = React.useCallback(async () => {
    if (!me.owner) return;
    try {
      const s = await api<HubState>(`/api/hub/state?after=${seen.current}`);
      // messages from background work (a download started, a pool, a stalled first boot), not those from before
      if (!first.current) for (const m of s.messages) toast(m.text);
      first.current = false;
      seen.current = s.n;
      setHub(s);
    } catch {}
  }, [me.owner]);
  React.useEffect(() => {
    loadPhones();
    loadHub();
    const a = setInterval(() => { if (!document.hidden) loadPhones(); }, 2000);
    const b = setInterval(() => { if (!document.hidden) loadHub(); }, 2000);
    const onHash = () => setRoute(parseRoute());
    window.addEventListener("hashchange", onHash);
    return () => { clearInterval(a); clearInterval(b); window.removeEventListener("hashchange", onHash); };
  }, [loadPhones, loadHub]);
  // the look: Settings › Appearance (system, dark, light)
  const appearance = hub?.hub.appearance || (() => { try { return localStorage.getItem("x86sim.look") || "system"; } catch { return "system"; } })();
  React.useEffect(() => {
    const mq = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = appearance === "dark" || (appearance !== "light" && mq.matches);
      document.documentElement.classList.toggle("dark", dark);
    };
    apply();
    try { localStorage.setItem("x86sim.look", appearance); } catch {}
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [appearance]);
  const go = React.useCallback((h: string) => { location.hash = h; }, []);
  const v = React.useMemo(() => ({ me, phones, reloadPhones: loadPhones, hub, reloadHub: loadHub, route, go }), [me, phones, loadPhones, hub, loadHub, route, go]);
  return <HubCtx.Provider value={v}>{children}</HubCtx.Provider>;
}
