// The device's screen in the page: its socket (/ws/<id>, share/server.rs session), the picture (H.264 through
// WebCodecs, else JPEG) drawn on a canvas, touches, multi-touch, the wheel, keys, paste, sound and the microphone,
// recording, and the two-screen phone in 3D (legacy/duo3d.js). Plain DOM and no React on the frame path: a frame goes
// from the socket to the decoder to the canvas without a render.
//
// Latency probes (tests/hub-latency): window.__x86simFrames counts drawn frames with their arrival times, and
// window.__x86simLat keeps the last frame's (arrived, drawn) times, so a script can time an input to the first frame
// that changed.
import { TOKEN } from "@/lib/api";
import "./legacy/duo3d.js";

declare global {
  interface Window { Duo3D?: any; __x86simBuild?: string; __x86simSound?: any; __x86simDuo?: any; __x86simLat?: { arrive: number; drawn: number; n: number }; __x86simEngine?: Engine }
}

export type Hello = { t: "hello"; name: string; platform: string; model?: string; os?: string; screen?: [number, number]; corner?: number; two_screens?: boolean; ipad?: boolean; poses?: { key: string; label: string; angle: number; orientation?: string }[]; hinge?: number; orientation?: string; pairable?: boolean; pt?: [number, number]; build?: string; [k: string]: any };
export type State = { t: "state"; running: boolean; hinge?: number; orientation?: string; [k: string]: any };

export type PairHandle = { el: HTMLElement; pt: () => [number, number] | null; extra: () => [number, number]; setCanvas: (w: number, h: number) => void };

export type EngineOpts = {
  id: string;
  control: boolean;
  canvas: HTMLCanvasElement;
  wrap: HTMLElement;
  dots: HTMLElement;
  overlay: HTMLElement;
  stage: HTMLElement;
  toolsWidth: () => number;
  pair: () => PairHandle | null;
  onHello: (h: Hello) => void;
  onState: (s: State) => void;
  onStats: (s: string) => void;
  onAudio: (sound: boolean, mic: boolean) => void;
  onRec: (on: boolean) => void;
  toast: (m: string) => void;
};

// HID key codes (physical keys, US layout on the phone)
const CODES: Record<string, number> = { Enter: 0x28, Escape: 0x29, Backspace: 0x2a, Tab: 0x2b, Space: 0x2c, Minus: 0x2d, Equal: 0x2e, BracketLeft: 0x2f, BracketRight: 0x30, Backslash: 0x31,
  Semicolon: 0x33, Quote: 0x34, Backquote: 0x35, Comma: 0x36, Period: 0x37, Slash: 0x38, CapsLock: 0x39, Insert: 0x49, Home: 0x4a, PageUp: 0x4b, Delete: 0x4c, End: 0x4d,
  PageDown: 0x4e, ArrowRight: 0x4f, ArrowLeft: 0x50, ArrowDown: 0x51, ArrowUp: 0x52, IntlBackslash: 0x64,
  F5: 0x3e, F6: 0x3f, F7: 0x40, F8: 0x41, F9: 0x42, F10: 0x43, F11: 0x44, F12: 0x45, NumpadDivide: 0x54, NumpadMultiply: 0x55, NumpadSubtract: 0x56, NumpadAdd: 0x57, NumpadDecimal: 0x63 };
export function hidUsage(code: string): number | undefined {
  let m;
  if ((m = code.match(/^Key([A-Z])$/))) return 4 + m[1].charCodeAt(0) - 65;
  if ((m = code.match(/^Digit([0-9])$/))) return m[1] === "0" ? 0x27 : 0x1e + Number(m[1]) - 1;
  if ((m = code.match(/^Numpad([0-9])$/))) return m[1] === "0" ? 0x27 : 0x1e + Number(m[1]) - 1;
  if (code === "NumpadEnter") return 0x28;
  return CODES[code];
}
const MODS: Record<string, number> = { ShiftLeft: 0xe1, ShiftRight: 0xe5, ControlLeft: 0xe3, ControlRight: 0xe7, AltLeft: 0xe2, AltRight: 0xe6, MetaLeft: 0xe3, MetaRight: 0xe7, OSLeft: 0xe3, OSRight: 0xe7 };
const FKEYS: Record<string, string> = { F1: "home", F2: "lock", F3: "volup", F4: "voldown" };
const FKEYS_TV: Record<string, string> = { F1: "tv", F2: "playpause", F3: "volup", F4: "voldown" };

/** A WheelEvent as the server's "wheel" takes it (m 0 pixels, 1 a mouse wheel's notches, 2 pages) */
export function wheelOf(e: WheelEvent) {
  const wx = (e as any).wheelDeltaX || 0, wy = (e as any).wheelDeltaY || 0;
  if (e.deltaMode === 0 && (wx || wy) && wx % 120 === 0 && wy % 120 === 0) return { m: 1, dx: -wx / 120, dy: -wy / 120 };
  if (e.deltaMode === 1) return { m: 1, dx: e.deltaX / 3, dy: e.deltaY / 3 };
  return { m: e.deltaMode, dx: e.deltaX, dy: e.deltaY };
}
// the side a device type's corner radius is a fraction of: the upright width (a TV's and a Vision Pro's is the long side)
const cornerSide = (platform: string | undefined, w: number, h: number) => (platform === "tvos" || platform === "xros" ? Math.max(w, h) : Math.min(w, h));

