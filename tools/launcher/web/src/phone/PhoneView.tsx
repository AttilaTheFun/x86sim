// One device: its screen (engine.ts) with the tool column beside it (the hardware buttons by platform, the device's
// actions, then the page's own tools), the paired device beside it, and the side panel of folds (panels.tsx).
import * as React from "react";
import { createPortal } from "react-dom";
import {
  HomeIcon, LockIcon, Volume2Icon, Volume1Icon, MicIcon, ZapIcon, LayoutGridIcon, RotateCcwIcon, RotateCwIcon, VibrateIcon, MousePointer2Icon, KeyboardIcon,
  VolumeXIcon, VolumeIcon, CameraIcon, ScanTextIcon, CircleIcon, SquareIcon, Share2Icon, TvIcon, PlayIcon, ArrowLeftIcon, ChevronUpIcon, ChevronDownIcon,
  CircleDotIcon, HandIcon, WavesIcon, BellOffIcon, PanelRightIcon, BookOpenIcon, TabletIcon, ChevronLeftIcon,
} from "lucide-react";
import { api, phonePath, withToken, type Phone } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast } from "@/lib/toast";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { Dialog, DialogFooter, DialogHeader, DialogPanel, DialogPopup, DialogTitle, DialogClose } from "@/components/ui/dialog";
import { Popover, PopoverPopup, PopoverTrigger } from "@/components/ui/popover";
import { DeviceState, StateBadge, Tip } from "@/components/kit";
import { Engine, type Hello, type PairHandle, type State } from "./engine";
import { SidePanels, HingePanel } from "./panels";
import PairView from "./PairView";
import { DeviceDialogHost } from "@/pages/DeviceDialogs";

export type View = {
  id: string; phone: Phone | undefined; hello: Hello | null; state: State | null; engine: Engine | null;
  control: boolean; owner: boolean; stats: string; sound: boolean; mic: boolean; fps: () => number;
};

function useTarget(id: string) {
  const [el, setEl] = React.useState<HTMLElement | null>(null);
  React.useEffect(() => { setEl(document.getElementById(id)); }, [id]);
  return el;
}

/** An icon button of the tool column; `up` makes it a held button (down on press, up on release) */
function Tool({ icon, title, down, up, on, className }: { icon: React.ReactNode; title: string; down: () => void; up?: () => void; on?: boolean; className?: string }) {
  const props = up
    ? { onPointerDown: (e: React.PointerEvent) => { e.preventDefault(); (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); down(); }, onPointerUp: up, onPointerCancel: up }
    : { onClick: down };
  return (
    <Tip text={title} side="left">
      <Button type="button" size="icon-sm" variant="ghost" aria-label={title} aria-pressed={on} className={cn("text-muted-foreground hover:text-foreground", on && "bg-accent text-foreground", className)} {...props}>{icon}</Button>
    </Tip>
  );
}

