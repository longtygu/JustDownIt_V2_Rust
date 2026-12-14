/// Embedded responsive Dark Mode LAN Remote Control UI (1:1 with v0.2.7 + native WebSocket live updates).
/// Uses `addEventListener` (zero inline `onclick`) so CSP `script-src` stays strict, and pauses
/// auto-polling on HTTP 401/429 to avoid triggering lockout loops.
pub const INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>JustDownIt V2 Remote</title>
  <style>
    :root { --bg: #0f1218; --card: #171c26; --border: #272f3d; --accent: #3b82f6; --text: #f3f4f6; --muted: #9ca3af; }
    * { box-sizing: border-box; }
    body { margin: 0; padding: 16px; font-family: "Segoe UI", system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--text); }
    .wrap { max-width: 780px; margin: 0 auto; }
    header { display: flex; justify-content: space-between; align-items: center; margin-bottom: 14px; gap: 12px; flex-wrap: wrap; }
    h1 { margin: 0; font-size: 20px; }
    .stats { font-size: 13px; color: var(--muted); }
    .card { background: var(--card); border: 1px solid var(--border); border-radius: 10px; padding: 12px; margin-bottom: 12px; }
    .row { display: flex; gap: 8px; flex-wrap: wrap; }
    input { flex: 1; min-width: 180px; background: #0b0e14; color: var(--text); border: 1px solid var(--border); border-radius: 6px; padding: 8px 10px; }
    button { background: var(--accent); color: white; border: none; border-radius: 6px; padding: 8px 12px; cursor: pointer; font-weight: 600; }
    button.sec { background: #334155; }
    button.danger { background: #dc2626; }
    .item { padding: 10px 0; border-bottom: 1px solid var(--border); }
    .item:last-child { border-bottom: none; }
    .meta { display: flex; justify-content: space-between; font-size: 12px; color: var(--muted); margin: 4px 0; }
    .bar { height: 6px; background: #0b0e14; border-radius: 999px; overflow: hidden; margin: 6px 0; }
    .fill { height: 100%; background: var(--accent); transition: width 0.2s ease; }
  </style>
</head>
<body>
  <div class="wrap">
    <header>
      <h1>JustDownIt V2 Remote</h1>
      <div id="stats" class="stats">Enter API Key to connect</div>
    </header>

    <div class="card row">
      <input id="apiKey" type="password" placeholder="API Key (X-Api-Key)" />
      <button id="connectBtn" class="sec" type="button">Connect</button>
    </div>

    <div class="card row">
      <input id="newUrl" type="url" placeholder="https://example.com/file.zip" />
      <button id="addBtn" type="button">Add URL</button>
    </div>

    <div class="card" id="list">No downloads loaded.</div>
  </div>

  <script>
    const keyInput = document.getElementById("apiKey");
    const statsEl = document.getElementById("stats");
    try { localStorage.removeItem("jdi_api_key"); } catch {}
    keyInput.value = sessionStorage.getItem("jdi_api_key") || "";
    let ws = null;
    let pollBlocked = false;

    function saveKey() {
      pollBlocked = false;
      sessionStorage.setItem("jdi_api_key", keyInput.value.trim());
      connectWs();
      refresh();
    }

    function headers() {
      return { "Content-Type": "application/json", "X-Api-Key": keyInput.value.trim() };
    }

    function connectWs() {
      if (ws) { try { ws.close(); } catch {} ws = null; }
      const key = keyInput.value.trim();
      if (!key) return;
      const proto = location.protocol === "https:" ? "wss:" : "ws:";
      ws = new WebSocket(`${proto}//${location.host}/ws/downloads?access_token=${encodeURIComponent(key)}`);
      ws.onmessage = () => refresh();
    }

    async function api(path, method = "GET", body = null) {
      const res = await fetch(path, { method, headers: headers(), body: body ? JSON.stringify(body) : null });
      if (res.status === 401) { pollBlocked = true; throw new Error("Unauthorized — enter valid API Key"); }
      if (res.status === 429) { pollBlocked = true; throw new Error("Rate limited — try again shortly"); }
      if (res.status === 204) return null;
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.error || `Request failed (${res.status})`);
      return data;
    }

    async function addDownload() {
      const url = document.getElementById("newUrl").value.trim();
      if (!url) return;
      try {
        await api("/api/downloads", "POST", { url });
        document.getElementById("newUrl").value = "";
        refresh();
      } catch (e) {
        statsEl.textContent = e.message;
      }
    }

    async function action(id, act) {
      try {
        if (act === "delete") await api(`/api/downloads/${encodeURIComponent(id)}`, "DELETE");
        else await api(`/api/downloads/${encodeURIComponent(id)}/${act}`, "POST");
        refresh();
      } catch (e) {
        statsEl.textContent = e.message;
      }
    }

    async function refresh() {
      if (pollBlocked || !keyInput.value.trim()) return;
      try {
        const [stats, items] = await Promise.all([api("/api/stats"), api("/api/downloads")]);
        statsEl.textContent =
          `Active: ${stats.activeCount} · ${Math.round(stats.aggregateSpeedBps / 1024)} KB/s · ${stats.powerProfile}`;
        const list = document.getElementById("list");
        list.textContent = "";
        if (!items.length) { list.textContent = "Queue is empty."; return; }
        for (const d of items) {
          const pct = d.totalBytes > 0 ? Math.min(100, Math.round((d.downloadedBytes / d.totalBytes) * 100)) : 0;
          const itemEl = document.createElement("div");
          itemEl.className = "item";

          const titleWrap = document.createElement("div");
          const titleEl = document.createElement("strong");
          titleEl.textContent = String(d.filename ?? "");
          titleWrap.appendChild(titleEl);
          itemEl.appendChild(titleWrap);

          const metaEl = document.createElement("div");
          metaEl.className = "meta";
          const statusSpan = document.createElement("span");
          statusSpan.textContent = String(d.status ?? "");
          const sizeSpan = document.createElement("span");
          sizeSpan.textContent = `${pct}% (${d.downloadedBytes} / ${d.totalBytes})`;
          metaEl.appendChild(statusSpan);
          metaEl.appendChild(sizeSpan);
          itemEl.appendChild(metaEl);

          const barEl = document.createElement("div");
          barEl.className = "bar";
          const fillEl = document.createElement("div");
          fillEl.className = "fill";
          fillEl.style.width = `${pct}%`;
          barEl.appendChild(fillEl);
          itemEl.appendChild(barEl);

          const rowEl = document.createElement("div");
          rowEl.className = "row";

          const pauseBtn = document.createElement("button");
          pauseBtn.className = "sec";
          pauseBtn.textContent = "Pause";
          pauseBtn.addEventListener("click", () => action(d.id, "pause"));

          const resumeBtn = document.createElement("button");
          resumeBtn.textContent = "Resume";
          resumeBtn.addEventListener("click", () => action(d.id, "resume"));

          const delBtn = document.createElement("button");
          delBtn.className = "danger";
          delBtn.textContent = "Delete";
          delBtn.addEventListener("click", () => action(d.id, "delete"));

          rowEl.appendChild(pauseBtn);
          rowEl.appendChild(resumeBtn);
          rowEl.appendChild(delBtn);
          itemEl.appendChild(rowEl);
          list.appendChild(itemEl);
        }
      } catch (e) {
        statsEl.textContent = e.message;
      }
    }

    document.getElementById("connectBtn").addEventListener("click", saveKey);
    document.getElementById("addBtn").addEventListener("click", addDownload);
    if (keyInput.value.trim()) { connectWs(); refresh(); }
    setInterval(refresh, 2000);
  </script>
</body>
</html>
"#;
