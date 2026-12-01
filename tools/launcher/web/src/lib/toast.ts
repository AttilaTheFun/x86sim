import { toastManager } from "@/components/ui/toast";

/** A short message at the bottom of the page */
export function toast(title: string, type: "info" | "error" | "success" | "warning" = "info") {
  toastManager.add({ title, type: type === "info" ? undefined : type, timeout: type === "error" ? 8000 : 3500 });
}

/** Copies text (falls back to a hidden text area: plain HTTP from another machine has no async clipboard) */
export async function copy(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast("Copied");
    return;
  } catch {}
  const ta = document.createElement("textarea");
  ta.value = text;
  ta.setAttribute("readonly", "");
  ta.style.position = "fixed";
  ta.style.left = "-9999px";
  document.body.append(ta);
  ta.select();
  let ok = false;
  try { ok = document.execCommand("copy"); } catch {}
  ta.remove();
  toast(ok ? "Copied" : "Couldn't copy", ok ? "info" : "error");
}