export default function PhoneView({ id }: { id: string }) {
  const { me, phones, go, reloadPhones } = useHub();
  const control = me.role === "control";
  const phone = phones.find((p) => p.id === id || p.name === id);
  const stage = React.useRef<HTMLDivElement>(null);
  const wrap = React.useRef<HTMLDivElement>(null);
  const canvas = React.useRef<HTMLCanvasElement>(null);
  const dots = React.useRef<HTMLDivElement>(null);
  const overlay = React.useRef<HTMLDivElement>(null);
  const tools = React.useRef<HTMLDivElement>(null);
  const side = React.useRef<HTMLElement>(null);
  const pair = React.useRef<PairHandle | null>(null);
  const [engine, setEngine] = React.useState<Engine | null>(null);
  const [hello, setHello] = React.useState<Hello | null>(null);
  const [state, setState] = React.useState<State | null>(null);
  const [stats, setStats] = React.useState("");
  const [audio, setAudio] = React.useState<[boolean, boolean]>([false, false]);
  const [rec, setRec] = React.useState(false);
  const [pointer, setPointer] = React.useState(false);
  const [paste, setPaste] = React.useState(false);
  const crumb = useTarget("crumb");
  const acts = useTarget("acts");

  React.useEffect(() => {
    const e = new Engine({
      id, control,
      canvas: canvas.current!, wrap: wrap.current!, dots: dots.current!, overlay: overlay.current!, stage: stage.current!,
      toolsWidth: () => tools.current?.offsetWidth || 0,
      pair: () => pair.current,
      onHello: (h) => { setHello({ ...h }); document.title = h.name + " · x86Sim"; },
      onState: (s) => setState(s),
      onStats: setStats,
      onAudio: (s, m) => setAudio([s, m]),
      onRec: setRec,
      toast: (m) => toast(m),
    });
    setEngine(e);
    return () => { e.close(); document.title = "x86Sim"; };
  }, [id, control]);
  React.useEffect(() => { if (engine && phone) engine.setPhone(phone); }, [engine, phone]);

  const p = hello?.platform || phone?.platform;
  const peer = phone?.pair?.peer ? phones.find((x) => x.id === phone.pair!.peer) : undefined;
  const view: View = { id: phone?.id || id, phone, hello, state, engine, control, owner: me.owner, stats, sound: audio[0], mic: audio[1], fps: () => engine?.curFps || 0 };
  const st = phone?.state || (state ? (state.running ? "running" : "off") : "");
  const send = (o: object) => engine?.send(o);
  const hold = (n: string, icon: React.ReactNode, title: string) => <Tool key={n} icon={icon} title={title} down={() => send({ t: "button", n, d: true })} up={() => send({ t: "button", n, d: false })} />;
  const gap = (k: string) => <div key={k} className="my-1 h-px w-6 bg-border" />;

  const toolList: React.ReactNode[] = [];
  if (control && p) {
    if (p === "tvos") toolList.push(hold("tv", <TvIcon />, "TV / home (F1)"), hold("volup", <Volume2Icon />, "Volume up"), hold("voldown", <Volume1Icon />, "Volume down"), hold("mute", <BellOffIcon />, "Mute"), hold("siri", <MicIcon />, "Siri"), hold("menu", <ArrowLeftIcon />, "Back (Esc)"), hold("playpause", <PlayIcon />, "Play / Pause"));
    else if (p === "watchos" || p === "xros") toolList.push(hold("home", <CircleDotIcon />, "Digital Crown: press"), <Tool key="cu" icon={<ChevronUpIcon />} title="Digital Crown: turn up" down={() => send({ t: "crown", d: -120 })} />, <Tool key="cd" icon={<ChevronDownIcon />} title="Digital Crown: turn down" down={() => send({ t: "crown", d: 120 })} />, hold("side", <LockIcon />, p === "xros" ? "Top button" : "Side button"));
    else toolList.push(hold("home", <HomeIcon />, "Home (F1)"), hold("lock", <LockIcon />, "Lock: the side button (F2)"), hold("volup", <Volume2Icon />, "Volume up (F3)"), hold("voldown", <Volume1Icon />, "Volume down (F4)"), hold("siri", <MicIcon />, "Siri"), hold("action", <ZapIcon />, "Action button"), <Tool key="sw" icon={<LayoutGridIcon />} title="App Switcher" down={() => send({ t: "sys", a: "app_switcher" })} />);
    toolList.push(gap("g1"));
    if (p === "ios") {
      toolList.push(<Tool key="rl" icon={<RotateCcwIcon />} title="Rotate left" down={() => send({ t: "rotate", dir: "left" })} />, <Tool key="rr" icon={<RotateCwIcon />} title="Rotate right" down={() => send({ t: "rotate", dir: "right" })} />);
      if (hello?.two_screens && engine) toolList.push(
        <Popover key="hinge">
          <Tip text="Hinge: fold, half open, unfold" side="left"><PopoverTrigger render={<Button size="icon-sm" variant="ghost" aria-label="Hinge" className="text-muted-foreground" />}>{(state?.hinge ?? hello.hinge ?? 180) >= 10 ? <BookOpenIcon /> : <TabletIcon />}</PopoverTrigger></Tip>
          <PopoverPopup side="left" className="w-80"><HingePanel v={view} /></PopoverPopup>
        </Popover>);
      toolList.push(<Tool key="sh" icon={<VibrateIcon />} title="Shake" down={() => send({ t: "shake" })} />);
      if (hello?.ipad || phone?.ipad) toolList.push(<Tool key="ptr" icon={<MousePointer2Icon />} title="Pointer capture: the mouse drives the iPad's pointer" on={pointer} down={() => { const v = !pointer; setPointer(v); engine?.setPointer(v); }} />);
    }
    if (p === "watchos") toolList.push(<Tool key="dt" icon={<HandIcon />} title="Double tap (hand gesture)" down={() => send({ t: "sys", a: "double_tap" })} />, <Tool key="wf" icon={<WavesIcon />} title="Wrist flick (hand gesture)" down={() => send({ t: "sys", a: "wrist_flick" })} />);
    toolList.push(<Tool key="ty" icon={<KeyboardIcon />} title="Type text into the device (Ctrl+V pastes)" down={() => setPaste(true)} />);
  }
  toolList.push(gap("g2"));
  if (me.owner) toolList.push(<Tool key="share" icon={<Share2Icon />} title="Share this device" down={() => window.dispatchEvent(new CustomEvent("x86sim:share", { detail: phone?.id || id }))} />);
  toolList.push(
    <Tool key="snd" icon={audio[0] ? <VolumeIcon /> : <VolumeXIcon />} on={audio[0]} title="The device's sound in this browser" down={() => (engine?.soundOn ? engine.soundStop() : engine?.soundStart())} />,
    <Tool key="rec" icon={rec ? <SquareIcon className="text-destructive" /> : <CircleIcon />} on={rec} title="Record the screen to a video file" down={() => engine?.toggleRec()} />,
    <Tip key="shot" text="Screenshot (PNG)" side="left"><Button size="icon-sm" variant="ghost" className="text-muted-foreground" render={<a href={withToken(phonePath(phone?.id || id, "screenshot.png"))} download aria-label="Screenshot (PNG)" />}><CameraIcon /></Button></Tip>,
    <Tip key="marks" text="Screenshot with every element's @ref" side="left"><Button size="icon-sm" variant="ghost" className="text-muted-foreground" render={<a href={withToken(phonePath(phone?.id || id, "screenshot.png") + "?marks=all")} download aria-label="Screenshot with marks" />}><ScanTextIcon /></Button></Tip>,
  );

  const power = async (what: string) => {
    try { await api(phonePath(phone?.id || id, what), {}); toast(what === "start" ? "Starting…" : what === "stop" ? "Stopping…" : "Restarting…"); reloadPhones(); } catch (e: any) { toast(e.message, "error"); }
  };
  const pairApply = async () => {
    try { const r = await api<{ restarting: string[] }>(phonePath(phone?.id || id, "pair_apply"), {}); toast(r.restarting?.length ? "Restarting " + r.restarting.join(", ") + "…" : "Done"); reloadPhones(); } catch (e: any) { toast(e.message, "error"); }
  };
  const running = st === "running" || st === "starting";
  return (
    <div className="flex h-full flex-col lg:flex-row">
      {crumb ? createPortal(
        <>
          <Tip text="All devices"><a href="#/" className="flex items-center text-sm text-muted-foreground hover:text-foreground"><ChevronLeftIcon className="size-4" /><span className="hidden sm:inline">Devices</span></a></Tip>
          <span className="text-muted-foreground">/</span>
          <span className="truncate text-sm font-semibold">{hello?.name || phone?.name || id}</span>
          <span className="hidden truncate text-xs text-muted-foreground md:inline">{[phone?.model || hello?.model, phone?.os || hello?.os].filter(Boolean).join(" · ")}</span>
          {st ? <DeviceState state={st} /> : null}
          {phone?.needs_restart ? <StateBadge tone="warning" tip="Feature or start settings changed since this device started">Restart to apply</StateBadge> : null}
        </>, crumb) : null}
      {acts && control ? createPortal(
        <>
          {st === "off" && phone?.installed !== false ? <Button size="sm" onClick={() => power("start")}>Start</Button> : null}
          {st === "running" && phone?.pair_pending && !me.phone ? <Tip text="Pairing changed since this device started"><Button size="sm" onClick={pairApply}>Restart to apply</Button></Tip>
            : st === "running" ? <Tip text={phone?.needs_restart ? "Feature or start settings changed since this device started" : "Stop and start again"}><Button size="sm" variant={phone?.needs_restart ? "default" : "outline"} onClick={() => power("restart")}>{phone?.needs_restart ? "Restart to apply" : "Restart"}</Button></Tip> : null}
          {running ? <Button size="sm" variant="outline" onClick={() => power("stop")}>Stop</Button> : null}
        </>, acts) : null}
      <div ref={stage} className="relative flex h-[72dvh] min-h-0 min-w-0 shrink-0 items-center justify-center gap-3.5 bg-[var(--stage)] p-2 lg:h-auto lg:flex-1">
        {peer && peer.platform === "watchos" ? <PairView key={peer.id} partner={peer} control={control} handle={pair} order="first" onResize={() => engine?.fit()} /> : null}
        <div ref={wrap} className="screenwrap">
          <canvas ref={canvas} className={cn("screen", !control && "readonly")} tabIndex={control ? 0 : -1} width={390} height={844} />
          <div ref={dots} className="dots" />
          <div ref={overlay} className="overlay">Connecting…</div>
          <AxLayerSlot />
        </div>
        {peer && peer.platform !== "watchos" ? <PairView key={peer.id} partner={peer} control={control} handle={pair} order="last" onResize={() => engine?.fit()} /> : null}
        <div ref={tools} className="hidden flex-col items-center gap-0.5 self-center rounded-xl border bg-background/80 p-1 backdrop-blur sm:flex">{toolList}</div>
        <Tip text="Panels"><Button size="icon-sm" variant="outline" className="absolute right-2 bottom-2 lg:hidden" aria-label="Panels" onClick={() => side.current?.scrollIntoView({ behavior: "smooth" })}><PanelRightIcon /></Button></Tip>
      </div>
      <div className="flex shrink-0 gap-0.5 overflow-x-auto border-b px-2 py-1 sm:hidden">{toolList.filter((t: any) => !String(t?.key || "").startsWith("g"))}</div>
      <aside ref={side} className="w-full shrink-0 overflow-y-auto border-l bg-background lg:w-[22rem] xl:w-96">
        <SidePanels v={view} />
      </aside>
      <Dialog open={paste} onOpenChange={setPaste}>
        <DialogPopup className="sm:max-w-md">
          <DialogHeader><DialogTitle>Type into the device</DialogTitle></DialogHeader>
          <PasteForm onDone={(s) => { setPaste(false); engine?.typeText(s); engine?.screenCanvas().focus(); }} />
        </DialogPopup>
      </Dialog>
      {me.owner ? <DeviceDialogHost /> : null}
    </div>
  );
}

function PasteForm({ onDone }: { onDone: (s: string) => void }) {
  const [t, setT] = React.useState("");
  return (
    <form className="contents" onSubmit={(e) => { e.preventDefault(); onDone(t); }}>
      <DialogPanel><Tip text="US keyboard characters"><Textarea autoFocus rows={5} value={t} onChange={(e) => setT(e.target.value)} placeholder="Text to type" /></Tip></DialogPanel>
      <DialogFooter>
        <DialogClose render={<Button type="button" variant="ghost" />}>Cancel</DialogClose>
        <Button type="submit" disabled={!t}>Type it</Button>
      </DialogFooter>
    </form>
  );
}

/** Where the Accessibility Inspector draws over the screen (panels.tsx AxPanel portals into it) */
function AxLayerSlot() {
  return <div id="axlayer" className="axlayer" hidden />;
}