function prefsGet(): any { try { return JSON.parse(localStorage.getItem("x86sim_prefs") || "{}"); } catch { return {}; } }

export class Engine {
  o: EngineOpts;
  info: Hello | null = null;
  phoneInfo: any = null;
  lastState: State | null = null;
  ws: WebSocket | null = null;
  alive = true;
  retry = 0;
  ctx2d: CanvasRenderingContext2D;
  canH264 = "VideoDecoder" in window && window.isSecureContext;
  codec: "h264" | "jpeg";
  quality: number;
  fps: number;
  volume: number;
  duoOK: boolean;
  duo: any = null;
  duoLoading = false;
  hingeSyncs = new Set<(deg: number, o?: string) => void>();
  connW = 0;
  fw = 0;
  fh = 0;
  pointerMode = false;
  // stats
  frames = 0; bytes = 0; lat: number[] = []; curFps = 0; lastStats = performance.now();
  // video
  dec: VideoDecoder | null = null; decCodec = ""; needKey = true; jpegBusy = false; pendingJpeg: Uint8Array | null = null;
  // sound
  canOpus = "AudioDecoder" in window && window.isSecureContext;
  canMic = !!(navigator.mediaDevices && navigator.mediaDevices.getUserMedia) && window.isSecureContext && "AudioWorkletNode" in window;
  actx: AudioContext | null = null; gain: GainNode | null = null; adec: AudioDecoder | null = null; aCodec = ""; nextT = 0; soundOn = false;
  aLat: number[] = []; aLost = 0; aUnder = 0; aMin = 1; aN = 0;
  mic: { stream: MediaStream; ctx: AudioContext; node: AudioWorkletNode } | null = null;
  // recording
  rec: MediaRecorder | null = null; chunks: Blob[] = [];
  // input
  held = new Set<number>();
  pts = new Map<number, [number, number]>();
  mode: string | null = null; anchor: [number, number] | null = null; cur: [number, number] | null = null;
  fingerWait = 0; fingerStart: [number, number] | null = null; xrLast = 0;
  timers: number[] = [];
  ro: ResizeObserver;
  lastW = 0;
  drawnN = 0;

  constructor(o: EngineOpts) {
    this.o = o;
    const p = prefsGet();
    this.codec = p.codec === "jpeg" || !this.canH264 ? "jpeg" : "h264";
    this.quality = p.quality ?? 1;
    this.fps = p.fps ?? 30;
    this.volume = p.volume ?? 0.8;
    this.duoOK = !!(window.Duo3D && window.Duo3D.supported());
    // desynchronized: frames reach the screen without waiting for the compositor (?nodesync for screenshot tools, which
    // don't see such a canvas)
    this.ctx2d = o.canvas.getContext("2d", { alpha: false, desynchronized: !new URLSearchParams(location.search).has("nodesync") })!;
    this.ro = new ResizeObserver(() => this.fit());
    this.ro.observe(o.stage);
    this.bindInput(o.canvas);
    document.addEventListener("paste", this.onPaste);
    this.timers.push(window.setInterval(() => this.stats(), 1000));
    // a bigger window asks for a sharper stream (reconnect when the wanted width changes by a third)
    this.timers.push(window.setInterval(() => {
      const w = this.wantWidth();
      if ((this.lastW && Math.abs(w - this.lastW) / this.lastW > 0.33) || (this.connW && Math.abs(w - this.connW) / this.connW > 0.33)) this.connect();
      this.lastW = w;
    }, 2000));
    window.__x86simEngine = this;
    this.connect();
  }

  setPhone(p: any) {
    const first = !this.phoneInfo;
    this.phoneInfo = p;
    if (first) { this.lastW = this.wantWidth(); }
    this.fit();
  }

  save() { try { localStorage.setItem("x86sim_prefs", JSON.stringify({ codec: this.codec, quality: this.quality, fps: this.fps, volume: this.volume })); } catch {} }
  setQuality(q: number) { this.quality = q; this.save(); this.connect(); }
  setCodec(c: "h264" | "jpeg") { this.codec = c; this.save(); this.connect(); }
  setFps(f: number) { this.fps = f; this.save(); this.connect(); }
  setVolume(v: number) { this.volume = v; if (this.gain) this.gain.gain.value = v; this.save(); }

  send(o: object) { if (this.ws && this.ws.readyState === 1) this.ws.send(JSON.stringify(o)); }

