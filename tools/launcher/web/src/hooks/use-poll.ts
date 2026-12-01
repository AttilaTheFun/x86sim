import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "@/lib/api";

/** GET `path` now and every `ms` (paused while the tab is hidden); `reload` asks again at once */
export function usePoll<T>(path: string | null, ms: number): { data: T | null; error: string | null; reload: () => Promise<void>; set: (v: T) => void } {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const gen = useRef(0);
  const busy = useRef(false);
  const load = useCallback(async () => {
    if (!path || busy.current) return;
    busy.current = true;
    const g = gen.current;
    try {
      const v = await api<T>(path);
      if (g === gen.current) { setData(v); setError(null); }
    } catch (e: any) {
      if (g === gen.current) setError(e.message);
    } finally { busy.current = false; }
  }, [path]);
  useEffect(() => {
    gen.current++;
    busy.current = false;
    setData(null);
    if (!path) return;
    load();
    const iv = setInterval(() => { if (!document.hidden) load(); }, ms);
    return () => clearInterval(iv);
  }, [path, ms, load]);
  return { data, error, reload: load, set: setData };
}
