// Settings: the hub (appearance, live previews, open on start, card size), the Apple Account, updates, this computer
// (GPU helpers, disk use). The Apple ID and password go to this machine's own server only (share/hub/account.rs): the
// section shows only in this machine's browser.
import * as React from "react";
import { HardDriveIcon, LogInIcon, RefreshCwIcon, UserRoundCheckIcon, UserRoundIcon, DownloadIcon, HammerIcon, ClockIcon } from "lucide-react";
import { api } from "@/lib/api";
import { useHub, type HubSettings } from "@/lib/hub";
import { toast } from "@/lib/toast";
import { gb } from "@/lib/format";
import { usePoll } from "@/hooks/use-poll";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Slider } from "@/components/ui/slider";
import { OTPField, OTPFieldInput } from "@/components/ui/otp-field";
import { Bar, Busy, ErrorLine, FormRow, Page, PageHeader, Row, Section, Seg, StateBadge, Tip } from "@/components/kit";

type SettingsView = {
  hub: HubSettings; gpu_helpers: number;
  disk: { free_gb: number; total_gb: number; path: string };
  sizes: { path: string; name: string; what: string; bytes: number }[]; measuring: boolean;
  update: { supported: boolean; version: string; check: boolean; channel: string; phase: string; release: { tag: string; size: number } | null; progress: number | null; error: string | null };
};

export async function saveHub(b: Partial<HubSettings>) {
  return api<{ hub: HubSettings }>("/api/hub/settings", b);
}

export default function Settings() {
  const { hub, reloadHub } = useHub();
  const { data, reload } = usePoll<SettingsView>("/api/hub/settings", 2000);
  const [cardW, setCardW] = React.useState<number | null>(null);
  const save = async (b: Partial<HubSettings>) => { try { await saveHub(b); reload(); reloadHub(); } catch (e: any) { toast(e.message, "error"); } };
  if (!data) return <Page><PageHeader title="Settings" /><Busy text="Reading…" /></Page>;
  const h = data.hub;
  const u = data.update;
  const upd = async (what: string) => { try { await api(`/api/hub/update/${what}`, {}); reload(); reloadHub(); } catch (e: any) { toast(e.message, "error"); } };
  const max = Math.max(1, ...data.sizes.map((s) => s.bytes));
  const free = data.disk.free_gb >= 1000 ? `${(data.disk.free_gb / 1000).toFixed(1)} TB` : `${Math.round(data.disk.free_gb)} GB`;
  return (
    <Page>
      <PageHeader title="Settings" />
      <Section title="Hub">
        <FormRow label="Appearance" tip="System follows the desktop's light or dark setting">
          <Seg value={h.appearance || "system"} onChange={(appearance) => save({ appearance })} items={[["system", "System"], ["dark", "Dark"], ["light", "Light"]]} />
        </FormRow>
        <FormRow label="Live previews" tip="Running screens on the Devices page"><Switch checked={h.thumbnails} onCheckedChange={(thumbnails) => save({ thumbnails })} /></FormRow>
        <FormRow label="Open a device when it starts"><Switch checked={h.open_on_start} onCheckedChange={(open_on_start) => save({ open_on_start })} /></FormRow>
        <FormRow label="Card size">
          <Slider className="w-48" min={200} max={360} value={cardW ?? h.card_w} onValueChange={(x) => setCardW(Array.isArray(x) ? x[0] : x)}
            onValueCommitted={(x) => { setCardW(null); save({ card_w: Array.isArray(x) ? x[0] : x }); }} />
        </FormRow>
      </Section>
      {hub?.local ? <AccountSection /> : (
        <Section title="Apple Account"><div className="px-4 py-3 text-sm text-muted-foreground"><Tip text="Apple ID sign-in stays on the machine x86Sim runs on"><span>This machine's browser only</span></Tip></div></Section>
      )}
      <Section title="Updates">
        <FormRow label="Check for updates" tip={u.supported ? "At start and every 6 hours" : "AppImage only"}>
          <Switch checked={h.check_updates} disabled={!u.supported} onCheckedChange={(check_updates) => save({ check_updates })} />
        </FormRow>
        {u.supported ? (
          <>
            <FormRow label="Channel" tip="Pre-release adds test builds, which may break things">
              <Seg value={u.channel} onChange={(channel) => save({ channel })} items={[["stable", "Stable"], ["pre", "Pre-release"]]} />
            </FormRow>
            <FormRow label="Version">
              <span className="text-sm text-muted-foreground">{
                u.phase === "checking" ? "Checking…" : u.phase === "up-to-date" ? `${u.version} · Up to date` : u.phase === "available" ? `${u.release?.tag} available`
                : u.phase === "downloading" ? `Downloading ${u.release?.tag}…` : u.phase === "ready" ? `${u.release?.tag} ready · Restart to use` : u.version
              }</span>
              {u.phase === "available" ? <Tip text="Replaces this AppImage; devices and data stay"><Button size="sm" onClick={() => upd("download")}><DownloadIcon />Update to {u.release?.tag}</Button></Tip>
                : u.phase === "ready" ? <Tip text="Restarts x86Sim; running devices keep running"><Button size="sm" onClick={() => upd("restart")}><RefreshCwIcon />Restart for {u.release?.tag}</Button></Tip>
                : <Tip text="Look for a newer release now"><Button size="sm" variant="outline" disabled={u.phase === "checking" || u.phase === "downloading"} onClick={() => upd("check")}>Check now</Button></Tip>}
            </FormRow>
            {u.phase === "downloading" ? <div className="px-4 pb-3"><Bar value={u.progress || 0} /></div> : null}
            {u.error ? <div className="px-4 pb-3"><ErrorLine text={u.error} /></div> : null}
          </>
        ) : <FormRow label="Version"><span className="text-sm text-muted-foreground">{u.version}</span></FormRow>}
      </Section>
      <Section title="This computer">
        <FormRow label="GPU helpers" tip="Metal on Vulkan (mtlvk); one may serve several devices">
          <span className="text-sm text-muted-foreground">{data.gpu_helpers ? `${data.gpu_helpers} running` : "None running"}</span>
        </FormRow>
        <FormRow label="Disk use" tip={data.disk.path}>
          <span className="text-sm text-muted-foreground">{free} free</span>
          <Tip text="Size of each cache and device"><Button size="sm" variant="outline" disabled={data.measuring} onClick={async () => { await api("/api/hub/measure", {}).catch(() => {}); reload(); }}><HardDriveIcon />{data.measuring ? "Measuring…" : "Measure"}</Button></Tip>
        </FormRow>
        {data.sizes.length ? (
          <div className="flex flex-col gap-1.5 px-4 pt-1 pb-4">
            {data.sizes.map((s) => (
              <Tip key={s.path} text={s.path}>
                <div className="grid grid-cols-[minmax(0,10rem)_7rem_1fr_4.5rem] items-center gap-3 text-xs">
                  <span className="truncate font-medium">{s.name}</span>
                  <span className="text-muted-foreground">{s.what}</span>
                  <span className="h-1 rounded bg-muted"><span className="block h-1 rounded bg-primary" style={{ width: `${Math.max(1, (s.bytes / max) * 100)}%` }} /></span>
                  <span className="text-right tabular-nums text-muted-foreground">{gb(s.bytes)}</span>
                </div>
              </Tip>
            ))}
          </div>
        ) : null}
      </Section>
    </Page>
  );
}