  // ---- sizing: the canvas keeps the stream's aspect inside the stage
  fit() {
    const { stage, canvas, wrap } = this.o;
    const tw = this.o.toolsWidth();
    const pv = this.o.pair();
    if (this.duo) {
      wrap.style.removeProperty("--sr");
      const r = stage.getBoundingClientRect(), cs = getComputedStyle(stage);
      const px = (k: string) => parseFloat((cs as any)[k]) || 0;
      return this.duo.resize(r.width - px("paddingLeft") - px("paddingRight") - (tw ? tw + 14 : 0) - 2, r.height - px("paddingTop") - px("paddingBottom") - 2);
    }
    const info = { ...this.phoneInfo, ...this.info };
    const scr = info?.screen;
    const w = this.fw || (scr && scr[0]), hh = this.fh || (scr && scr[1]);
    if (!w) return;
    const r = stage.getBoundingClientRect(), m = innerWidth <= 760 ? 28 : 64;
    const pw = pv && pv.el.offsetWidth ? pv.el.offsetWidth + 14 : 0;
    let s = Math.min((r.width - m - (tw ? tw + 14 : 0) - pw) / w, (r.height - m) / hh);
    // a pair at one scale (points of the device per CSS pixel): the watch watch-sized beside its iPhone
    if (pv && Array.isArray(info?.pt) && Array.isArray(pv.pt())) {
      let me = info.pt as [number, number];
      if ((w > hh) !== (me[0] > me[1])) me = [me[1], me[0]];
      const ot = pv.pt()!, extra = pv.extra();
      const rw = r.width - m - (tw ? tw + 14 : 0) - 14 - extra[0];
      const k = Math.max(0.05, Math.min(rw / (me[0] + ot[0]), (r.height - m) / me[1], (r.height - m - extra[1]) / ot[1]));
      pv.setCanvas(ot[0] * k, ot[1] * k);
      s = (k * me[0]) / w;
    }
    const cw = Math.max(50, Math.floor(w * s)), ch = Math.max(50, Math.floor(hh * s));
    canvas.style.width = cw + "px";
    canvas.style.height = ch + "px";
    if (typeof info?.corner === "number") wrap.style.setProperty("--sr", Math.max(2, info.corner * cornerSide(info.platform, cw, ch)) + "px");
    else wrap.style.removeProperty("--sr");
  }
  setSize(w: number, hh: number) {
    const c = this.o.canvas;
    if (c.width !== w || c.height !== hh) { c.width = w; c.height = hh; }
    if (w !== this.fw || hh !== this.fh) { this.fw = w; this.fh = hh; this.fit(); }
  }
  wantWidth(): number {
    const r = this.o.stage.getBoundingClientRect();
    const info = { ...this.phoneInfo, ...this.info };
    const scr = info?.screen || [1206, 2622];
    const aspect = this.fw && this.fh ? this.fw / this.fh : scr[0] / scr[1];
    const pv = this.o.pair();
    const pw = pv && pv.el.offsetWidth ? pv.el.offsetWidth + 14 : 0;
    const css = Math.min(r.width - 24 - pw, (r.height - 24) * aspect) * (window.devicePixelRatio || 1);
    const cap = [540, 900, 1400][this.quality] ?? 900;
    if (this.duo) return Math.max(240, Math.min(cap, Math.round((r.width * (window.devicePixelRatio || 1)) / 16) * 16));
    return Math.max(240, Math.min(cap, Math.round(css / 16) * 16));
  }

  // ---- stats
  stats() {
    const now = performance.now(), dt = (now - this.lastStats) / 1000;
    this.lastStats = now;
    const l = this.lat.length ? this.lat.reduce((a, b) => a + b, 0) / this.lat.length : null;
    this.curFps = Math.round(this.frames / dt);
    let line = !this.fw ? "" : `${this.codec.toUpperCase()} ${this.fw}×${this.fh}\n${(this.frames / dt).toFixed(0)} fps · ${((this.bytes * 8) / dt / 1e6).toFixed(2)} Mbit/s` + (l !== null && l >= 0 && l < 5000 ? `\nframe age ${l.toFixed(0)} ms` : "");
    if (this.soundOn && this.actx && this.aLat.length) {
      const net = this.aLat.reduce((a, b) => a + b, 0) / this.aLat.length;
      const q = Math.max(0, this.nextT - this.actx.currentTime) * 1000, out = (((this.actx as any).outputLatency || 0) + (this.actx.baseLatency || 0)) * 1000;
      line += `\nsound ${this.aCodec} ${(net + q + out).toFixed(0)} ms (net ${net.toFixed(0)}, queue ${q.toFixed(0)}, out ${out.toFixed(0)})` + (this.aLost || this.aUnder ? ` · ${this.aLost} dropped, ${this.aUnder} gaps` : "");
      window.__x86simSound = { net, queue: q, out, codec: this.aCodec, lost: this.aLost, gaps: this.aUnder };
    }
    this.o.onStats(line);
    this.frames = 0; this.bytes = 0; this.lat = []; this.aLat = [];
  }

