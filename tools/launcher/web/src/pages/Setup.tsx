// Setup: the steps to a first device. 1 this computer (checks), 2 Darling (one pkexec install, AppImage), 3 iOS
// (download, or a runtime folder already on disk), 4 pre-translate (starts on its own once 2 and 3 are done),
// 5 the first device, 6 the app menu entry (AppImage, optional).
import * as React from "react";
import { CheckIcon, CircleCheckIcon, CircleIcon, DownloadIcon, LayersIcon, LockKeyholeIcon, PlusIcon, RefreshCwIcon, ShieldCheckIcon, SmartphoneIcon, Trash2Icon, ZapIcon, AppWindowIcon, CircleAlertIcon, TriangleAlertIcon } from "lucide-react";
import { api } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast } from "@/lib/toast";
import { plural } from "@/lib/format";
import { usePoll } from "@/hooks/use-poll";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Busy, ErrorLine, Page, PageHeader, Row, Section, StateBadge, Tip } from "@/components/kit";
import { FetchProgress, fetchBuild, cancelFetch, type Fetch } from "@/pages/Versions";
import { DeviceDialogHost, openDialog } from "@/pages/DeviceDialogs";

type Check = { name: string; level: "Ok" | "Warn" | "Fail"; detail: string; fix: string };
type View = {
  checks: Check[] | null;
  darling: { ready: boolean; outdated: boolean; detail: string; tip: string; can_install: boolean; installing: boolean; line: string; error: string | null };
  ios: { version: string; build: string; present: string | null; fetch: Fetch | null; partial: number | null };
  aot: { built: boolean; building: boolean; progress: { chunks_done: number; chunks_total: number } | null; message: string };
  devices: number;
  desktop: { state: "installed" | "absent" | "foreign"; path: string } | null;
};

function Step({ n, title, done }: { n: number; title: string; done: boolean }) {
  return (
    <div className="mb-2 flex items-center gap-2 text-sm font-medium">
      {done ? <CircleCheckIcon className="size-4 text-success" /> : <CircleIcon className="size-4 text-muted-foreground" />}
      <span className="text-muted-foreground">{n}.</span>{title}
    </div>
  );
}

