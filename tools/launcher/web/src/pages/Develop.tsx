// Develop: the toolchain that builds apps on Linux (core dev.rs: Swift, xtool, the iOS SDK from Xcode's .xip, Swift
// Build, CocoaPods, device tools) with Install / Update / Repair / Verify, Download Xcode (Apple Account), and the
// setup job's progress and log.
import * as React from "react";
import { AppleIcon, CheckCircleIcon, CodeIcon, CopyIcon, DownloadIcon, HammerIcon, LogInIcon, PackageIcon, SmartphoneIcon, TerminalIcon, WrenchIcon, HourglassIcon } from "lucide-react";
import { api } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast, copy } from "@/lib/toast";
import { usePoll } from "@/hooks/use-poll";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Checkbox } from "@/components/ui/checkbox";
import { Bar, Busy, Empty, Page, PageHeader, Row, Section, StateBadge, Tip } from "@/components/kit";

type Piece = { id: string; title: string; state: string; detail: string; fix: string };
type Job = { kind: string; running: boolean; rc: number | null; step: string; last: string; progress: number };
type View = {
  fork: string; pieces: Piece[]; ready_sim: boolean; job: Job | null; log?: string;
  signed_in: boolean; xcode_major: number; swift_version: string; xip: string; sign_in_expired: boolean; tools: string[];
};

const ICONS: Record<string, React.ReactNode> = { fork: <PackageIcon />, packages: <TerminalIcon />, swift: <CodeIcon />, xtool: <HammerIcon />, sdk: <AppleIcon />, cocoapods: <PackageIcon />, swiftbuild: <HammerIcon /> };

/** A toolchain piece's status line, terse: the detail up to its first explanation, a size kept ("Not installed · 70 MB") */
function terse(d: string): string {
  d = d.trim();
  const mi = d.indexOf("missing ");
  let head: string;
  if (mi >= 0 && d.slice(0, mi).includes(": ")) head = d.slice(mi);
  else {
    const cuts = [" (", "; ", ": "].map((s) => d.indexOf(s)).filter((i) => i >= 0);
    head = d.slice(0, cuts.length ? Math.min(...cuts) : d.length).trim();
  }
  const ai = d.indexOf("about ");
  if (ai >= 0) {
    const size = d.slice(ai + 6).split(/[,);]/)[0].trim();
    if ((size.endsWith(" MB") || size.endsWith(" GB")) && !head.includes(size)) head = `${head} · ${size}`;
  }
  const word = head.split(" ")[0];
  return ["not", "missing", "installed", "built", "only", "no", "commit"].includes(word) ? head[0].toUpperCase() + head.slice(1) : head;
}

const STATE: Record<string, [string, "success" | "warning" | "error"]> = { ok: ["Ready", "success"], warn: ["Optional", "warning"], stale: ["Update", "warning"] };