  // ---- video
  codecOf(b: Uint8Array) {
    for (let i = 0; i + 7 < b.length; i++) {
      if (b[i] === 0 && b[i + 1] === 0 && b[i + 2] === 1 && (b[i + 3] & 0x1f) === 7) {
        const x = (v: number) => v.toString(16).padStart(2, "0");
        return "avc1." + x(b[i + 4]) + x(b[i + 5]) + x(b[i + 6]);
      }
    }
    return null;
  }
  draw(src: CanvasImageSource, w: number, hh: number, arrive: number) {
    this.setSize(w, hh);
    this.ctx2d.drawImage(src, 0, 0, w, hh);
    this.frames++;
    this.o.overlay.hidden = true;
    window.__x86simLat = { arrive, drawn: performance.now(), n: ++this.drawnN };
  }
  newDecoder() {
    if (this.dec && this.dec.state !== "closed") try { this.dec.close(); } catch {}
    const arrivals = new Map<number, number>();
    (this as any).arrivals = arrivals;
    this.dec = new VideoDecoder({
      output: (f) => { const a = arrivals.get(f.timestamp) ?? performance.now(); arrivals.delete(f.timestamp); this.draw(f, f.displayWidth, f.displayHeight, a); f.close(); },
      error: (e) => { console.warn("decoder", e); this.needKey = true; this.decCodec = ""; this.send({ t: "key-frame" }); },
    });
    this.decCodec = "";
  }
  async onH264(key: boolean, w: number, hh: number, t: number, data: Uint8Array, arrive: number) {
    if (this.needKey && !key) return;
    if (key) {
      const c = this.codecOf(data);
      if (c && (c !== this.decCodec || !this.dec || this.dec.state === "closed")) {
        if (!this.dec || this.dec.state === "closed") this.newDecoder();
        const cfg = { codec: c, optimizeForLatency: true, codedWidth: w, codedHeight: hh };
        const sup = await VideoDecoder.isConfigSupported(cfg).catch(() => ({ supported: false }));
        if (!sup.supported) { this.o.toast("This browser can't decode H.264: using JPEG"); this.codec = "jpeg"; return this.connect(); }
        this.dec!.configure(cfg);
        this.decCodec = c;
      }
      this.needKey = false;
    }
    if (!this.dec || this.dec.state !== "configured") { this.needKey = true; return; }
    if (this.dec.decodeQueueSize > 4 && !key) { this.needKey = true; this.send({ t: "key-frame" }); return; }
    (this as any).arrivals?.set(t, arrive);
    this.dec.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: t, data }));
  }
  onJpeg(data: Uint8Array, arrive: number) {
    if (this.jpegBusy) { this.pendingJpeg = data; return; }
    this.jpegBusy = true;
    createImageBitmap(new Blob([data as BlobPart], { type: "image/jpeg" })).then((bm) => { this.draw(bm, bm.width, bm.height, arrive); bm.close(); })
      .catch(() => {}).finally(() => { this.jpegBusy = false; if (this.pendingJpeg) { const d = this.pendingJpeg; this.pendingJpeg = null; this.onJpeg(d, performance.now()); } });
  }

  // ---- sound: the phone's mix as Opus (WebCodecs) or 16-bit PCM, 10 ms packets scheduled ~30 ms ahead; the
  // microphone as 16-bit mono 48 kHz frames back to the phone (control links, an explicit toggle, HTTPS or localhost)
  async soundStart() {
    let actx: AudioContext;
    try { actx = new AudioContext({ sampleRate: 48000, latencyHint: "interactive" }); } catch { actx = new AudioContext({ latencyHint: "interactive" }); }
    this.actx = actx;
    actx.resume();
    this.gain = actx.createGain();
    this.gain.gain.value = this.volume;
    this.gain.connect(actx.destination);
    this.aCodec = "pcm";
    if (this.canOpus) {
      const cfg = { codec: "opus", sampleRate: 48000, numberOfChannels: 2 };
      const sup = await AudioDecoder.isConfigSupported(cfg).catch(() => ({ supported: false }));
      if (sup.supported) {
        this.adec = new AudioDecoder({ output: (d) => { this.playAudioData(d); d.close(); }, error: (e) => { console.warn("audio", e); this.adec = null; if (this.soundOn) { this.soundStop(); this.soundStart(); } } });
        this.adec.configure(cfg);
        this.aCodec = "opus";
      }
    }
    this.soundOn = true; this.nextT = 0;
    this.send({ t: "audio", on: true, codec: this.aCodec });
    this.o.onAudio(this.soundOn, !!this.mic);
  }
  soundStop() {
    this.soundOn = false;
    this.send({ t: "audio", on: false });
    if (this.adec && this.adec.state !== "closed") try { this.adec.close(); } catch {}
    this.adec = null;
    if (this.actx) this.actx.close().catch(() => {});
    this.actx = null; this.gain = null;
    this.o.onAudio(this.soundOn, !!this.mic);
  }
  schedule(planes: Float32Array[], n: number) {
    const actx = this.actx;
    if (!actx || !this.gain) return;
    const now = actx.currentTime;
    if (this.nextT < now + 0.005) { if (this.nextT) this.aUnder++; this.nextT = now + 0.03; this.aMin = 1; this.aN = 0; }
    else if (this.nextT > now + 0.15) { this.aLost++; return; }
    this.aMin = Math.min(this.aMin, this.nextT - now);
    if (++this.aN >= 100) { const skip = this.aMin > 0.045; this.aMin = 1; this.aN = 0; if (skip) return; }
    const b = actx.createBuffer(2, n, 48000);
    b.copyToChannel(planes[0] as Float32Array<ArrayBuffer>, 0);
    b.copyToChannel((planes[1] || planes[0]) as Float32Array<ArrayBuffer>, 1);
    const src = actx.createBufferSource();
    src.buffer = b;
    src.connect(this.gain);
    src.start(this.nextT);
    this.nextT += n / 48000;
  }
  playAudioData(d: AudioData) {
    const n = d.numberOfFrames, planes: Float32Array[] = [];
    for (let c = 0; c < Math.min(2, d.numberOfChannels); c++) {
      const a = new Float32Array(n);
      d.copyTo(a, { planeIndex: c, format: "f32-planar" });
      planes.push(a);
    }
    this.schedule(planes, n);
  }
  onAudio(kind: number, restart: boolean, t: number, data: Uint8Array) {
    if (!this.soundOn || !this.actx) return;
    this.aLat.push(Date.now() - t / 1000);
    if (restart) this.nextT = 0;
    if (kind === 3 && this.adec && this.adec.state === "configured") {
      this.adec.decode(new EncodedAudioChunk({ type: "key", timestamp: t, data }));
    } else if (kind === 4) {
      const n = data.byteLength / 4, dv = new DataView(data.buffer, data.byteOffset, data.byteLength);
      const l = new Float32Array(n), r = new Float32Array(n);
      for (let i = 0; i < n; i++) { l[i] = dv.getInt16(i * 4, true) / 32768; r[i] = dv.getInt16(i * 4 + 2, true) / 32768; }
      this.schedule([l, r], n);
    }
  }
  async micStart() {
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
      const ctx = new AudioContext({ latencyHint: "interactive" });
      await ctx.audioWorklet.addModule("mic.js");
      const node = new AudioWorkletNode(ctx, "x86sim-mic", { numberOfInputs: 1, numberOfOutputs: 0, channelCount: 1, channelCountMode: "explicit" });
      node.port.onmessage = (e) => {
        if (!this.ws || this.ws.readyState !== 1) return;
        const f = e.data as Float32Array, b = new ArrayBuffer(1 + f.length * 2), dv = new DataView(b);
        dv.setUint8(0, 5);
        for (let i = 0; i < f.length; i++) dv.setInt16(1 + i * 2, Math.max(-32768, Math.min(32767, Math.round(f[i] * 32767))), true);
        this.ws.send(b);
      };
      ctx.createMediaStreamSource(stream).connect(node);
      this.mic = { stream, ctx, node };
    } catch (e: any) { this.o.toast("Microphone: " + (e.message || e.name)); this.mic = null; }
    this.o.onAudio(this.soundOn, !!this.mic);
  }
  micStop() {
    if (this.mic) { this.mic.stream.getTracks().forEach((t) => t.stop()); this.mic.ctx.close().catch(() => {}); this.mic = null; }
    this.send({ t: "mic", on: false });
    this.o.onAudio(this.soundOn, !!this.mic);
  }

  // ---- the socket
  connect() {
    if (this.ws) { this.ws.onclose = null; this.ws.close(); }
    if (!this.alive) return;
    this.needKey = true;
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    const w = (this.connW = this.wantWidth());
    if (this.duo) this.duo.reset();
    const u = `${proto}//${location.host}/ws/${encodeURIComponent(this.o.id)}?codec=${this.codec}&w=${w}&q=${this.quality}&fps=${this.fps}` + (this.duoOK ? `&duo=1&w2=${Math.round((w * 0.6) / 16) * 16}` : "") + (TOKEN ? "&t=" + encodeURIComponent(TOKEN) : "");
    const ws = (this.ws = new WebSocket(u));
    ws.binaryType = "arraybuffer";
    ws.onopen = () => { this.retry = 0; if (this.soundOn) { this.nextT = 0; this.send({ t: "audio", on: true, codec: this.aCodec }); } };
    ws.onmessage = (ev) => {
      const arrive = performance.now();
      if (typeof ev.data === "string") return this.onText(JSON.parse(ev.data));
      const buf = ev.data as ArrayBuffer;
      const dv = new DataView(buf);
      const kind = dv.getUint8(0), key = dv.getUint8(1) === 1, fw = dv.getUint16(2, true), fh = dv.getUint16(4, true);
      const t = Number(dv.getBigUint64(6, true));
      const data = new Uint8Array(buf, 14);
      this.bytes += buf.byteLength;
      if (kind === 3 || kind === 4) return this.onAudio(kind, key, t, data);
      this.lat.push(Date.now() - t / 1000);
      if (this.duo && (kind & 15) <= 2) return this.duo.packet(kind, key, fw, fh, t, data);
      if (kind === 1) this.onH264(key, fw, fh, t, data, arrive);
      else if (kind === 2) this.onJpeg(data, arrive);
    };
    ws.onclose = () => {
      if (!this.alive) return;
      this.o.overlay.hidden = false;
      this.o.overlay.textContent = "Reconnecting…";
      setTimeout(() => this.connect(), Math.min(5000, 500 * 2 ** this.retry++));
    };
  }
  onText(m: any) {
    if (m.t === "hello") {
      // a server restarted on another build: this tab still runs the old scripts, so load the new ones
      if (m.build && window.__x86simBuild && m.build !== window.__x86simBuild) { location.reload(); return; }
      if (m.build) window.__x86simBuild = m.build;
      this.info = { ...this.info, ...m };
      this.o.wrap.classList.toggle("watch", m.platform === "watchos");
      this.o.wrap.classList.toggle("tv", m.platform === "tvos" || m.platform === "xros");
      if (m.two_screens && this.duoOK && !this.duo) this.startDuo();
      this.o.onHello(this.info!);
      this.fit();
    } else if (m.t === "state") {
      this.lastState = m;
      if (this.duo) this.duo.state(m);
      if (m.hinge != null) for (const f of this.hingeSyncs) f(Number(m.hinge), m.orientation);
      if (!m.running) { this.o.overlay.hidden = false; this.o.overlay.textContent = "Off"; }
      this.o.onState(m);
    } else if (m.t === "expired") {
      this.alive = false;
      this.o.overlay.hidden = false;
      this.o.overlay.textContent = "This link has expired.";
    } else if (m.t === "error") this.o.toast(m.error);
  }

  // ---- the 3D phone (duo3d.js) in place of the flat canvas
  startDuo() {
    if (this.duoLoading) return;
    this.duoLoading = true;
    window.Duo3D.load().then((model: any) => {
      this.duoLoading = false;
      if (this.duo || !this.alive) return;
      if (!model) { this.duoOK = false; this.connect(); return; }
      this.duo = window.Duo3D.create({
        model, control: this.o.control, send: (x: object) => this.send(x),
        onFrame: (w: number, hh: number, s: string) => { this.frames++; this.o.overlay.hidden = true; if (s === "inner" || !this.fw) { this.fw = w; this.fh = hh; } window.__x86simLat = { arrive: performance.now(), drawn: performance.now(), n: ++this.drawnN }; },
        onNoH264: () => { this.o.toast("This browser can't decode H.264: using JPEG"); this.codec = "jpeg"; this.connect(); },
        onLost: () => { this.duo.close(); this.duo = null; this.o.canvas.hidden = false; this.connect(); },
      });
      if (!this.duo) return;
      this.o.canvas.hidden = true;
      this.o.wrap.prepend(this.duo.el);
      this.duo.state({ ...this.info, ...this.lastState });
      this.bindKeys(this.duo.canvas);
      window.__x86simDuo = this.duo.debug;
      this.fit();
    });
  }
  hinge(deg: number) { this.send({ t: "hinge", deg, ms: 40 }); if (this.duo) this.duo.command(deg); }
  pose(p: { key: string; angle: number; orientation?: string }) { this.send({ t: "hinge", pose: p.key }); if (this.duo && p.angle != null) this.duo.pose(p.angle, p.orientation); }
  resetView() { this.duo?.resetView?.(); }
  screenCanvas(): HTMLCanvasElement { return this.duo ? this.duo.canvas : this.o.canvas; }

  // ---- recording (the canvas as the browser shows it)
  toggleRec() {
    if (this.rec) { this.rec.stop(); return; }
    const types = ["video/mp4;codecs=avc1", "video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm"];
    const type = types.find((t) => window.MediaRecorder && MediaRecorder.isTypeSupported(t));
    if (!type) return this.o.toast("This browser can't record");
    const stream = this.screenCanvas().captureStream(30);
    const rec = (this.rec = new MediaRecorder(stream, { mimeType: type, videoBitsPerSecond: 8e6 }));
    this.chunks = [];
    rec.ondataavailable = (e) => e.data.size && this.chunks.push(e.data);
    rec.onstop = () => {
      const blob = new Blob(this.chunks, { type: type.split(";")[0] });
      const a = document.createElement("a");
      a.href = URL.createObjectURL(blob);
      a.download = `${this.info?.name || "device"}-${new Date().toISOString().replace(/[:.]/g, "-")}.${type.includes("mp4") ? "mp4" : "webm"}`;
      document.body.append(a); a.click(); a.remove();
      setTimeout(() => URL.revokeObjectURL(a.href), 10000);
      this.rec = null;
      this.o.onRec(false);
    };
    rec.start(1000);
    this.o.onRec(true);
  }

  typeText(s: string) { if (s) { this.releaseMods(); this.send({ t: "text", s }); } }
  setPointer(on: boolean) { this.pointerMode = on; if (!on) this.send({ t: "pointer", a: "remove" }); }

  // ---- touches
  norm(e: { clientX: number; clientY: number }): [number, number] {
    const r = this.o.canvas.getBoundingClientRect();
    return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))];
  }
  isTv() { return this.info?.platform === "tvos"; }
  isXr() { return this.info?.platform === "xros" || this.pointerMode; }
  showDots(list: [number, number][]) {
    this.o.dots.replaceChildren(...list.map(([x, y]) => { const i = document.createElement("i"); i.style.left = x * 100 + "%"; i.style.top = y * 100 + "%"; return i; }));
  }
  synth(): [number, number, number, number] {
    const [x, y] = this.cur!, a = this.anchor!;
    if (this.mode === "pinch") { const dx = x - a[0] + 0.06, dy = y - a[1]; return [a[0] + dx, a[1] + dy, a[0] - dx, a[1] - dy]; }
    return [x - 0.05, y, x + 0.05, y];
  }
  two(p: string) { const [x1, y1, x2, y2] = this.synth(); this.send({ t: "touch2", p, x1, y1, x2, y2 }); this.showDots(p === "up" ? [] : [[x1, y1], [x2, y2]]); }
  realTwo(p: string) { const [[x1, y1], [x2, y2]] = [...this.pts.values()]; this.send({ t: "touch2", p, x1, y1, x2, y2 }); }
  firstFinger = () => {
    if (this.mode !== "wait" || this.pts.size !== 1) return;
    const [p] = this.pts.values(), [x, y] = this.fingerStart!;
    this.mode = "one"; this.send({ t: "touch", p: "down", x, y });
    if (p[0] !== x || p[1] !== y) this.send({ t: "touch", p: "move", x: p[0], y: p[1] });
  };
  bindInput(canvas: HTMLCanvasElement) {
    const control = this.o.control;
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("pointerdown", (e) => {
      if (!control) return;
      canvas.focus({ preventScroll: true });
      e.preventDefault();
      canvas.setPointerCapture(e.pointerId);
      const p = this.norm(e);
      if (this.isTv()) { if (!this.mode) { this.mode = "tv"; this.send({ t: "key", u: 0x28, d: true }); } return; }
      if (this.isXr()) { if (e.button === 0 && !this.mode) { this.mode = "xr"; this.send({ t: "pointer", a: "at", x: p[0], y: p[1] }); this.send({ t: "pointer", a: "down" }); } return; }
      if (e.pointerType === "touch" || e.pointerType === "pen") {
        this.pts.set(e.pointerId, p);
        if (this.pts.size === 1) { this.mode = "wait"; this.fingerStart = p; this.fingerWait = window.setTimeout(this.firstFinger, 60); }
        else if (this.pts.size === 2 && this.mode === "wait") { clearTimeout(this.fingerWait); this.mode = "two"; this.realTwo("down"); }
        else if (this.pts.size === 2 && this.mode === "one") { const f = [...this.pts.values()][0]; this.send({ t: "touch", p: "up", x: f[0], y: f[1] }); this.mode = "two"; this.realTwo("down"); }
        return;
      }
      if (e.button !== 0) return;
      this.anchor = p; this.cur = p;
      if (e.altKey) { this.mode = "pinch"; this.two("down"); }
      else if (e.shiftKey) { this.mode = "pan"; this.two("down"); }
      else { this.mode = "one"; this.send({ t: "touch", p: "down", x: p[0], y: p[1] }); }
    });
    canvas.addEventListener("pointermove", (e) => {
      if (control && this.isXr()) {
        const now = performance.now();
        if (now - this.xrLast < 16) return;
        this.xrLast = now;
        const p = this.norm(e);
        this.send({ t: "pointer", a: "at", x: p[0], y: p[1] });
        return;
      }
      if (!control || !this.mode || this.mode === "tv") return;
      const p = this.norm(e);
      if (e.pointerType === "touch" || e.pointerType === "pen") {
        if (!this.pts.has(e.pointerId)) return;
        this.pts.set(e.pointerId, p);
        if (this.mode === "wait") return;
        if (this.mode === "one") this.send({ t: "touch", p: "move", x: p[0], y: p[1] });
        else if (this.mode === "two" && this.pts.size === 2) this.realTwo("move");
        return;
      }
      if (!(e.buttons & 1)) return;
      this.cur = p;
      if (this.mode === "one") this.send({ t: "touch", p: "move", x: p[0], y: p[1] });
      else this.two("move");
    });
    const up = (e: PointerEvent) => {
      if (!control || !this.mode) return;
      if (this.mode === "tv") { this.mode = null; this.send({ t: "key", u: 0x28, d: false }); return; }
      if (this.mode === "xr") { this.mode = null; const p = this.norm(e); this.send({ t: "pointer", a: "at", x: p[0], y: p[1] }); this.send({ t: "pointer", a: "up" }); return; }
      const p = this.norm(e);
      if (e.pointerType === "touch" || e.pointerType === "pen") {
        if (!this.pts.has(e.pointerId)) return;
        this.pts.set(e.pointerId, p);
        if (this.mode === "wait") { clearTimeout(this.fingerWait); this.mode = "one"; this.send({ t: "touch", p: "down", x: this.fingerStart![0], y: this.fingerStart![1] }); }
        if (this.mode === "one") this.send({ t: "touch", p: "up", x: p[0], y: p[1] });
        else if (this.mode === "two" && this.pts.size === 2) this.realTwo("up");
        this.pts.delete(e.pointerId);
        if (this.pts.size === 0) this.mode = null;
        else if (this.mode === "one") this.mode = null;
        else this.mode = "lifted";
        return;
      }
      this.cur = p;
      if (this.mode === "one") this.send({ t: "touch", p: "up", x: p[0], y: p[1] });
      else this.two("up");
      this.mode = null;
    };
    canvas.addEventListener("pointerup", up);
    canvas.addEventListener("pointercancel", up);
    // the wheel as the browser gives it: host/indigohid makes it a finger dragging the content, the Digital Crown, the
    // remote's arrows or the pointer's scroll
    canvas.addEventListener("wheel", (e) => {
      if (!control) return;
      e.preventDefault();
      if (this.mode && this.mode !== "tv" && this.mode !== "xr") return;
      const r = canvas.getBoundingClientRect(), [x, y] = this.norm(e);
      this.send({ t: "wheel", ...wheelOf(e), x, y, w: r.width, h: r.height });
    }, { passive: false });
    this.bindKeys(canvas);
  }

  // ---- keys: physical keys while the screen has focus; Ctrl / Cmd become the phone's Command key. In the app window
  // (x86sim open) the browser keeps no shortcut of its own, so Ctrl+W, Ctrl+T, F11 and the like reach the device too;
  // Keyboard Lock asks for the rest where the browser allows it (fullscreen).
  syncMods(e: KeyboardEvent) {
    const want = new Set<number>();
    if (e.ctrlKey || e.metaKey) want.add(0xe3);
    if (e.shiftKey) want.add(0xe1);
    if (e.altKey) want.add(0xe2);
    for (const u of [0xe3, 0xe1, 0xe2]) {
      if (want.has(u) && !this.held.has(u)) { this.held.add(u); this.send({ t: "key", u, d: true }); }
      if (!want.has(u) && this.held.has(u)) { this.held.delete(u); this.send({ t: "key", u, d: false }); }
    }
  }
  releaseMods() { for (const u of [0xe3, 0xe1, 0xe2]) if (this.held.has(u)) { this.held.delete(u); this.send({ t: "key", u, d: false }); } }
  releaseAll = () => { for (const u of this.held) this.send({ t: "key", u, d: false }); this.held.clear(); };
  onKeyDown = (e: KeyboardEvent) => {
    if (!this.o.control) return;
    if ((e.ctrlKey || e.metaKey) && e.code === "KeyV" && !e.shiftKey) return; // the paste event types the clipboard
    const fk = (this.isTv() ? FKEYS_TV : FKEYS)[e.code];
    if (fk) { e.preventDefault(); if (!e.repeat) this.send({ t: "button", n: fk, d: true }); return; }
    if (MODS[e.code]) { e.preventDefault(); return; } // modifiers go with the next key (syncMods)
    const u = hidUsage(e.code);
    if (u === undefined) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return; // the phone repeats a held key itself
    this.syncMods(e);
    this.held.add(u);
    this.send({ t: "key", u, d: true });
  };
  onKeyUp = (e: KeyboardEvent) => {
    if (!this.o.control) return;
    const fk = (this.isTv() ? FKEYS_TV : FKEYS)[e.code];
    if (fk) { this.send({ t: "button", n: fk, d: false }); return; }
    const u = hidUsage(e.code);
    if (u !== undefined && this.held.has(u)) { this.held.delete(u); this.send({ t: "key", u, d: false }); }
    if (MODS[e.code]) this.syncMods(e);
  };
  bindKeys(el: HTMLElement) {
    el.addEventListener("keydown", this.onKeyDown);
    el.addEventListener("keyup", this.onKeyUp);
    el.addEventListener("blur", this.releaseAll);
    // Keyboard Lock: the system's shortcuts to the page while the screen has focus (Chromium, where allowed)
    el.addEventListener("focus", () => { (navigator as any).keyboard?.lock?.().catch?.(() => {}); });
    el.addEventListener("blur", () => { (navigator as any).keyboard?.unlock?.(); });
  }
  onPaste = (e: ClipboardEvent) => {
    if (!this.o.control) return;
    const a = document.activeElement;
    if (a !== this.o.canvas && !(this.duo && a === this.duo.canvas)) return;
    e.preventDefault();
    this.typeText(e.clipboardData?.getData("text") || "");
  };

  close() {
    this.alive = false;
    if (this.pointerMode) this.send({ t: "pointer", a: "remove" });
    this.releaseAll();
    if (this.mic) this.micStop();
    if (this.soundOn) this.soundStop();
    if (this.rec) this.rec.stop();
    if (this.ws) { this.ws.onclose = null; this.ws.close(); }
    if (this.dec && this.dec.state !== "closed") try { this.dec.close(); } catch {}
    if (this.duo) { this.duo.close(); this.duo.el.remove(); }
    this.timers.forEach(clearInterval);
    this.ro.disconnect();
    document.removeEventListener("paste", this.onPaste);
    if (window.__x86simEngine === this) delete window.__x86simEngine;
  }
}