export default function Setup() {
  const { go, hub } = useHub();
  const { data: v, reload } = usePoll<View>("/api/hub/setup", 2000);
  const [path, setPath] = React.useState("");
  const [deskMsg, setDeskMsg] = React.useState("");
  const started = React.useRef(false);
  const post = async (what: string, body: object = {}) => {
    try { const r = await api<{ message?: string }>(`/api/hub/setup/${what}`, body); if (r.message) toast(r.message); reload(); return true; } catch (e: any) { toast(e.message, "error"); return false; }
  };
  // pre-translating is part of setup, not a choice: it starts as soon as iOS and Darling are ready
  React.useEffect(() => {
    if (v && v.darling.ready && v.ios.present && !v.aot.built && !v.aot.building && !v.aot.message && !started.current) {
      started.current = true;
      post("aot");
    }
  }, [v]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!v) return <Page><PageHeader title="Setup" /><Busy text="Checking…" /></Page>;
  const hostOk = !!v.checks && v.checks.every((c) => c.level !== "Fail");
  const icon = (l: string) => (l === "Ok" ? <CircleCheckIcon className="text-success" /> : l === "Warn" ? <TriangleAlertIcon className="text-warning" /> : <CircleAlertIcon className="text-destructive" />);
  return (
    <Page>
      <PageHeader title="Setup">
        <Button variant="outline" onClick={() => post("recheck")}><RefreshCwIcon />Check again</Button>
      </PageHeader>
      <Step n={1} title="This computer" done={hostOk} />
      <Section>
        {!v.checks ? <div className="p-4"><Busy text="Checking…" /></div> : v.checks.map((c) => (
          <Row key={c.name} icon={icon(c.level)} title={c.name} detail={c.detail}
            trailing={<StateBadge tone={c.level === "Ok" ? "success" : c.level === "Warn" ? "warning" : "error"} tip={c.fix}>{c.level === "Ok" ? "Ready" : c.level === "Warn" ? "Optional" : "Needed"}</StateBadge>} />
        ))}
      </Section>
      <Step n={2} title="Install the simulator host (Darling)" done={v.darling.ready} />
      <Section>
        <Row icon={<ShieldCheckIcon />} title="Darling" detail={v.darling.detail} tip={v.darling.tip}
          trailing={v.darling.installing ? <Busy text="Installing…" /> : v.darling.can_install && !v.darling.ready ? (
            <Tip text="Asks for your password once (pkexec)"><Button disabled={!hub?.local} onClick={() => post("darling")}><LockKeyholeIcon />{v.darling.outdated ? "Update" : "Install"}</Button></Tip>
          ) : null}
          below={v.darling.installing ? <span className="text-xs text-muted-foreground">{v.darling.line}</span> : v.darling.error ? <ErrorLine text={`Didn't install: ${v.darling.error}`} /> : null} />
      </Section>
      <Step n={3} title="Get iOS" done={!!v.ios.present} />
      <Section>
        <Row icon={<LayersIcon />} title={`iOS ${v.ios.version}`} detail={v.ios.present ? `Ready · Build ${v.ios.present}` : "8 GB download · 30 GB unpacked"} tip={v.ios.present ? "" : "Straight from Apple; each computer gets its own copy"}
          trailing={!v.ios.present && !v.ios.fetch ? <Button onClick={() => fetchBuild(v.ios.build, `iOS ${v.ios.version}`).then(reload)}><DownloadIcon />{v.ios.partial != null ? "Resume download" : "Download"}</Button> : null}
          below={v.ios.fetch ? <FetchProgress f={v.ios.fetch} onCancel={() => cancelFetch(v.ios.build).then(reload)} /> : !v.ios.present ? (
            <form className="flex flex-wrap items-center gap-2" onSubmit={(e) => { e.preventDefault(); post("runtime", { path }); }}>
              <Input size="sm" className="min-w-0 flex-1" placeholder="/path/to/runtimes/ios-27.2-24B8117-arm64" value={path} onChange={(e) => setPath(e.target.value)} />
              <Tip text="A runtime already on disk, instead of downloading"><Button type="submit" size="sm" variant="outline" disabled={!path.trim()}>Use this folder</Button></Tip>
            </form>
          ) : null} />
      </Section>
      <Step n={4} title="Pre-translate" done={v.aot.built} />
      <Section>
        <Row icon={<ZapIcon />} title="Faster starts" tip={v.aot.building ? "Devices already work meanwhile, just slower" : ""}
          detail={v.aot.built ? "Done" : v.aot.building ? (v.aot.progress && v.aot.progress.chunks_total ? `${v.aot.progress.chunks_done} of ${v.aot.progress.chunks_total} parts` : "Getting ready…") : v.aot.message ? `Stopped: ${v.aot.message}` : "Waiting for iOS"}
          trailing={v.aot.building ? <Busy text="Translating…" /> : !v.aot.built && v.aot.message ? <Button variant="outline" onClick={() => post("aot")}><RefreshCwIcon />Try again</Button> : null} />
      </Section>
      <Step n={5} title="Your first device" done={v.devices > 0} />
      <Section>
        <Row icon={<SmartphoneIcon />} title="Device" detail={v.devices ? `${plural(v.devices, "device")} made` : "None yet"}
          trailing={v.devices ? <Button onClick={async () => { if (await post("done")) go("#/"); }}><CheckIcon />Done</Button>
            : <Button disabled={!v.ios.present || !v.darling.ready} onClick={() => openDialog("add")}><PlusIcon />Add device</Button>} />
      </Section>
      {v.desktop ? (
        <>
          <Step n={6} title="In the app menu (optional)" done={v.desktop.state === "installed"} />
          <Section>
            <Row icon={<AppWindowIcon />} title="App menu" tip={v.desktop.path}
              detail={v.desktop.state === "installed" ? "Added" : v.desktop.state === "foreign" ? "Another entry is there" : "Not added"}
              trailing={v.desktop.state === "installed" ? <Button variant="outline" onClick={async () => { setDeskMsg(""); if (!(await post("desktop", { on: false }))) setDeskMsg("Didn't remove it"); }}><Trash2Icon />Remove</Button>
                : v.desktop.state === "absent" ? <Button onClick={async () => { setDeskMsg(""); if (!(await post("desktop", { on: true }))) setDeskMsg("Didn't add it"); }}><PlusIcon />Add</Button> : null}
              below={deskMsg ? <ErrorLine text={deskMsg} /> : null} />
          </Section>
        </>
      ) : null}
      {!v.devices ? <Button variant="ghost" onClick={async () => { if (await post("done")) go("#/"); }}>Skip setup for now</Button> : null}
      <DeviceDialogHost />
    </Page>
  );
}
