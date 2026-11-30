// x86Sim device page: the partner of a paired device beside it (core pairs.rs: the watch of an iPhone's active pair at
// its left, or that iPhone at its watch's right). A small live screen of its own (its own socket: JPEG frames, at the width it is
// drawn), touches, the wheel as a watch's Digital Crown, and the watch's crown and side button (or an iPhone's Home and
// side button). Its name opens its own page.
(function () {
  "use strict";
  function attach(o) {
    const { h, withToken, control } = o;
    let p = o.partner, ws = null, alive = true, retry = 0, busy = false, pending = null, fw = 0, fh = 0, connW = 0;
    const watch = () => p.platform === "watchos";
    const canvas = h("canvas", { class: "screen pairscreen" + (watch() ? " watch" : "") + (control ? "" : " readonly"), width: 198, height: 242, tabindex: control ? "0" : null });
    const ctx = canvas.getContext("2d", { alpha: false });
    const overlay = h("div", { class: "overlay", text: "Connecting…" });
    const wrap = h("div", { class: "pairwrap" }, canvas, overlay);
    const name = h("a", { class: "pairname", href: "#/phone/" + encodeURIComponent(p.id), title: "Open " + p.name });
    const badge = h("span", { class: "badge" });
    const tools = h("div", { class: "pairtools" });
    const el = h("div", { class: "pairside" + (p.platform === "watchos" ? "" : " phonepeer") }, h("div", { class: "pairhead" }, name, badge), h("div", { class: "pairbody" }, wrap, tools));
    const send = (m) => { if (control && ws && ws.readyState === 1) ws.send(JSON.stringify(m)); };
    const icon = (c) => h("span", { class: "ic", text: c });
    function tool(c, title, down, up) {
      const b = h("button", { class: "tool", type: "button", title, "aria-label": title }, icon(c));
      if (up) {
        b.addEventListener("pointerdown", (e) => { e.preventDefault(); b.setPointerCapture(e.pointerId); down(); });
        b.addEventListener("pointerup", up);
        b.addEventListener("pointercancel", up);
      } else b.addEventListener("click", down);
      return b;
    }
    const hold = (n, c, title) => tool(c, title, () => send({ t: "button", n, d: true }), () => send({ t: "button", n, d: false }));
    function buildTools() {
      if (!control) return tools.replaceChildren();
      tools.replaceChildren(...(watch()
        ? [hold("home", "\uE18A", "Digital Crown: press"), tool("\uE13C", "Digital Crown: turn up", () => send({ t: "crown", d: -120 })),
           tool("\uE136", "Digital Crown: turn down", () => send({ t: "crown", d: 120 })), hold("side", "\uE2FA", "Side button")]
        : [hold("home", "\uE2C2", "Home"), hold("lock", "\uE2FA", "Side button")]));
    }
    // the size the page gives the screen (CSS pixels): the pair drawn at one scale
    let want = null;
    function setCanvas(w, hh) {
      want = [Math.max(40, Math.floor(w)), Math.max(40, Math.floor(hh))];
      el.style.width = want[0] + (tools.offsetWidth || 0) + 6 + "px";
      fit();
    }
    // the device type's corners on the wrapper (--sr), so the screen and the overlay over it share them
    function corner(w, hh) {
      if (typeof p.corner === "number") wrap.style.setProperty("--sr", Math.max(2, p.corner * Math.min(w, hh)) + "px");
    }
    function fit() {
      if (want) {
        canvas.style.width = want[0] + "px";
        canvas.style.height = want[1] + "px";
        corner(want[0], want[1]);
        return;
      }
      const scr = p.screen || [396, 484];
      const w = fw || scr[0], hh = fh || scr[1];
      const r = el.getBoundingClientRect();
      const avail = Math.max(80, r.width - (tools.offsetWidth || 0) - 12);
      const maxH = Math.max(120, (o.maxHeight ? o.maxHeight() : 360));
      const s = Math.min(avail / w, maxH / hh);
      canvas.style.width = Math.floor(w * s) + "px";
      canvas.style.height = Math.floor(hh * s) + "px";
      corner(w * s, hh * s);
    }
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    function wantW() {
      const css = parseFloat(canvas.style.width) || 200;
      return Math.max(160, Math.min(720, Math.round(css * (window.devicePixelRatio || 1) / 16) * 16));
    }
    function draw(bm) {
      if (canvas.width !== bm.width || canvas.height !== bm.height) { canvas.width = bm.width; canvas.height = bm.height; }
      if (bm.width !== fw || bm.height !== fh) { fw = bm.width; fh = bm.height; fit(); }
      ctx.drawImage(bm, 0, 0);
      overlay.hidden = true;
    }
    function onJpeg(data) {
      if (busy) { pending = data; return; }
      busy = true;
      createImageBitmap(new Blob([data], { type: "image/jpeg" })).then((bm) => { draw(bm); bm.close(); }).catch(() => {})
        .finally(() => { busy = false; if (pending) { const d = pending; pending = null; onJpeg(d); } });
    }
    function connect() {
      if (ws) { ws.onclose = null; ws.close(); }
      if (!alive) return;
      const proto = location.protocol === "https:" ? "wss:" : "ws:";
      connW = wantW();
      ws = new WebSocket(`${proto}//${location.host}/ws/${encodeURIComponent(p.id)}?codec=jpeg&w=${connW}&q=1&fps=30` + (o.token ? "&t=" + encodeURIComponent(o.token) : ""));
      ws.binaryType = "arraybuffer";
      ws.onopen = () => { retry = 0; };
      ws.onmessage = (ev) => {
        if (typeof ev.data === "string") {
          const m = JSON.parse(ev.data);
          if (m.t === "state" && !m.running) { overlay.hidden = false; overlay.textContent = "Off"; }
          return;
        }
        const dv = new DataView(ev.data);
        if (dv.getUint8(0) === 2) onJpeg(new Uint8Array(ev.data, 14));
      };
      ws.onclose = () => { if (!alive) return; overlay.hidden = false; overlay.textContent = "Reconnecting…"; setTimeout(connect, Math.min(5000, 500 * 2 ** retry++)); };
    }
    // touches: one finger (the watch is small: no two-finger synthesis here)
    const norm = (e) => { const r = canvas.getBoundingClientRect(); return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))]; };
    let down = false;
    canvas.addEventListener("pointerdown", (e) => { if (!control) return; e.preventDefault(); canvas.setPointerCapture(e.pointerId); canvas.focus(); down = true; const [x, y] = norm(e); send({ t: "touch", p: "down", x, y }); });
    canvas.addEventListener("pointermove", (e) => { if (!down) return; const [x, y] = norm(e); send({ t: "touch", p: "move", x, y }); });
    const up = (e) => { if (!down) return; down = false; const [x, y] = norm(e); send({ t: "touch", p: "up", x, y }); };
    canvas.addEventListener("pointerup", up);
    canvas.addEventListener("pointercancel", up);
    let wheel = null;
    canvas.addEventListener("wheel", (e) => {
      if (!control) return;
      e.preventDefault();
      const k = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 400 : 1;
      if (watch()) { send({ t: "crown", d: e.deltaY * k * 1.2 }); return; }
      // an iPhone beside its watch: the wheel drags the content, as on its own page
      const r = canvas.getBoundingClientRect(), dy = e.deltaY * k / r.height;
      if (!wheel) { wheel = { at: [0.5, 0.5] }; send({ t: "touch", p: "down", x: 0.5, y: 0.5, edge: false }); }
      wheel.at[1] = Math.min(0.95, Math.max(0.05, wheel.at[1] - dy));
      send({ t: "touch", p: "move", x: wheel.at[0], y: wheel.at[1] });
      clearTimeout(wheel.timer);
      wheel.timer = setTimeout(() => { send({ t: "touch", p: "up", x: wheel.at[0], y: wheel.at[1] }); wheel = null; }, 140);
    }, { passive: false });
    function set(np) {
      const changed = !p || np.id !== p.id;
      p = np;
      name.textContent = p.name;
      name.title = `${p.name} · ${p.model}`;
      const st = p.state || "off";
      badge.className = "badge " + st;
      badge.replaceChildren(h("span", { class: "dot " + st }), ({ running: "Running", starting: "Starting", stopping: "Stopping", off: "Off" })[st] || st);
      canvas.classList.toggle("watch", watch());
      if (st === "off") { overlay.hidden = false; overlay.textContent = "Off"; }
      if (changed) { fw = fh = 0; buildTools(); fit(); connect(); }
    }
    set(p);
    buildTools();
    requestAnimationFrame(() => { fit(); connect(); });
    // a much wider drawing asks for a sharper stream
    const iv = setInterval(() => { const w = wantW(); if (connW && Math.abs(w - connW) / connW > 0.33) connect(); }, 2000);
    return {
      el, set, fit, setCanvas,
      // its screen in points, and the room around the screen (tools, gap; name row)
      pt: () => p.pt,
      extra: () => [(tools.offsetWidth || 0) + 6, 28],
      close() { alive = false; clearInterval(iv); ro.disconnect(); if (ws) { ws.onclose = null; ws.close(); } },
    };
  }
  window.PAIRVIEW = { attach };
})();