type AcctStatus = { signed_in: boolean; apple_id: string; signed_in_on: string; session_ok: boolean | null; expired: boolean; downloads: string; signing: string; signing_line: string; signing_ok: boolean; trusted_until: string; store: string; error?: string };
type CodePrompt = { sent: string; sms_to: string; length: number; phones: { id: number; number: string }[]; retry: boolean };
type Acct = {
  status: AcctStatus | null; checking: boolean; apple_id: string;
  run: { last: string | null; waiting: { code?: CodePrompt; choice?: { title: string; options: string[] } } | null; done: boolean | null; error: string | null } | null;
};

/** Settings › Apple Account: sign in (Apple ID, password, the two-factor code), the session's state, sign out */
export function AccountSection() {
  const { data, reload, set } = usePoll<Acct>("/api/hub/account", 1500);
  const [id, setId] = React.useState<string | null>(null);
  const [pw, setPw] = React.useState("");
  const [signing, setSigning] = React.useState(false);
  const [code, setCode] = React.useState("");
  const post = async (what: string, body: object = {}) => {
    try { set(await api<Acct>(`/api/hub/account/${what}`, body)); } catch (e: any) { toast(e.message, "error"); }
  };
  const login = async (only: boolean) => {
    const apple_id = (id ?? data?.apple_id ?? "").trim();
    if (!apple_id || !pw) return;
    const p = pw;
    setPw("");
    await post("login", { apple_id, password: p, signing, signing_only: only });
  };
  const prevDone = React.useRef(false);
  React.useEffect(() => {
    if (data && !data.run && prevDone.current) toast("Signed in to the Apple Account", "success");
    prevDone.current = !!data?.run && data.run.done === null;
  }, [data]);
  if (!data) return <Section title="Apple Account"><div className="p-4"><Busy text="Checking the Apple Account…" /></div></Section>;
  const s = data.status && !data.status.error ? data.status : null;
  const run = data.run;
  const busyRun = !!run && run.done === null;
  const expired = !!s && s.session_ok === false;
  const showForm = (!s?.signed_in || expired || (s && !s.signing_ok)) && !busyRun;
  const p = run?.waiting?.code;
  const ch = run?.waiting?.choice;
  return (
    <Section title="Apple Account" actions={<Tip text="Ask Apple whether the session still works"><Button size="xs" variant="ghost" disabled={data.checking} onClick={() => post("check")}><RefreshCwIcon />Check</Button></Tip>}>
      {run ? (
        <Row icon={<LogInIcon />} title="Signing in" detail={run.last || "Contacting Apple…"} trailing={run.done !== null ? <Button size="xs" variant="ghost" onClick={() => post("dismiss")}>Close</Button> : null}
          below={
            p ? (
              <form className="flex flex-col gap-2" onSubmit={(e) => { e.preventDefault(); if (code.trim()) { post("code", { code: code.trim() }); setCode(""); } }}>
                {p.retry ? <span className="text-xs text-destructive-foreground">Wrong code</span> : null}
                <span className="text-xs text-muted-foreground">{p.sent === "sms" ? `Code texted to ${p.sms_to}` : p.sent === "xtool" ? "Code for xtool's sign-in" : "Code from your Apple devices"}</span>
                <div className="flex flex-wrap items-center gap-2">
                  <OTPField length={p.length || 6} value={code} onValueChange={setCode} autoComplete="one-time-code" inputMode="numeric"
                    onValueComplete={(v) => { post("code", { code: v }); setCode(""); }}>
                    {Array.from({ length: p.length || 6 }, (_, i) => <OTPFieldInput key={i} aria-label={`Digit ${i + 1}`} />)}
                  </OTPField>
                  <Button type="submit" size="sm" disabled={!code.trim()}>Verify</Button>
                </div>
                {p.sent !== "xtool" && p.phones.length ? (
                  <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">Text it to{p.phones.map((ph) => <Button key={ph.id} type="button" size="xs" variant="ghost" onClick={() => post("code", { sms: ph.id })}>{ph.number}</Button>)}</div>
                ) : null}
              </form>
            ) : ch ? (
              <div className="flex flex-col gap-2"><span className="text-xs text-muted-foreground">{ch.title}</span>
                <div className="flex flex-wrap gap-2">{ch.options.map((o, i) => <Button key={i} size="sm" variant="outline" onClick={() => post("choice", { i })}>{o}</Button>)}</div></div>
            ) : run.done === null ? <Bar value={null} /> : run.error ? <ErrorLine text={run.error} /> : null
          } />
      ) : null}
      {data.status?.error ? <div className="px-4 py-3"><ErrorLine text={data.status.error} /></div> : null}
      {s?.signed_in ? (
        <>
          <Row icon={s.expired ? <UserRoundIcon /> : <UserRoundCheckIcon />} title={s.apple_id}
            detail={`Signed in ${s.signed_in_on}${s.session_ok === false && !s.expired ? " · Not working" : ""}`}
            tip={s.store === "keyring" ? "Kept in the Secret Service keyring" : "Kept in a 0600 file in ~/.config/x86sim"}
            trailing={<>{s.expired ? <StateBadge tone="warning">Expired</StateBadge> : null}<Tip text="Forgets the session; xtool's sign-in stays"><Button size="sm" variant="outline" onClick={() => post("logout")}>Sign out</Button></Tip></>} />
          <Row icon={<DownloadIcon />} title="Developer downloads" trailing={<StateBadge tone={s.downloads === "ok" ? "success" : "warning"} tip={s.downloads === "ok" ? "" : s.downloads}>{s.downloads === "ok" ? "Ready" : s.expired ? "Expired" : "Check"}</StateBadge>} />
          <Row icon={<HammerIcon />} title="Signing (xtool)" detail={s.signing_line} tip={s.signing} trailing={<StateBadge tone={s.signing_ok ? "success" : "warning"}>{s.signing_ok ? "Ready" : "Off"}</StateBadge>} />
          <Row icon={<ClockIcon />} title="Renewal" detail={s.trusted_until ? `No code until ${s.trusted_until}` : "Password and code"} tip="Apple ends sign-ins after a while, often a day" />
        </>
      ) : !data.status ? <div className="px-4 py-3"><Busy text="Checking the Apple Account…" /></div> : null}
      {showForm ? (
        <form autoComplete="on" onSubmit={(e) => { e.preventDefault(); login(false); }}>
          <FormRow label="Apple ID" tip="Any free Apple ID">
            <Input className="w-64" type="email" name="username" autoComplete="username" placeholder="you@example.com" value={id ?? data.apple_id} onChange={(e) => setId(e.target.value)} />
          </FormRow>
          <FormRow label="Password" tip="Sent only to this machine's x86Sim, which turns it into Apple's SRP proof; never stored or logged">
            <Input className="w-64" type="password" name="password" autoComplete="current-password" value={pw} onChange={(e) => setPw(e.target.value)} />
          </FormRow>
          <FormRow label="Also sign in for signing" tip="xtool's own sign-in for device builds; uses a third-party anisette service">
            <Switch checked={signing} onCheckedChange={setSigning} />
          </FormRow>
          <FormRow label="">
            {s?.signed_in && !expired ? <Button type="button" variant="outline" disabled={!pw || !(id ?? data.apple_id)} onClick={() => login(true)}>Sign in xtool only</Button> : null}
            <Button type="submit" disabled={!pw || !(id ?? data.apple_id).trim()}><LogInIcon />{expired ? "Sign in again" : "Sign in"}</Button>
          </FormRow>
        </form>
      ) : null}
    </Section>
  );
}