export default function Develop() {
  const { go } = useHub();
  const [showLog, setShowLog] = React.useState(false);
  const { data: v, reload } = usePoll<View>(`/api/hub/develop${showLog ? "?log=1" : ""}`, 1500);
  const [xip, setXip] = React.useState<string | null>(null);
  const [keepXip, setKeepXip] = React.useState(true);
  const logRef = React.useRef<HTMLPreElement>(null);
  React.useEffect(() => { const el = logRef.current; if (el) el.scrollTop = el.scrollHeight; }, [v?.log]);
  const start = async (kind: string, extra: object = {}) => {
    try { await api("/api/hub/develop/start", { kind, ...extra }); setShowLog(true); toast(`Setup started: ${kind}`); reload(); } catch (e: any) { toast(e.message, "error"); }
  };
  if (!v) return <Page><PageHeader title="Develop" /><Busy text="Checking the toolchain…" /></Page>;
  if (v.pieces.some((p) => p.id === "fork" && p.state !== "ok")) return <Page><PageHeader title="Develop" /><Section><Empty><Tip text={v.fork}><span>omarchy-apple-dev is missing</span></Tip></Empty></Section></Page>;
  const busy = !!v.job?.running;
  const j = v.job;
  const xipPath = xip ?? v.xip ?? "";
  const action = (p: Piece) => {
    if (busy) return null;
    const s = p.state;
    if (p.id === "swift" && (s === "missing" || s === "stale")) return <Tip text={`Swift ${v.swift_version} from swift.org · 1.1 GB`}><Button size="sm" onClick={() => start("swift")}><DownloadIcon />Install</Button></Tip>;
    if (p.id === "xtool" && s !== "ok") return <Tip text="xtool, rcodesign, ipsw, pymobiledevice3 · about 7 min"><Button size="sm" onClick={() => start("toolchain")}><DownloadIcon />{s === "missing" ? "Install" : "Update"}</Button></Tip>;
    if (p.id === "cocoapods" && s !== "ok") return <Tip text="Ruby and CocoaPods · 70 MB"><Button size="sm" onClick={() => start("cocoapods")}><DownloadIcon />{s === "stale" ? "Update" : "Install"}</Button></Tip>;
    if (p.id === "swiftbuild" && s !== "ok") return <Tip text="Swift Build for Xcode projects · 220 MB"><Button size="sm" onClick={() => start("swiftbuild")}><DownloadIcon />Install</Button></Tip>;
    if (s !== "ok" && v.tools.includes(p.id)) return <Button size="sm" onClick={() => start(p.id)}><DownloadIcon />Install</Button>;
    if (p.id === "device" && s !== "ok" && p.fix.includes("account login")) return <Tip text="Settings › Apple Account"><Button size="sm" variant="outline" onClick={() => go("#/settings")}><LogInIcon />Sign in</Button></Tip>;
    if (p.id === "packages" && s === "missing") return <Tip text={p.fix}><Button size="sm" variant="outline" onClick={() => copy(p.fix)}><CopyIcon />Copy command</Button></Tip>;
    return null;
  };
  return (
    <Page>
      <PageHeader title="Develop">
        <Button variant="outline" onClick={() => reload()}>Check again</Button>
      </PageHeader>
      <Section title="Toolchain" actions={
        <div className="flex flex-wrap items-center gap-2">
          <Tip text={v.signed_in ? `Xcode ${v.xcode_major} from Apple, then its SDK` : "Needs a sign-in: Settings › Apple Account"}>
            <Button size="xs" variant="ghost" disabled={busy || !v.signed_in} onClick={() => start("xcode", { keep_xip: keepXip })}><DownloadIcon />Download Xcode</Button>
          </Tip>
          <label className="flex items-center gap-1.5 text-xs text-muted-foreground"><Checkbox checked={keepXip} onCheckedChange={(c) => setKeepXip(!!c)} />keep the .xip</label>
          <Tip text="Build a new app end to end"><Button size="xs" variant="ghost" disabled={busy || !v.ready_sim} onClick={() => start("verify")}><CheckCircleIcon />Verify</Button></Tip>
          <Tip text="Re-register the SDK and its tools (after a Swift update)"><Button size="xs" variant="ghost" disabled={busy} onClick={() => start("repair")}><WrenchIcon />Repair</Button></Tip>
        </div>
      }>
        {v.pieces.filter((p) => p.id !== "fork").map((p) => {
          const line = terse(p.detail);
          const [t, tone] = STATE[p.state] || ["Needed", "error"];
          return (
            <Row key={p.id} icon={ICONS[p.id] || <SmartphoneIcon />} title={p.title} detail={line} tip={line === p.detail ? "" : p.detail}
              trailing={<><StateBadge tone={tone}>{t}</StateBadge>{action(p)}</>}
              below={p.id === "sdk" && p.state !== "ok" ? (
                <form className="flex flex-wrap items-center gap-2" onSubmit={(e) => { e.preventDefault(); start("sdk", { xip: xipPath.trim() }); }}>
                  <Input size="sm" className="min-w-0 flex-1" placeholder="/path/to/Xcode_27.xip" value={xipPath} onChange={(e) => setXip(e.target.value)} />
                  <Tip text="From Xcode's .xip on this machine · about 3 GB"><Button type="submit" size="sm" disabled={!xipPath.trim() || busy}>Build SDK</Button></Tip>
                </form>
              ) : null} />
          );
        })}
      </Section>
      {j ? (
        <Section>
          <Row icon={j.running ? <HourglassIcon /> : <TerminalIcon />}
            title={j.running ? `Installing: ${j.kind}` : j.rc === 0 ? `Finished: ${j.kind}` : `Stopped: ${j.kind} · exit ${j.rc ?? -1}`}
            detail={(() => { const last = j.last.replace(/^[= ]+|[= ]+$/g, ""); return !j.step || j.step === last ? last : `${j.step} · ${last}`; })()}
            trailing={<>
              {j.running ? <Button size="sm" variant="outline" onClick={async () => { try { await api("/api/hub/develop/cancel", {}); reload(); } catch (e: any) { toast(e.message, "error"); } }}>Cancel</Button> : null}
              {v.sign_in_expired ? <Tip text="Settings › Apple Account"><Button size="sm" onClick={() => go("#/settings")}><LogInIcon />Sign in again</Button></Tip> : null}
              <Button size="xs" variant="ghost" onClick={() => setShowLog(!showLog)}>{showLog ? "Hide log" : "Show log"}</Button>
            </>}
            below={<div className="flex flex-col gap-2">
              {j.running ? <Bar value={Math.max(0.03, j.progress)} /> : null}
              {showLog ? <pre ref={logRef} className="max-h-64 overflow-auto rounded-lg bg-muted p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap">{(v.log || "").split("\n").slice(-400).map((l) => l.split("\r").filter((s) => s.trim()).pop() || "").join("\n")}</pre> : null}
            </div>} />
        </Section>
      ) : null}
    </Page>
  );
}
