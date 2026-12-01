// The server's API (share/server.rs, share/hub/mod.rs): a token from the link (?t=, kept for this tab and moved into the
// server's cookie), the X-X86sim header on every request (a page elsewhere can't post here without a preflight).
const qs = new URLSearchParams(location.search);
export let TOKEN: string = qs.get("t") || (() => { try { return sessionStorage.getItem("x86sim_t") || ""; } catch { return ""; } })();
if (qs.get("t")) {
  try { sessionStorage.setItem("x86sim_t", TOKEN); } catch {}
  // the token out of the address bar and the history (this tab keeps it, and the server set its cookie)
  qs.delete("t");
  history.replaceState(null, "", location.pathname + (qs.toString() ? "?" + qs : "") + location.hash);
}
export const startPhone = qs.get("phone");

export class ApiError extends Error {
  status: number;
  constructor(msg: string, status: number) { super(msg); this.status = status; }
}

export function withToken(url: string): string {
  return TOKEN ? url + (url.includes("?") ? "&" : "?") + "t=" + encodeURIComponent(TOKEN) : url;
}

export async function api<T = any>(path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { "X-X86sim": "1" };
  if (TOKEN) headers.Authorization = "Bearer " + TOKEN;
  const opt: RequestInit = { headers, credentials: "same-origin" };
  if (body !== undefined) {
    opt.method = "POST";
    headers["Content-Type"] = "application/json";
    opt.body = JSON.stringify(body);
  }
  const r = await fetch(path, opt);
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new ApiError(j.error || r.statusText, r.status);
  return j as T;
}

/** A file to a device (an app to install): the body is the file, its name in the query */
export async function upload<T = any>(path: string, file: File, onProgress?: (f: number) => void): Promise<T> {
  return new Promise((resolve, reject) => {
    const x = new XMLHttpRequest();
    x.open("POST", path + (path.includes("?") ? "&" : "?") + "name=" + encodeURIComponent(file.name));
    x.setRequestHeader("X-X86sim", "1");
    if (TOKEN) x.setRequestHeader("Authorization", "Bearer " + TOKEN);
    x.upload.onprogress = (e) => e.lengthComputable && onProgress?.(e.loaded / e.total);
    x.onload = () => {
      let j: any = {};
      try { j = JSON.parse(x.responseText); } catch {}
      if (x.status >= 200 && x.status < 300) resolve(j); else reject(new ApiError(j.error || x.statusText, x.status));
    };
    x.onerror = () => reject(new ApiError("upload failed", 0));
    x.send(file);
  });
}

export const phonePath = (id: string, what = "") => `/api/phones/${encodeURIComponent(id)}/${what}`;

export type Me = { role: "control" | "view"; phone: string | null; expires: number | null; local: boolean; owner: boolean; server: { started: number; version: string } };

export type Phone = {
  id: string; name: string; model: string; os: string; platform: string; installed: boolean;
  state: "running" | "starting" | "stopping" | "off"; home: boolean;
  memory_mb: number | null; cpu_pct: number | null; uptime_s: number | null;
  gpu: { name: string; short: string } | null;
  screen: [number, number]; corner: number; two_screens: boolean; inner_active: boolean;
  orientation: string | null; hinge: number | null; ipad: boolean; pairable: boolean; pt: [number, number];
  pair: Pair | null; pairs: Pair[]; pair_pending: boolean;
  default: boolean; build: string; created: number; needs_restart: boolean;
  fetch: { phase: string; pct: number | null } | null;
};
export type Pair = { id: string; peer: string | null; peer_name: string; role: string; active: boolean; together: boolean };
