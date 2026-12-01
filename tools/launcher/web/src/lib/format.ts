// The hub's units: 1.2 GB / 640 MB, 35%, 13 min
export const fmtMem = (mb: number) => (mb >= 1024 ? (mb / 1024).toFixed(1) + " GB" : Math.round(mb) + " MB");
export const gb = (b: number) => (b / 1e9).toFixed(1) + " GB";
export function fmtUp(s: number | null | undefined): string {
  if (s == null) return "–";
  if (s < 60) return Math.round(s) + " s";
  if (s < 3600) return Math.round(s / 60) + " min";
  if (s < 86400) return (s / 3600).toFixed(1).replace(/\.0$/, "") + " h";
  return (s / 86400).toFixed(1).replace(/\.0$/, "") + " d";
}
/** "12 s", "4 min", "1 h 5 min" */
export function fmtS(s: number): string {
  s = Math.round(s);
  if (s < 60) return s + " s";
  if (s < 3600) return Math.round(s / 60) + " min";
  const h = Math.floor(s / 3600), m = Math.round((s % 3600) / 60);
  return m ? `${h} h ${m} min` : `${h} h`;
}
export function ago(unix: number): string {
  const d = Math.max(0, Date.now() / 1000 - unix);
  if (d < 60) return "just now";
  if (d < 3600) return Math.floor(d / 60) + " min ago";
  if (d < 86400) return Math.floor(d / 3600) + " h ago";
  return Math.floor(d / 86400) + " days ago";
}
export const stateLabel = (s: string) => ({ running: "Running", starting: "Starting", stopping: "Stopping", off: "Off" } as Record<string, string>)[s] || s || "";
export const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? "" : "s"}`;
export const fmtWhen = (t: number) => new Date(t * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
/** A local file download from text */
export function saveText(name: string, text: string) {
  const a = document.createElement("a");
  a.download = name;
  a.href = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(a.href), 10000);
}
export const stamp = () => new Date().toISOString().slice(0, 19).replace(/:/g, ".");
