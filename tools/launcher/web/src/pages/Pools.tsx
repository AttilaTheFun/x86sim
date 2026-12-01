// The pools (x86sim pool, core pool.rs): devices kept booted for agents. A block per pool: its values and actions
// (add a device, give each a watch, start, stop), a row per member (state, holder, time left, its watch), Release while
// taken.
import * as React from "react";
import { PlayIcon, PlusIcon, SquareIcon, WatchIcon } from "lucide-react";
import { api } from "@/lib/api";
import { useHub } from "@/lib/hub";
import { toast } from "@/lib/toast";
import { fmtMem } from "@/lib/format";
import { usePoll } from "@/hooks/use-poll";
import { Button } from "@/components/ui/button";
import { Busy, Dot, Section, StateBadge, Tip } from "@/components/kit";

type Member = { phone: string; id: string; state: string; ready: boolean; hung: boolean; phase: string; memory_mb: number; holder: string | null; expires_in_s: number | null; reset: string | null; note: string; watch?: { phone: string; ready: boolean; phase: string } };
type Pool = { pool: string; model: string; template: string | null; watch_model: string; members: Member[]; free: number; cost_mb: number; mem_available_mb: number; room_for: number; busy: boolean };

function look(m: Member): [string, "success" | "warning" | "error" | "info" | "secondary"] {
  if (m.hung) return ["Hung", "error"];
  if (m.state === "leased") return ["Taken", "info"];
  if (m.state === "resetting") return ["Resetting", "warning"];
  if (m.phase === "Off" || m.phase === "off") return ["Off", "secondary"];
  if (!m.ready) return ["Booting", "warning"];
  return ["Ready", "success"];
}

export default function Pools() {
  const { reloadPhones } = useHub();
  const { data, reload } = usePoll<Pool[]>("/api/hub/pools", 3000);
  if (!data?.length) return null;
  const act = async (p: string, what: string, body: object = {}) => {
    try { await api(`/api/hub/pools/${encodeURIComponent(p)}/${what}`, body); reload(); reloadPhones(); } catch (e: any) { toast(e.message, "error"); }
  };
  return (
    <>
      {data.map((s) => {
        const on = s.members.filter((m) => m.phase !== "Off" && m.phase !== "off").length;
        const leased = s.members.filter((m) => m.state === "leased").length;
        const off = s.members.length - on;
        return (
          <Section key={s.pool} title={`Pool ${s.pool}`} actions={
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs text-muted-foreground">{s.model} · {s.members.length} devices · {s.free} free · {fmtMem(s.cost_mb)} each</span>
              {s.busy ? <Busy /> : null}
              <Tip text={s.room_for > 0 ? `Make it ${s.members.length + 1} devices` : "No memory for another device"}>
                <Button size="xs" variant="outline" disabled={s.busy || s.room_for <= 0} onClick={() => act(s.pool, "up", { n: s.members.length + 1, watch: !!s.watch_model })}><PlusIcon />Add</Button>
              </Tip>
              {s.members.length && !s.watch_model ? <Tip text="Give each device a paired watch"><Button size="xs" variant="outline" disabled={s.busy} onClick={() => act(s.pool, "up", { n: s.members.length, watch: true })}><WatchIcon />Watches</Button></Tip> : null}
              {off > 0 ? <Tip text="Boot its stopped devices, one at a time, while memory allows"><Button size="xs" variant="outline" disabled={s.busy} onClick={() => act(s.pool, "up", { n: s.members.length, watch: !!s.watch_model })}><PlayIcon />Start</Button></Tip> : null}
              <Tip text={leased ? "Taken: release it first" : "Stop its devices"}><Button size="xs" variant="outline" disabled={s.busy || !on || leased > 0} onClick={() => act(s.pool, "down")}><SquareIcon />Stop</Button></Tip>
            </div>
          }>
            {s.members.length ? s.members.map((m) => {
              const [l, tone] = look(m);
              const left = m.expires_in_s != null ? `${Math.floor(m.expires_in_s / 60)}:${String(Math.max(0, m.expires_in_s % 60)).padStart(2, "0")} left` : "";
              return (
                <div key={m.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5 text-sm">
                  <Dot state={m.phase === "Off" || m.phase === "off" ? "off" : m.ready ? "running" : "starting"} />
                  <a className="min-w-0 flex-1 truncate font-medium" href={"#/phone/" + encodeURIComponent(m.id)}>{m.phone}</a>
                  {m.watch ? <span className="text-xs text-muted-foreground">⌚ {m.watch.phone}</span> : null}
                  {m.memory_mb ? <span className="text-xs text-muted-foreground tabular-nums">{fmtMem(m.memory_mb)}</span> : null}
                  {m.holder ? <Tip text={`Reset on release: ${m.reset || "none"}`}><span className="text-xs text-muted-foreground">{m.holder} · {left}</span></Tip> : null}
                  <StateBadge tone={tone} tip={m.note}>{l}</StateBadge>
                  {m.state === "leased" ? <Tip text="Give it back now; it is reset as its holder asked"><Button size="xs" variant="outline" disabled={s.busy} onClick={() => act(s.pool, "release", { id: m.id })}>Release</Button></Tip> : null}
                </div>
              );
            }) : <div className="px-4 py-3 text-sm text-muted-foreground">No devices</div>}
          </Section>
        );
      })}
    </>
  );
}
