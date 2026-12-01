// The partner of a paired device beside it (core pairs.rs: the watch of an iPhone's active pair at its left, or that
// iPhone at its watch's right): a small live screen of its own socket (JPEG at the width it is drawn), one-finger
// touches, the wheel (a watch's Digital Crown), the crown and side button (or an iPhone's Home and side button). Its
// name opens its own page. PhoneView's fit() sizes both at one scale through `handle`.
import * as React from "react";
import { ChevronDownIcon, ChevronUpIcon, CircleDotIcon, HomeIcon, LockIcon } from "lucide-react";
import { TOKEN, type Phone } from "@/lib/api";
import { Button } from "@/components/ui/button";
import { DeviceState, Tip } from "@/components/kit";
import { wheelOf, type PairHandle } from "./engine";

export default function PairView({ partner, control, handle, order, onResize }: { partner: Phone; control: boolean; handle: React.MutableRefObject<PairHandle | null>; order: "first" | "last"; onResize: () => void }) {
  const el = React.useRef<HTMLDivElement>(null);
  const canvas = React.useRef<HTMLCanvasElement>(null);
  const overlay = React.useRef<HTMLDivElement>(null);
  const toolsRef = React.useRef<HTMLDivElement>(null);
  const ws = React.useRef<WebSocket | null>(null);
  const watch = partner.platform === "watchos";
  const send = (m: object) => { if (control && ws.current && ws.current.readyState === 1) ws.current.send(JSON.stringify(m)); };
  React.useEffect(() => {
    const c = canvas.current!, ctx = c.getContext("2d", { alpha: false })!;
    let alive = true, retry = 0, busy = false, pending: Uint8Array | null = null, connW = 0, want: [number, number] | null = null;
    const wantW = () => Math.max(160, Math.min(720, Math.round((parseFloat(c.style.width) || 200) * (window.devicePixelRatio || 1) / 16) * 16));
    const corner = (w: number, h: number) => { if (typeof partner.corner === "number") c.style.setProperty("--sr", Math.max(2, partner.corner * Math.min(w, h)) + "px"); };
    handle.current = {
      el: el.current!,
      pt: () => partner.pt,
      extra: () => [(toolsRef.current?.offsetWidth || 0) + 6, 28],
      setCanvas: (w, h) => {
        want = [Math.max(40, Math.floor(w)), Math.max(40, Math.floor(h))];
        c.style.width = want[0] + "px";
        c.style.height = want[1] + "px";
        corner(want[0], want[1]);
      },
    };
    if (!want) { const s = partner.screen || [396, 484]; const k = Math.min(1, (watch ? 180 : 260) / s[0]); handle.current.setCanvas(s[0] * k, s[1] * k); }
    const onJpeg = (data: Uint8Array) => {
      if (busy) { pending = data; return; }
      busy = true;
      createImageBitmap(new Blob([data as BlobPart], { type: "image/jpeg" })).then((bm) => {
        if (c.width !== bm.width || c.height !== bm.height) { c.width = bm.width; c.height = bm.height; }
        ctx.drawImage(bm, 0, 0);
        bm.close();
        if (overlay.current) overlay.current.hidden = true;
      }).catch(() => {}).finally(() => { busy = false; if (pending) { const d = pending; pending = null; onJpeg(d); } });
    };
    const connect = () => {
      if (ws.current) { ws.current.onclose = null; ws.current.close(); }
      if (!alive) return;
      connW = wantW();
      const s = new WebSocket(`${location.protocol === "https:" ? "wss:" : "ws:"}//${location.host}/ws/${encodeURIComponent(partner.id)}?codec=jpeg&w=${connW}&q=1&fps=30` + (TOKEN ? "&t=" + encodeURIComponent(TOKEN) : ""));
      ws.current = s;
      s.binaryType = "arraybuffer";
      s.onopen = () => { retry = 0; };
      s.onmessage = (ev) => {
        if (typeof ev.data === "string") {
          const m = JSON.parse(ev.data);
          if (m.t === "state" && !m.running && overlay.current) { overlay.current.hidden = false; overlay.current.textContent = "Off"; }
          return;
        }
        if (new DataView(ev.data).getUint8(0) === 2) onJpeg(new Uint8Array(ev.data, 14));
      };
      s.onclose = () => { if (!alive) return; if (overlay.current) { overlay.current.hidden = false; overlay.current.textContent = "Reconnecting…"; } setTimeout(connect, Math.min(5000, 500 * 2 ** retry++)); };
    };
    requestAnimationFrame(() => { onResize(); connect(); });
    const iv = setInterval(() => { const w = wantW(); if (connW && Math.abs(w - connW) / connW > 0.33) connect(); }, 2000);
    // touches: one finger (no two-finger synthesis on the small screen)
    const norm = (e: PointerEvent | WheelEvent) => { const r = c.getBoundingClientRect(); return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))]; };
    let down = false;
    const pd = (e: PointerEvent) => { if (!control) return; e.preventDefault(); c.setPointerCapture(e.pointerId); c.focus(); down = true; const [x, y] = norm(e); send({ t: "touch", p: "down", x, y }); };
    const pm = (e: PointerEvent) => { if (!down) return; const [x, y] = norm(e); send({ t: "touch", p: "move", x, y }); };
    const pu = (e: PointerEvent) => { if (!down) return; down = false; const [x, y] = norm(e); send({ t: "touch", p: "up", x, y }); };
    const wh = (e: WheelEvent) => { if (!control) return; e.preventDefault(); if (down) return; const r = c.getBoundingClientRect(), [x, y] = norm(e); send({ t: "wheel", ...wheelOf(e), x, y, w: r.width, h: r.height }); };
    c.addEventListener("pointerdown", pd); c.addEventListener("pointermove", pm); c.addEventListener("pointerup", pu); c.addEventListener("pointercancel", pu);
    c.addEventListener("wheel", wh, { passive: false });
    return () => {
      alive = false; clearInterval(iv);
      if (ws.current) { ws.current.onclose = null; ws.current.close(); }
      handle.current = null;
      onResize();
    };
  }, [partner.id]); // eslint-disable-line react-hooks/exhaustive-deps
  const hold = (n: string, icon: React.ReactNode, title: string) => (
    <Tip key={n} text={title}><Button size="icon-xs" variant="ghost" aria-label={title} className="text-muted-foreground"
      onPointerDown={(e) => { e.preventDefault(); (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); send({ t: "button", n, d: true }); }}
      onPointerUp={() => send({ t: "button", n, d: false })} onPointerCancel={() => send({ t: "button", n, d: false })}>{icon}</Button></Tip>
  );
  return (
    <div ref={el} className="flex shrink-0 flex-col gap-1.5" style={{ order: order === "first" ? -1 : 1 }}>
      <div className="flex items-center gap-2 text-xs">
        <Tip text={`Open ${partner.name} · ${partner.model}`}><a href={"#/phone/" + encodeURIComponent(partner.id)} className="truncate font-medium hover:underline">{partner.name}</a></Tip>
        <DeviceState state={partner.state} />
      </div>
      <div className="flex items-center gap-1.5">
        <div className="relative" style={{ lineHeight: 0 }}>
          <canvas ref={canvas} className="pairscreen" width={198} height={242} tabIndex={control ? 0 : -1} />
          <div ref={overlay} className="pointer-events-none absolute inset-0 grid place-items-center rounded-[var(--sr,24px)] bg-black/55 text-xs text-white">Connecting…</div>
        </div>
        {control ? (
          <div ref={toolsRef} className="flex flex-col gap-0.5">
            {watch ? [hold("home", <CircleDotIcon />, "Digital Crown: press"),
              <Tip key="u" text="Digital Crown: turn up"><Button size="icon-xs" variant="ghost" className="text-muted-foreground" onClick={() => send({ t: "crown", d: -120 })}><ChevronUpIcon /></Button></Tip>,
              <Tip key="d" text="Digital Crown: turn down"><Button size="icon-xs" variant="ghost" className="text-muted-foreground" onClick={() => send({ t: "crown", d: 120 })}><ChevronDownIcon /></Button></Tip>,
              hold("side", <LockIcon />, "Side button")]
              : [hold("home", <HomeIcon />, "Home"), hold("lock", <LockIcon />, "Side button")]}
          </div>
        ) : null}
      </div>
    </div>
  );
}
