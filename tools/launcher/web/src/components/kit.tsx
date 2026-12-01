// The hub's own building blocks on coss ui: a page header, a section of list rows, a fold that remembers whether it is
// open, a segmented choice, a tooltip wrapper, state dots and badges. Labels, values, badges and buttons only: any
// explanation goes into a tooltip (Tip), never onto the page.
import * as React from "react";
import { ChevronRightIcon } from "lucide-react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Tooltip, TooltipPopup, TooltipTrigger } from "@/components/ui/tooltip";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Spinner } from "@/components/ui/spinner";
import { Progress, ProgressIndicator, ProgressTrack } from "@/components/ui/progress";
import { stateLabel } from "@/lib/format";
import { Select, SelectItem, SelectPopup, SelectTrigger, SelectValue } from "@/components/ui/select";

/** A tooltip on `children` (rendered as its trigger); nothing when `text` is empty */
export function Tip({ text, children, side }: { text?: React.ReactNode; children: React.ReactElement; side?: "top" | "bottom" | "left" | "right" }) {
  if (!text) return children;
  return (
    <Tooltip>
      <TooltipTrigger render={children} />
      <TooltipPopup side={side} className="max-w-80 whitespace-pre-line">{text}</TooltipPopup>
    </Tooltip>
  );
}

export function PageHeader({ title, children, sub }: { title: string; sub?: React.ReactNode; children?: React.ReactNode }) {
  return (
    <div className="mb-5 flex flex-wrap items-center gap-3">
      <h1 className="text-xl font-semibold tracking-tight">{title}</h1>
      {sub ? <span className="text-sm text-muted-foreground">{sub}</span> : null}
      <div className="grow" />
      <div className="flex flex-wrap items-center gap-2">{children}</div>
    </div>
  );
}

export function Page({ children, wide }: { children: React.ReactNode; wide?: boolean }) {
  return <div className={cn("mx-auto w-full px-4 py-6 sm:px-6", wide ? "max-w-7xl" : "max-w-4xl")}>{children}</div>;
}

/** A titled group of rows in one card */
export function Section({ title, actions, children, className }: { title?: React.ReactNode; actions?: React.ReactNode; children: React.ReactNode; className?: string }) {
  return (
    <section className={cn("mb-6", className)}>
      {title || actions ? (
        <div className="mb-2 flex min-h-8 flex-wrap items-center gap-2">
          {title ? <h2 className="text-sm font-medium text-muted-foreground">{title}</h2> : null}
          <div className="grow" />
          {actions}
        </div>
      ) : null}
      <div className="divide-y rounded-xl border bg-card">{children}</div>
    </section>
  );
}

/** A list row: an icon tile, a title and a detail line, trailing controls; `below` spans the row under them */
export function Row({ icon, title, detail, trailing, below, tip, className }: {
  icon?: React.ReactNode; title: React.ReactNode; detail?: React.ReactNode; trailing?: React.ReactNode; below?: React.ReactNode; tip?: string; className?: string;
}) {
  const text = (
    <div className="min-w-0 flex-1">
      <div className="truncate text-sm font-medium">{title}</div>
      {detail ? <div className="truncate text-xs text-muted-foreground">{detail}</div> : null}
    </div>
  );
  return (
    <div className={cn("px-4 py-3", className)}>
      <div className="flex items-center gap-3">
        {icon ? <div className="grid size-8 shrink-0 place-items-center rounded-lg border bg-muted text-muted-foreground [&_svg]:size-4">{icon}</div> : null}
        {tip ? <Tip text={tip}>{text}</Tip> : text}
        {trailing ? <div className="flex shrink-0 flex-wrap items-center justify-end gap-2">{trailing}</div> : null}
      </div>
      {below ? <div className={cn("mt-2", icon ? "sm:ps-11" : "")}>{below}</div> : null}
    </div>
  );
}

/** A label and its control on one line (settings forms) */
export function FormRow({ label, tip, children }: { label: React.ReactNode; tip?: string; children: React.ReactNode }) {
  return (
    <div className="flex min-h-12 flex-wrap items-center gap-x-4 gap-y-2 px-4 py-2.5">
      <Tip text={tip}><span className="min-w-40 flex-1 text-sm">{label}</span></Tip>
      <div className="flex flex-wrap items-center justify-end gap-2">{children}</div>
    </div>
  );
}

