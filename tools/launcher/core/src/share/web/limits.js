// x86Sim share page: resource limits (core limits.rs, cli/libexec/limits.py, docs/LIMITS.md). The dashboard's pill
// (devices running / the limit, free memory, load; the owner opens the host-wide settings from it) and the device
// page's Limits fold (its own caps). Labels and values only; what each one is goes in its tooltip.
"use strict";
window.LIMITS = (() => {
  const LABELS = {
    X86SIM_MAX_DEVICES: "Devices at once",
    X86SIM_COUNT_WATCHES: "Count watches",
    X86SIM_MIN_FREE_MEM: "Free memory to boot",
    X86SIM_MAX_LOAD: "Load to boot",
    X86SIM_TOTAL_MEM_MAX: "Memory, all devices",
    X86SIM_MEM_MAX: "Memory per device",
    X86SIM_CPU_QUOTA: "CPU per device",
    X86SIM_CPU_WEIGHT: "CPU weight",
    X86SIM_IO_MAX: "Disk per device",
  };
  const DEVICE = [
    ["mem_max", "Memory", "MemoryMax of the device's scope, e.g. 6G · Empty: the host default · Applies at next start"],
    ["cpu_quota", "CPU", "CPUQuota, e.g. 400% = four cores · Empty: the host default · Applies at next start"],
    ["cpu_weight", "CPU weight", "CPUWeight (desktop apps: 100) · Empty: the host default · Applies at next start"],
    ["io_max", "Disk", "Read and write bytes/s, e.g. 40M · Empty: the host default · Applies at next start"],
    ["io_iops", "Disk reads/s", "IOReadIOPSMax · Empty: the host default · Applies at next start"],
  ];
  const gb = (mb) => (mb / 1024).toFixed(1) + " GB";

  // the dashboard's pill: "2/3 · 6.1 GB · load 12"; warn-coloured while a boot would be refused
  function badge(o) {
    const { api, h, toast } = o;
    const el = h("button", { type: "button", class: "pill", hidden: true });
    let last = null;
    function draw(st) {
      const L = st.limits, U = st.usage;
      el.hidden = false;
      el.textContent = `${U.devices}${L.max_devices ? "/" + L.max_devices : ""} · ${gb(U.mem_available_mb)} · load ${U.load1.toFixed(1)}`;
      el.classList.toggle("view", !st.can_boot);
      el.title = [
        `Devices running ${U.devices}${L.max_devices ? " of " + L.max_devices : ""}${L.count_watches ? "" : " (watches not counted)"}`,
        `Free memory ${gb(U.mem_available_mb)}${L.min_free_mb ? ", boot needs " + gb(L.min_free_mb) : ""}`,
        `Load ${U.load1.toFixed(1)}${L.max_load ? ", boot needs under " + L.max_load : ""} (${U.nproc} CPUs)`,
        L.total_mem_max ? `All devices ${U.slice && U.slice.memory_current ? gb(U.slice.memory_current / 1048576) : "0"} of ${L.total_mem_max}` : "",
        st.reasons.length ? "Boot now: no · " + st.reasons.join(" · ") : "Boot now: yes",
      ].filter(Boolean).join("\n");
    }
    async function refresh() {
      try { last = await api("/api/limits"); draw(last.status); } catch (_) { el.hidden = true; }
    }
    el.onclick = () => { if (last && last.owner) open(last); };
    function open(cur) {
      const inputs = {};
      const rows = Object.entries(cur.settings).map(([k, d]) => {
        const val = (cur.config || {})[k] || "";
        const inp = k === "X86SIM_COUNT_WATCHES"
          ? h("select", { "aria-label": LABELS[k] }, h("option", { value: "", text: "Default (yes)", selected: !val }), h("option", { value: "1", text: "Yes", selected: val === "1" }), h("option", { value: "0", text: "No", selected: val === "0" }))
          : h("input", { type: "text", value: val, placeholder: d.default || "none", "aria-label": LABELS[k] || k, spellcheck: "false" });
        inputs[k] = inp;
        return h("label", { class: "field", title: `${d.tip} · ${k}` }, LABELS[k] || k, inp);
      });
      const save = h("button", { type: "button", class: "btn primary", text: "Save", title: "~/.config/x86sim/limits.env · x86sim.env and the environment override it" });
      const dlg = h("dialog", { "aria-label": "Limits" }, h("form", { method: "dialog", class: "dlg" },
        h("div", { class: "dhead" }, h("h2", { text: "Limits" }), h("button", { class: "btn ghost icon", value: "close", "aria-label": "Close", title: "Close", text: "✕" })),
        h("div", { class: "dbody" }, h("section", { class: "dsect" }, h("div", { class: "fields" }, rows), h("div", { class: "btns" }, save)))));
      save.onclick = async () => {
        const body = {};
        for (const [k, inp] of Object.entries(inputs)) body[k] = inp.value.trim();
        save.disabled = true;
        try { last = await api("/api/limits", body); last.owner = true; last.settings = cur.settings; draw(last.status); toast("Limits saved"); dlg.close(); }
        catch (e) { toast(e.message); }
        save.disabled = false;
      };
      dlg.addEventListener("close", () => dlg.remove());
      document.body.append(dlg);
      dlg.showModal();
    }
    refresh();
    return { el, refresh };
  }

  // the device page's fold: its own caps (owner: editable)
  function devicePanel(o) {
    const { id, api, h, toast, fold } = o;
    const body = h("div", { class: "sim" });
    const base = `/api/phones/${encodeURIComponent(id)}/limits`;
    const f = fold("limits", "Limits", body, (open) => open && load());
    async function load() {
      try { draw(await api(base)); } catch (e) { body.replaceChildren(h("div", { class: "muted", text: e.message })); }
    }
    function draw(d) {
      const inputs = {};
      const set = DEVICE.filter(([k]) => d[k]).map(([k, l]) => `${l} ${d[k]}`);
      f.sum.textContent = set.length ? set.join(" · ") : "";
      const rows = DEVICE.map(([k, label, tip]) => {
        const inp = h("input", { type: "text", value: d[k] || "", placeholder: d.defaults[k] || "none", disabled: !d.owner, "aria-label": label, spellcheck: "false" });
        inputs[k] = inp;
        return h("div", { class: "srow", title: tip }, h("span", { class: "sl", text: label }), inp);
      });
      const save = d.owner ? h("button", { type: "button", class: "btn small", text: "Save", title: "Applies at next start" }) : null;
      if (save) save.onclick = async () => {
        const b = {};
        for (const [k, inp] of Object.entries(inputs)) b[k] = inp.value.trim();
        save.disabled = true;
        try { draw(await api(base, b)); toast("Saved · applies at next start"); } catch (e) { toast(e.message); save.disabled = false; }
      };
      body.replaceChildren(...rows, ...(save ? [h("div", { class: "btns" }, save)] : []));
    }
    return f;
  }

  return { badge, devicePanel };
})();