/** A choice of a few values as one segmented row */
export function Seg<T extends string | number>({ items, value, onChange, disabled, size = "sm", label }: {
  items: [T, string, string?][]; value: T | null | undefined; onChange: (v: T) => void; disabled?: boolean; size?: "sm" | "default"; label?: string;
}) {
  return (
    <div role="group" aria-label={label} className={cn("inline-flex flex-wrap rounded-lg border bg-muted p-0.5", disabled && "opacity-60")}>
      {items.map(([v, l, tip]) => {
        const on = v === value;
        const b = (
          <button
            key={String(v)}
            type="button"
            disabled={disabled}
            aria-pressed={on}
            data-pressed={on ? "" : undefined}
            onClick={() => !on && onChange(v)}
            className={cn(
              "rounded-md px-2.5 font-medium whitespace-nowrap transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed",
              size === "sm" ? "h-7 text-xs" : "h-8 text-sm",
              on ? "bg-background text-foreground shadow-xs" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {l}
          </button>
        );
        return tip ? <Tip key={String(v)} text={tip}>{b}</Tip> : b;
      })}
    </div>
  );
}

const FOLDS = "x86sim.folds";
function foldsOpen(): Record<string, boolean> {
  try { return JSON.parse(localStorage.getItem(FOLDS) || "{}"); } catch { return {}; }
}
/** A fold of the device page's side panel: open or closed as it was left (this browser) */
export function Fold({ id, title, summary, children, defaultOpen, onOpen }: {
  id: string; title: React.ReactNode; summary?: React.ReactNode; children: React.ReactNode; defaultOpen?: boolean; onOpen?: (open: boolean) => void;
}) {
  const [open, setOpen] = React.useState(() => { const o = foldsOpen(); return id in o ? !!o[id] : !!defaultOpen; });
  React.useEffect(() => { onOpen?.(open); }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <Collapsible open={open} onOpenChange={(v) => {
      setOpen(v);
      try { const o = foldsOpen(); o[id] = v; localStorage.setItem(FOLDS, JSON.stringify(o)); } catch {}
    }} className="border-b" data-fold={id}>
      <CollapsibleTrigger className="flex w-full items-center gap-2 px-4 py-2.5 text-left text-sm font-medium outline-none hover:bg-accent/60 focus-visible:bg-accent">
        <ChevronRightIcon className={cn("size-4 shrink-0 text-muted-foreground transition-transform", open && "rotate-90")} />
        <span className="flex-1">{title}</span>
        {!open && summary ? <span className="truncate text-xs font-normal text-muted-foreground">{summary}</span> : null}
      </CollapsibleTrigger>
      <CollapsiblePanel>
        <div className="flex flex-col gap-3 px-4 pt-1 pb-4">{open ? children : null}</div>
      </CollapsiblePanel>
    </Collapsible>
  );
}

export type Tone = "success" | "warning" | "error" | "info" | "secondary" | "outline";
export function StateBadge({ tone, children, tip }: { tone: Tone; children: React.ReactNode; tip?: string }) {
  const b = <Badge variant={tone} size="sm">{children}</Badge>;
  return tip ? <Tip text={tip}>{b}</Tip> : b;
}

const DOT: Record<string, string> = { running: "bg-success", starting: "bg-warning animate-pulse", stopping: "bg-warning animate-pulse", off: "bg-muted-foreground/40", failed: "bg-destructive" };
export function Dot({ state, className }: { state: string; className?: string }) {
  return <span className={cn("inline-block size-2 shrink-0 rounded-full", DOT[state] || DOT.off, className)} />;
}
export function DeviceState({ state }: { state: string }) {
  return <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground"><Dot state={state} />{stateLabel(state)}</span>;
}

export function Busy({ text }: { text?: string }) {
  return <span className="inline-flex items-center gap-2 text-sm text-muted-foreground"><Spinner className="size-4" />{text}</span>;
}

/** A progress bar: a fraction 0–1, or indeterminate */
export function Bar({ value, className }: { value: number | null; className?: string }) {
  return (
    <Progress value={value === null ? null : Math.round(Math.max(0, Math.min(1, value)) * 100)} className={className}>
      <ProgressTrack className="h-1.5">
        <ProgressIndicator />
      </ProgressTrack>
    </Progress>
  );
}

export function KV({ k, v, tip, mono }: { k: string; v: React.ReactNode; tip?: string; mono?: boolean }) {
  return (
    <div className="flex items-baseline gap-3 text-xs">
      <span className="w-24 shrink-0 text-muted-foreground">{k}</span>
      <Tip text={tip}><span className={cn("min-w-0 flex-1 truncate", mono && "font-mono select-all")}>{v}</span></Tip>
    </div>
  );
}

export function Empty({ children }: { children: React.ReactNode }) {
  return <div className="px-4 py-8 text-center text-sm text-muted-foreground">{children}</div>;
}

/** A one-line error with an optional action */
export function ErrorLine({ text, action }: { text: string; action?: React.ReactNode }) {
  return <div className="flex flex-wrap items-center gap-2 text-xs text-destructive-foreground"><span className="min-w-0 flex-1 break-words">{text}</span>{action}</div>;
}

/** A drop-down of values (coss Select); `groups` puts headings between runs of items */
export type PickItem = { value: string; label: string; disabled?: boolean; group?: string; title?: string };
export function Pick({ value, onChange, items, placeholder, label, disabled, className, size = "sm" }: {
  value: string | null; onChange: (v: string) => void; items: PickItem[]; placeholder?: string; label?: string; disabled?: boolean; className?: string; size?: "sm" | "default";
}) {
  const map = Object.fromEntries(items.map((i) => [i.value, i.label]));
  let lastGroup: string | undefined;
  return (
    <Select value={value ?? ""} onValueChange={(v) => v != null && onChange(String(v))} items={map} disabled={disabled}>
      <SelectTrigger size={size} aria-label={label} className={cn("w-auto min-w-40", className)}>
        <SelectValue placeholder={placeholder} />
      </SelectTrigger>
      <SelectPopup>
        {items.map((i) => {
          const head = i.group && i.group !== lastGroup ? i.group : null;
          lastGroup = i.group;
          return (
            <React.Fragment key={i.value}>
              {head ? <div className="px-2 pt-2 pb-1 text-xs text-muted-foreground">{head}</div> : null}
              <SelectItem value={i.value} disabled={i.disabled} title={i.title}>{i.label}</SelectItem>
            </React.Fragment>
          );
        })}
      </SelectPopup>
    </Select>
  );
}
