/* AITS Trợ lý AI — single-page app (no build step).
 * Layouts (timeline Bước 12): L1 Đăng nhập · L2 Khung app · L3 Chat · L4 Phòng ban.
 * All calls go through the Rust BFF (/bff/*): cookies carry the session. */
(function () {
  "use strict";

  // ───────────────────────── utilities ─────────────────────────
  const $app = document.getElementById("app");
  const esc = (s) => window.Markdown.esc(String(s ?? ""));

  function h(tag, attrs, ...children) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v == null || v === false) continue;
      if (k === "class") el.className = v;
      else if (k === "html") el.innerHTML = v;
      else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
      else el.setAttribute(k, v === true ? "" : v);
    }
    for (const c of children.flat()) {
      if (c == null || c === false) continue;
      el.append(c instanceof Node ? c : document.createTextNode(String(c)));
    }
    return el;
  }

  const icon = (name) => {
    const paths = {
      plus: "M12 5v14M5 12h14",
      menu: "M4 6h16M4 12h16M4 18h16",
      chat: "M21 12a8 8 0 0 1-11.6 7.1L4 20l1-4.6A8 8 0 1 1 21 12z",
      folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
      send: "M5 12h14M13 6l6 6-6 6",
      stop: "M7 7h10v10H7z",
      x: "M6 6l12 12M18 6L6 18",
      trash: "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3",
      edit: "M4 20h4L19 9l-4-4L4 16v4z",
      logout: "M15 4h4v16h-4M10 8l-4 4 4 4M6 12h10",
      moon: "M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z",
      book: "M4 5a2 2 0 0 1 2-2h13v16H6a2 2 0 0 0-2 2zM4 19V5",
      upload: "M12 16V4M7 9l5-5 5 5M4 20h16",
      side: "M4 5h16v14H4zM10 5v14",
    };
    return h("span", { html: `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="${paths[name] || ""}"/></svg>`, style: "display:inline-grid" });
  };

  function toast(msg, kind) {
    const t = h("div", { class: "toast-item" + (kind === "err" ? " err" : "") }, msg);
    document.getElementById("toast").append(t);
    setTimeout(() => t.remove(), 3800);
  }

  class ApiError extends Error {
    constructor(status, msg) { super(msg); this.status = status; }
  }

  async function api(path, opts = {}) {
    const headers = { "x-requested-with": "aits-fe", ...(opts.headers || {}) };
    let body = opts.body;
    if (body && !(body instanceof FormData) && typeof body !== "string") {
      headers["content-type"] = "application/json";
      body = JSON.stringify(body);
    }
    const res = await fetch(path, { method: opts.method || "GET", headers, body, credentials: "same-origin", signal: opts.signal });
    if (opts.raw) return res;
    const data = await res.json().catch(() => ({}));
    if (res.status === 401 && !path.startsWith("/bff/auth")) {
      state.user = null;
      if (!location.hash.startsWith("#/signin")) go("#/signin");
      throw new ApiError(401, "Phiên đăng nhập đã hết hạn");
    }
    if (!res.ok) throw new ApiError(res.status, data.error || `Lỗi ${res.status}`);
    return data;
  }

  const fmtDate = (s) => { try { return new Date(s).toLocaleString("vi-VN", { dateStyle: "short", timeStyle: "short" }); } catch (_) { return ""; } };
  const fmtSize = (n) => (n == null ? "" : n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(1)} MB`);
  const initials = (name) => (name || "?").split(/\s+/).map((w) => w[0]).slice(-2).join("").toUpperCase();
  const store = {
    get(k, d) { try { const v = localStorage.getItem("aits." + k); return v == null ? d : JSON.parse(v); } catch (_) { return d; } },
    set(k, v) { try { localStorage.setItem("aits." + k, JSON.stringify(v)); } catch (_) {} },
  };

  // ───────────────────────── state & routing ─────────────────────────
  const state = {
    user: null,
    departments: [],
    sessions: [],
    streaming: null, // { sessionId, controller }
  };

  function go(hash) {
    if (location.hash === hash) route();
    else location.hash = hash;
  }

  async function loadSession() {
    try {
      const me = await api("/bff/session");
      state.user = me.user;
      state.departments = me.departments || [];
      return true;
    } catch (_) {
      return false;
    }
  }

  async function refreshSessions() {
    try {
      const r = await api("/bff/rt/chat-sessions?limit=50");
      state.sessions = r.items || [];
    } catch (_) { state.sessions = []; }
    renderSessionList();
  }

  async function route() {
    const hash = location.hash || "#/chat";
    if (hash.startsWith("#/signin")) return renderSignin();
    if (!state.user && !(await loadSession())) return go("#/signin");
    const parts = hash.slice(2).split("/");
    ensureShell();
    if (parts[0] === "departments" && parts[1]) return renderDepartment(decodeURIComponent(parts[1]), parts[2] || "documents");
    if (parts[0] === "departments") return renderDepartments();
    return renderChat(parts[0] === "chat" && parts[1] ? decodeURIComponent(parts[1]) : null);
  }
  window.addEventListener("hashchange", route);

  // ───────────────────────── L1: sign-in ─────────────────────────
  function renderSignin() {
    shellEl = null;
    let tab = store.get("signinTab", "account");
    const err = h("div", { class: "form-error hidden" });
    const note = h("div", { class: "form-note hidden" });
    const showErr = (m) => { err.textContent = m; err.classList.toggle("hidden", !m); };
    const showNote = (m) => { note.textContent = m; note.classList.toggle("hidden", !m); };
    const body = h("div");

    const after = async (r) => {
      state.user = r.user;
      await loadSession();
      go("#/chat");
    };

    function accountForm() {
      const user = h("input", { class: "input", name: "username", autocomplete: "username", placeholder: "nhanvien hoặc nhanvien@aits.vn", required: true });
      const pass = h("input", { class: "input", type: "password", name: "password", autocomplete: "current-password", required: true });
      const provider = h("select", { class: "input" }, h("option", { value: "" }, "Tự động (nội bộ → AD)"), h("option", { value: "local" }, "Tài khoản nội bộ"), h("option", { value: "ldap" }, "Tài khoản Windows (LDAP/AD)"));
      const btn = h("button", { class: "btn primary", type: "submit", style: "width:100%;justify-content:center" }, "Đăng nhập");
      return h("form", {
        onsubmit: async (e) => {
          e.preventDefault(); showErr(""); btn.disabled = true;
          try { await after(await api("/bff/auth/login", { method: "POST", body: { username: user.value, password: pass.value, provider: provider.value || undefined } })); }
          catch (ex) { showErr(ex.message); } finally { btn.disabled = false; }
        },
      },
        h("label", { class: "field" }, "Tên đăng nhập", user),
        h("label", { class: "field" }, "Mật khẩu", pass),
        h("label", { class: "field" }, "Loại tài khoản", provider),
        btn,
        h("p", { class: "small muted", style: "margin:12px 0 0" }, "Lần đầu chạy: tài khoản quản trị mặc định là ", h("b", {}, "admin / Admin@123"), " (đổi trong .env của api-core)."),
      );
    }

    function otpForm() {
      const email = h("input", { class: "input", type: "email", placeholder: "ban@congty.vn", autocomplete: "email", required: true });
      const code = h("input", { class: "input", inputmode: "numeric", maxlength: 6, placeholder: "6 chữ số", autocomplete: "one-time-code" });
      const codeField = h("label", { class: "field hidden" }, "Mã xác thực", code);
      const sendBtn = h("button", { class: "btn", type: "button" }, "Gửi mã");
      const verifyBtn = h("button", { class: "btn primary hidden", type: "submit", style: "width:100%;justify-content:center" }, "Xác nhận & đăng nhập");
      let timer = null;
      const countdown = (s) => {
        clearInterval(timer); sendBtn.disabled = true;
        const tick = () => { sendBtn.textContent = s > 0 ? `Gửi lại (${s}s)` : "Gửi lại mã"; sendBtn.disabled = s > 0; if (s-- <= 0) clearInterval(timer); };
        tick(); timer = setInterval(tick, 1000);
      };
      sendBtn.onclick = async () => {
        showErr(""); showNote("");
        try {
          const r = await api("/bff/auth/otp/request", { method: "POST", body: { email: email.value } });
          codeField.classList.remove("hidden"); verifyBtn.classList.remove("hidden");
          showNote(r.dev_code ? `Chế độ dev: mã của bạn là ${r.dev_code}` : "Đã gửi mã tới email của bạn.");
          if (r.dev_code) code.value = r.dev_code;
          countdown(r.resend_after || 60); code.focus();
        } catch (ex) { showErr(ex.message); }
      };
      return h("form", {
        onsubmit: async (e) => {
          e.preventDefault(); showErr(""); verifyBtn.disabled = true;
          try { await after(await api("/bff/auth/otp/verify", { method: "POST", body: { email: email.value, code: code.value } })); }
          catch (ex) { showErr(ex.message); } finally { verifyBtn.disabled = false; }
        },
      },
        h("label", { class: "field" }, "Email", h("div", { class: "row", style: "flex-wrap:nowrap" }, email, sendBtn)),
        codeField, verifyBtn);
    }

    function draw() {
      body.replaceChildren(tab === "otp" ? otpForm() : accountForm());
      tabs.querySelectorAll("button").forEach((b) => b.classList.toggle("active", b.dataset.tab === tab));
      showErr(""); showNote("");
    }
    const tabs = h("div", { class: "tabs", role: "tablist" },
      h("button", { type: "button", "data-tab": "account", onclick: () => { tab = "account"; store.set("signinTab", tab); draw(); } }, "Tài khoản"),
      h("button", { type: "button", "data-tab": "otp", onclick: () => { tab = "otp"; store.set("signinTab", tab); draw(); } }, "Email OTP"));

    $app.replaceChildren(h("div", { class: "signin" }, h("div", { class: "signin-card" },
      h("div", { class: "brand" }, h("div", { class: "brand-logo" }, "A"), "AITS Trợ lý AI"),
      h("p", { class: "muted", style: "margin:8px 0 0" }, "Hỏi đáp tài liệu nội bộ, có trích dẫn nguồn."),
      tabs, err, note, body,
      h("div", { class: "divider" }, "hoặc"),
      h("button", { class: "btn", type: "button", style: "width:100%;justify-content:center", disabled: true, title: "Google OAuth chưa được cấu hình trong bản dev" }, "Đăng nhập bằng Google (chưa cấu hình)"),
    )));
    draw();
  }

  // ───────────────────────── L2: app shell ─────────────────────────
  let shellEl = null;
  let mainEl = null;
  let sessionListEl = null;

  function ensureShell() {
    if (shellEl && document.body.contains(shellEl)) { updateNav(); return; }
    const collapsed = store.get("sidebarCollapsed", false);
    sessionListEl = h("div", { class: "session-list" });
    const u = state.user || {};
    const sidebar = h("aside", { class: "sidebar" },
      h("div", { class: "sidebar-head" },
        h("div", { class: "brand", style: "font-size:15.5px" }, h("div", { class: "brand-logo", style: "width:28px;height:28px;font-size:13px" }, "A"), "AITS Trợ lý AI"),
        h("button", { class: "icon-btn", title: "Thu gọn", onclick: toggleSidebar }, icon("side"))),
      h("div", { class: "sidebar-nav" },
        h("button", { class: "btn primary", style: "justify-content:center;margin-bottom:8px", onclick: () => { closeMobile(); go("#/chat"); } }, icon("plus"), "Cuộc trò chuyện mới"),
        h("a", { class: "nav-item", href: "#/chat", "data-nav": "chat" }, icon("chat"), "Trò chuyện"),
        h("a", { class: "nav-item", href: "#/departments", "data-nav": "departments" }, icon("folder"), "Phòng ban & tài liệu")),
      h("div", { class: "sidebar-section" }, "Gần đây"),
      sessionListEl,
      h("div", { class: "sidebar-foot" },
        h("div", { class: "avatar" }, initials(u.name)),
        h("div", { class: "user-meta" }, h("b", {}, u.name || ""), h("span", {}, u.email || "")),
        h("button", { class: "icon-btn", title: "Đổi giao diện sáng/tối", onclick: toggleTheme }, icon("moon")),
        h("button", { class: "icon-btn", title: "Đăng xuất", onclick: logout }, icon("logout"))));
    mainEl = h("main", { class: "main" });
    shellEl = h("div", { class: "shell" + (collapsed ? " collapsed" : "") }, sidebar, mainEl);
    $app.replaceChildren(shellEl);
    refreshSessions();
    updateNav();
  }

  function updateNav() {
    const hash = location.hash || "#/chat";
    shellEl?.querySelectorAll("[data-nav]").forEach((a) => a.classList.toggle("active", hash.startsWith("#/" + a.dataset.nav)));
    renderSessionList();
  }

  function toggleSidebar() {
    if (window.matchMedia("(max-width: 760px)").matches) return shellEl.classList.toggle("mobile-open");
    const c = !shellEl.classList.contains("collapsed");
    shellEl.classList.toggle("collapsed", c);
    store.set("sidebarCollapsed", c);
  }
  const closeMobile = () => shellEl?.classList.remove("mobile-open");

  function toggleTheme() {
    const cur = document.documentElement.dataset.theme || (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
    const next = cur === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = next;
    store.set("theme", next);
    try { localStorage.setItem("aits.theme", next); } catch (_) {}
  }

  async function logout() {
    try { await api("/bff/auth/logout", { method: "POST" }); } catch (_) {}
    state.user = null; state.sessions = [];
    go("#/signin");
  }

  function topbar(title, ...right) {
    return h("div", { class: "topbar" },
      h("button", { class: "icon-btn", title: "Menu", onclick: toggleSidebar }, icon("menu")),
      h("h1", {}, title), ...right);
  }

  function renderSessionList() {
    if (!sessionListEl) return;
    const active = (location.hash.match(/^#\/chat\/([^/]+)/) || [])[1];
    if (!state.sessions.length) {
      sessionListEl.replaceChildren(h("div", { class: "small muted", style: "padding:8px 10px" }, "Chưa có cuộc trò chuyện nào."));
      return;
    }
    sessionListEl.replaceChildren(...state.sessions.map((s) => h("div", { class: "session" + (decodeURIComponent(active || "") === s.id ? " active" : "") },
      h("a", { href: `#/chat/${encodeURIComponent(s.id)}`, title: s.title || "Cuộc trò chuyện mới", onclick: closeMobile }, s.title || "Cuộc trò chuyện mới"),
      h("button", { class: "icon-btn", title: "Đổi tên", onclick: () => renameSession(s) }, icon("edit")),
      h("button", { class: "icon-btn", title: "Xoá", onclick: () => deleteSession(s) }, icon("trash")))));
  }

  async function renameSession(s) {
    const t = prompt("Tên mới cho cuộc trò chuyện:", s.title || "");
    if (t == null || !t.trim()) return;
    try { await api(`/bff/rt/chat-sessions/${encodeURIComponent(s.id)}`, { method: "PATCH", body: { title: t.trim() } }); refreshSessions(); }
    catch (ex) { toast(ex.message, "err"); }
  }

  async function deleteSession(s) {
    if (!confirm(`Xoá cuộc trò chuyện "${s.title || "không tên"}"?`)) return;
    try {
      await api(`/bff/rt/chat-sessions/${encodeURIComponent(s.id)}`, { method: "DELETE" });
      await refreshSessions();
      if (location.hash.includes(encodeURIComponent(s.id))) go("#/chat");
    } catch (ex) { toast(ex.message, "err"); }
  }

  // ───────────────────────── L3: chat ─────────────────────────
  const SUGGESTIONS = [
    ["Hệ thống ISO", "Liệt kê các quy trình trong hệ thống ISO"],
    ["Vận hành khai thác", "Tìm tài liệu hướng dẫn vận hành khai thác (HDVHKT) của một hệ thống"],
    ["Văn bản quản lý", "Tìm các quyết định, quy định quản lý chung"],
    ["Hướng dẫn chung", "Thông tin chung và hướng dẫn dành cho nhân viên"],
  ];

  let chatCtx = null;

  async function renderChat(sessionId) {
    const scopeSel = h("select", { title: "Phạm vi tài liệu" },
      h("option", { value: "" }, "Tất cả tài liệu tôi được xem"),
      ...state.departments.map((d) => h("option", { value: d.id }, d.name)));
    scopeSel.value = store.get("scope", "");
    scopeSel.onchange = () => store.set("scope", scopeSel.value);
    const agentChk = h("input", { type: "checkbox" });
    agentChk.checked = store.get("agent", true);
    agentChk.onchange = () => store.set("agent", agentChk.checked);

    const inner = h("div", { class: "messages-inner" });
    const messagesEl = h("div", { class: "messages" }, inner);
    const ta = h("textarea", { rows: 1, placeholder: "Hỏi về quy trình, quy định, biểu mẫu… (Enter để gửi, Shift+Enter xuống dòng)", "aria-label": "Nội dung câu hỏi" });
    const sendBtn = h("button", { class: "send-btn", title: "Gửi", disabled: true }, icon("send"));
    const panel = h("aside", { class: "panel hidden" });
    const chatEl = h("div", { class: "chat" },
      h("div", { class: "chat-col" },
        messagesEl,
        h("div", { class: "composer-wrap" },
          h("div", { class: "composer" }, ta,
            h("div", { class: "composer-bar" }, scopeSel,
              h("label", { class: "toggle", title: "Bật: agent tự lập kế hoạch và dùng nhiều công cụ (tìm, grep, đọc). Tắt: RAG nhanh 1 bước." }, agentChk, "Agent"),
              sendBtn)),
          h("div", { class: "disclaimer" }, "Câu trả lời do AI tạo dựa trên tài liệu nội bộ — hãy kiểm tra nguồn trích dẫn."))),
      panel);

    const title = sessionId ? (state.sessions.find((s) => s.id === sessionId)?.title || "Cuộc trò chuyện") : "Cuộc trò chuyện mới";
    const titleEl = topbar(title);
    mainEl.replaceChildren(titleEl, h("div", { class: "content" }, chatEl));

    chatCtx = { sessionId, inner, messagesEl, ta, sendBtn, panel, chatEl, scopeSel, agentChk, titleEl, sources: {}, stick: true };
    messagesEl.addEventListener("scroll", () => {
      chatCtx.stick = messagesEl.scrollHeight - messagesEl.scrollTop - messagesEl.clientHeight < 80;
    });
    const autosize = () => { ta.style.height = "auto"; ta.style.height = Math.min(ta.scrollHeight, 220) + "px"; sendBtn.disabled = !ta.value.trim() && !state.streaming; };
    ta.addEventListener("input", autosize);
    ta.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); if (!state.streaming) send(); }
    });
    sendBtn.onclick = () => (state.streaming ? stop() : send());
    inner.addEventListener("click", onCiteClick);
    updateNav();

    if (!sessionId) {
      inner.replaceChildren(zeroState());
    } else {
      inner.replaceChildren(h("div", { class: "empty" }, h("span", { class: "spinner" })));
      try {
        const r = await api(`/bff/rt/chat-sessions/${encodeURIComponent(sessionId)}/messages`);
        inner.replaceChildren();
        for (const m of r.items) {
          if (m.role === "user") inner.append(userBubble(textOf(m.parts)));
          else inner.append(assistantFromParts(m.parts, m.metadata).el);
        }
        if (!r.items.length) inner.append(zeroState());
        scrollBottom(true);
      } catch (ex) {
        inner.replaceChildren(h("div", { class: "empty" }, ex.status === 404 ? "Không tìm thấy cuộc trò chuyện." : ex.message));
      }
    }
    ta.focus();
  }

  function zeroState() {
    const name = (state.user?.name || "").split(" ").slice(-1)[0];
    return h("div", { class: "zero" },
      h("div", { class: "brand-logo", style: "width:48px;height:48px;margin:0 auto;font-size:20px;border-radius:13px" }, "A"),
      h("h2", {}, `Xin chào${name ? ", " + name : ""}!`),
      h("p", { class: "muted" }, "Tôi trả lời dựa trên tài liệu nội bộ bạn được phép xem, kèm trích dẫn nguồn [D1], [D2]…"),
      h("div", { class: "suggestions" }, ...SUGGESTIONS.map(([t, q]) => h("button", { class: "suggestion", type: "button", onclick: () => { chatCtx.ta.value = q; send(); } }, h("b", {}, t), h("span", {}, q)))));
  }

  const textOf = (parts) => (parts || []).filter((p) => p.type === "text").map((p) => p.text).join("\n");
  const userBubble = (text) => h("div", { class: "msg-user" }, text);

  function scrollBottom(force) {
    const m = chatCtx?.messagesEl;
    if (m && (force || chatCtx.stick)) m.scrollTop = m.scrollHeight;
  }

  /** Assistant message view with incremental update methods. */
  function assistantView() {
    const status = h("div", { class: "status-line" }, h("span", { class: "spinner" }), h("span", {}, "Đang suy nghĩ…"));
    const plan = h("div", { class: "plan hidden" });
    const tools = h("div", { class: "tool-chips hidden" });
    const reasoningText = h("div", { class: "reasoning-text" });
    const reasoning = h("details", { class: "reasoning hidden" }, h("summary", {}, "Quá trình suy luận"), reasoningText);
    const answer = h("div", { class: "answer caret" });
    const sources = h("div", { class: "sources hidden" });
    const meta = h("div", { class: "msg-meta hidden" });
    const body = h("div", { class: "body" }, status, plan, tools, reasoning, answer, sources, meta);
    const el = h("div", { class: "msg-ai" }, h("div", { class: "ai-avatar" }, "AI"), body);
    let text = "";
    let raf = 0;
    const srcList = [];
    const toolMap = {};
    const v = {
      el,
      setStatus(label) { status.classList.remove("hidden"); status.lastChild.textContent = label; },
      hideStatus() { status.classList.add("hidden"); },
      setPlan(steps) {
        if (!steps?.length) return;
        plan.replaceChildren(h("b", {}, "Kế hoạch"), h("ol", {}, ...steps.map((s) => h("li", {}, s))));
        plan.classList.remove("hidden");
      },
      toolStart(id, name, input) {
        const labels = { search_knowledge: "Tìm tài liệu", find_documents: "Tìm file", grep_documents: "Tìm chính xác", read_document: "Đọc tài liệu" };
        const q = input?.query || input?.name || input?.pattern || "";
        const chip = h("span", { class: "tool-chip", title: q }, `${labels[name] || name}${q ? ": " + (q.length > 40 ? q.slice(0, 40) + "…" : q) : ""}`);
        toolMap[id] = chip; tools.append(chip); tools.classList.remove("hidden");
      },
      toolEnd(id, ok, summary) {
        const c = toolMap[id]; if (!c) return;
        c.classList.add(ok ? "ok" : "err");
        if (summary) c.title = summary;
      },
      reasoning(delta) { reasoning.classList.remove("hidden"); reasoningText.textContent += delta; },
      text(delta) {
        text += delta;
        if (!raf) raf = requestAnimationFrame(() => { raf = 0; answer.innerHTML = window.Markdown.render(text); scrollBottom(); });
      },
      source(part) {
        srcList.push(part);
        chatCtx && (chatCtx.sources[part.sourceId] = part);
        sources.classList.remove("hidden");
        const m = part.providerMetadata?.aits || {};
        sources.append(h("button", { class: "source-chip", type: "button", "data-cite": part.sourceId, title: m.section || part.title },
          h("b", {}, part.sourceId), h("span", {}, part.title + (m.section ? " › " + m.section.split(" › ").slice(-1)[0] : ""))));
      },
      invalidCitations(ids) {
        ids.forEach((id) => answer.querySelectorAll(`.cite[data-cite="${id}"]`).forEach((b) => { b.classList.add("invalid"); b.title = "Trích dẫn không có trong nguồn đã đọc"; }));
        meta.classList.remove("hidden");
        meta.append(h("span", { class: "badge warn" }, "⚠ có trích dẫn không hợp lệ"));
      },
      error(msg) { answer.classList.remove("caret"); body.append(h("div", { class: "msg-error" }, msg)); },
      done(metadata) {
        cancelAnimationFrame(raf); raf = 0;
        answer.classList.remove("caret");
        answer.innerHTML = window.Markdown.render(text);
        status.classList.add("hidden");
        // mark citations whose source wasn't returned (e.g. history without sources)
        answer.querySelectorAll(".cite").forEach((b) => { if (!srcList.find((s) => s.sourceId === b.dataset.cite)) b.classList.add("muted"); });
        const u = metadata?.usage;
        if (u || metadata?.finishReason === "cancelled") {
          meta.classList.remove("hidden");
          if (metadata?.finishReason === "cancelled") meta.append(h("span", { class: "badge" }, "Đã dừng"));
          if (u) meta.append(h("span", {}, `${u.totalTokens} tokens · ${u.model || ""}`));
        }
        if (!text && !body.querySelector(".msg-error")) answer.innerHTML = '<p class="muted">(không có nội dung)</p>';
      },
    };
    return v;
  }

  function assistantFromParts(parts, metadata) {
    const v = assistantView();
    v.hideStatus();
    for (const p of parts || []) {
      if (p.type === "text") v.text(p.text);
      else if (p.type === "reasoning") v.reasoning(p.text);
      else if (p.type === "data-plan") v.setPlan(p.data?.steps);
      else if (p.type === "source-document" || p.type === "source-url") v.source(p);
      else if (p.type?.startsWith("tool-")) { v.toolStart(p.toolCallId, p.type.slice(5), p.input); v.toolEnd(p.toolCallId, p.output?.ok !== false, p.output?.summary); }
    }
    if (metadata?.error && !textOf(parts)) v.error(metadata.error);
    v.done(metadata);
    return v;
  }

  async function* sseEvents(res) {
    const reader = res.body.getReader();
    const dec = new TextDecoder();
    let buf = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      buf += dec.decode(value, { stream: true });
      let idx;
      while ((idx = buf.indexOf("\n\n")) >= 0) {
        const frame = buf.slice(0, idx);
        buf = buf.slice(idx + 2);
        const data = frame.split("\n").filter((l) => l.startsWith("data:")).map((l) => l.slice(5).trimStart()).join("\n");
        if (!data) continue;
        if (data === "[DONE]") return;
        try { yield JSON.parse(data); } catch (_) {}
      }
    }
  }

  function setStreaming(on) {
    const c = chatCtx;
    if (!c) return;
    c.sendBtn.classList.toggle("stop", on);
    c.sendBtn.replaceChildren(icon(on ? "stop" : "send"));
    c.sendBtn.title = on ? "Dừng" : "Gửi";
    c.sendBtn.disabled = !on && !c.ta.value.trim();
  }

  async function send() {
    const c = chatCtx;
    const text = c.ta.value.trim();
    if (!text || state.streaming) return;
    c.ta.value = ""; c.ta.style.height = "auto";
    if (c.inner.querySelector(".zero")) c.inner.replaceChildren();
    c.inner.append(userBubble(text));
    const view = assistantView();
    c.inner.append(view.el);
    c.stick = true;
    scrollBottom(true);

    const controller = new AbortController();
    state.streaming = { sessionId: c.sessionId, controller };
    setStreaming(true);
    let metadata = null;
    try {
      const res = await api("/bff/rt/chat", {
        method: "POST", raw: true, signal: controller.signal,
        body: {
          sessionId: c.sessionId || undefined,
          departmentId: c.scopeSel.value || undefined,
          agentEnabled: c.agentChk.checked,
          message: { role: "user", parts: [{ type: "text", text }] },
        },
      });
      if (res.status === 401) { go("#/signin"); return; }
      if (!res.ok) { const e = await res.json().catch(() => ({})); throw new Error(e.error || `Lỗi ${res.status}`); }
      for await (const ev of sseEvents(res)) {
        switch (ev.type) {
          case "data-session":
            if (!c.sessionId) {
              c.sessionId = ev.data.sessionId;
              state.streaming.sessionId = c.sessionId;
              history.replaceState(null, "", `#/chat/${encodeURIComponent(c.sessionId)}`);
            }
            break;
          case "data-status": view.setStatus(ev.data.label); break;
          case "data-plan": view.setPlan(ev.data.steps); break;
          case "data-title":
            c.titleEl.querySelector("h1").textContent = ev.data.title;
            refreshSessions();
            break;
          case "data-verification": view.invalidCitations(ev.data.invalid_citations || []); break;
          case "tool-input-available": view.toolStart(ev.toolCallId, ev.toolName, ev.input); break;
          case "tool-output-available": view.toolEnd(ev.toolCallId, ev.output?.ok !== false, ev.output?.summary); break;
          case "tool-output-error": view.toolEnd(ev.toolCallId, false, ev.errorText); break;
          case "reasoning-delta": view.reasoning(ev.delta); break;
          case "text-delta": view.hideStatus(); view.text(ev.delta); break;
          case "source-document": case "source-url": view.source(ev); break;
          case "error": view.error(ev.errorText); break;
          case "finish": metadata = ev.messageMetadata; break;
        }
      }
    } catch (ex) {
      if (ex.name !== "AbortError") view.error(ex.message || "Mất kết nối");
    } finally {
      view.done(metadata);
      state.streaming = null;
      setStreaming(false);
      refreshSessions();
    }
  }

  async function stop() {
    const s = state.streaming;
    if (!s) return;
    if (s.sessionId) {
      try { await api(`/bff/rt/chat/${encodeURIComponent(s.sessionId)}/stop`, { method: "POST" }); } catch (_) {}
    } else {
      s.controller.abort();
    }
  }

  // citation panel
  function onCiteClick(e) {
    const b = e.target.closest("[data-cite]");
    if (!b) return;
    const msg = b.closest(".msg-ai");
    // sources for this message
    const chips = [...(msg?.querySelectorAll(".source-chip") || [])].map((x) => x.dataset.cite);
    const all = chips.map((id) => chatCtx.sources[id]).filter(Boolean);
    openPanel(all.length ? all : Object.values(chatCtx.sources), b.dataset.cite);
  }

  function openPanel(sources, focusId) {
    const c = chatCtx;
    c.chatEl.classList.add("with-panel");
    c.panel.classList.remove("hidden");
    const body = h("div", { class: "panel-body" });
    for (const s of sources) {
      const m = s.providerMetadata?.aits || {};
      const card = h("div", { class: "panel-source" + (s.sourceId === focusId ? " focus" : ""), id: "src-" + s.sourceId },
        h("div", { class: "row" }, h("span", { class: "cite" }, s.sourceId), h("b", { class: "grow", style: "min-width:0;overflow:hidden;text-overflow:ellipsis" }, s.title)),
        h("div", { class: "loc" }, [m.section, m.page ? `tr. ${m.page}` : null, m.tenantId ? `kho: ${m.tenantId}` : null].filter(Boolean).join(" · ")),
        h("div", { class: "snippet" }, m.snippet || ""),
        m.mediaId ? h("div", { style: "margin-top:8px" }, h("button", { class: "btn sm", onclick: () => openDocument(m.mediaId, s.title, m.section) }, icon("book"), "Xem toàn văn")) : null);
      body.append(card);
    }
    if (!sources.length) body.append(h("div", { class: "empty" }, "Không có nguồn cho câu trả lời này."));
    c.panel.replaceChildren(
      h("div", { class: "panel-head" }, h("b", {}, `Nguồn trích dẫn (${sources.length})`),
        h("button", { class: "icon-btn", title: "Đóng", onclick: () => { c.chatEl.classList.remove("with-panel"); c.panel.classList.add("hidden"); } }, icon("x"))),
      body);
    const f = body.querySelector(".focus");
    if (f) f.scrollIntoView({ block: "nearest" });
  }

  async function openDocument(mediaId, title, section) {
    const bodyEl = h("div", { class: "modal-body doc" }, h("span", { class: "spinner" }));
    const back = h("div", { class: "modal-back", onclick: (e) => { if (e.target === back) back.remove(); } },
      h("div", { class: "modal", role: "dialog", "aria-label": title },
        h("div", { class: "modal-head" }, h("h3", {}, title), h("button", { class: "icon-btn", onclick: () => back.remove() }, icon("x"))),
        bodyEl));
    document.body.append(back);
    try {
      const r = await api(`/bff/api/documents/${encodeURIComponent(mediaId)}/content`);
      bodyEl.classList.remove("doc");
      bodyEl.innerHTML = window.Markdown.render(r.text || "");
      bodyEl.classList.add("answer");
      if (section) {
        const leaf = section.split(" › ").slice(-1)[0];
        const target = [...bodyEl.querySelectorAll("h2,h3,h4")].find((x) => x.textContent.includes(leaf));
        if (target) { target.style.background = "var(--accent-2)"; target.scrollIntoView({ block: "center" }); }
      }
    } catch (ex) {
      bodyEl.textContent = ex.status === 404 ? "Bạn không có quyền xem tài liệu này hoặc tài liệu không còn tồn tại." : ex.message;
    }
  }

  // ───────────────────────── L4: departments ─────────────────────────
  async function renderDepartments() {
    const list = h("div", { class: "cards" }, h("div", { class: "empty" }, h("span", { class: "spinner" })));
    const nameIn = h("input", { class: "input", placeholder: "Tên phòng ban, ví dụ: Phòng Kế toán", required: true });
    const descIn = h("input", { class: "input", placeholder: "Mô tả ngắn (tuỳ chọn)" });
    const form = h("form", { class: "card hidden", style: "margin-bottom:16px", onsubmit: async (e) => {
      e.preventDefault();
      try {
        const d = await api("/bff/api/departments", { method: "POST", body: { name: nameIn.value, description: descIn.value } });
        await loadSession();
        toast("Đã tạo phòng ban");
        go(`#/departments/${encodeURIComponent(d.id)}`);
      } catch (ex) { toast(ex.message, "err"); }
    } },
      h("h3", {}, "Tạo phòng ban mới"),
      h("p", { class: "muted small", style: "margin-top:0" }, "Bạn sẽ là owner: tải tài liệu, duyệt và mời thành viên."),
      h("label", { class: "field" }, "Tên", nameIn), h("label", { class: "field" }, "Mô tả", descIn),
      h("div", { class: "row" }, h("button", { class: "btn primary", type: "submit" }, "Tạo"), h("button", { class: "btn ghost", type: "button", onclick: () => form.classList.add("hidden") }, "Huỷ")));
    mainEl.replaceChildren(topbar("Phòng ban & tài liệu"), h("div", { class: "content" }, h("div", { class: "page" },
      h("div", { class: "page-head" }, h("div", {}, h("h2", {}, "Phòng ban"), h("div", { class: "muted" }, "Mỗi phòng ban là một kho tài liệu riêng; chỉ thành viên mới hỏi đáp được tài liệu của phòng.")),
        h("button", { class: "btn primary", onclick: () => { form.classList.remove("hidden"); nameIn.focus(); } }, icon("plus"), "Tạo phòng ban")),
      form, list)));
    updateNav();
    try {
      const r = await api("/bff/api/departments");
      if (!r.items.length) return list.replaceChildren(h("div", { class: "empty" }, "Bạn chưa thuộc phòng ban nào."));
      list.replaceChildren(...r.items.map((d) => h("div", { class: "card link", onclick: () => go(`#/departments/${encodeURIComponent(d.id)}`) },
        h("div", { class: "row" }, h("h3", { class: "grow" }, d.name), h("span", { class: "badge" + (d.my_role === "owner" ? " info" : "") }, d.my_role === "owner" ? "Owner" : "Thành viên")),
        h("div", { class: "muted small" }, d.description || "—"),
        h("div", { class: "stats" }, h("span", {}, `👥 ${d.member_count} thành viên`), h("span", {}, `📄 ${d.document_count} tài liệu`), d.pending_count ? h("span", { class: "badge warn" }, `${d.pending_count} chờ duyệt`) : null))));
    } catch (ex) { list.replaceChildren(h("div", { class: "empty" }, ex.message)); }
  }

  let pollTimer = null;

  async function renderDepartment(id, tab) {
    clearTimeout(pollTimer);
    let info;
    try { info = await api(`/bff/api/departments/${encodeURIComponent(id)}`); }
    catch (ex) { mainEl.replaceChildren(topbar("Phòng ban"), h("div", { class: "content" }, h("div", { class: "empty" }, ex.status === 404 ? "Không tìm thấy phòng ban hoặc bạn không phải thành viên." : ex.message))); return; }
    const d = info.department;
    const isOwner = info.my_role === "owner";
    const tabBody = h("div");
    const tabs = [["documents", "Tài liệu"], ["members", "Thành viên"], ["overview", "Tổng quan"]];
    const tabBar = h("div", { class: "subtabs" }, ...tabs.map(([k, label]) => h("button", { class: k === tab ? "active" : "", onclick: () => go(`#/departments/${encodeURIComponent(id)}/${k}`) }, label)));
    mainEl.replaceChildren(
      topbar(d.name, h("button", { class: "btn sm", onclick: () => { store.set("scope", d.id); go("#/chat"); } }, icon("chat"), "Hỏi kho tài liệu phòng này")),
      h("div", { class: "content" }, h("div", { class: "page" },
        h("div", { class: "page-head" }, h("div", {}, h("h2", {}, d.name), h("div", { class: "muted" }, d.description || "")), h("span", { class: "badge" + (isOwner ? " info" : "") }, isOwner ? "Bạn là owner" : "Thành viên")),
        tabBar, tabBody)));
    updateNav();
    if (tab === "members") return renderMembers(id, isOwner, tabBody);
    if (tab === "overview") return renderOverview(id, d, tabBody);
    return renderDocuments(id, isOwner, tabBody);
  }

  function indexBadge(doc) {
    if (doc.status === "PENDING_APPROVAL") return h("span", { class: "badge warn" }, "Chờ duyệt");
    if (doc.status === "REJECTED") return h("span", { class: "badge err", title: doc.reject_reason || "" }, "Bị từ chối");
    const s = doc.index_state;
    if (s === "DONE") return h("span", { class: "badge ok" }, `Sẵn sàng${doc.chunk_count ? ` · ${doc.chunk_count} đoạn` : ""}`);
    if (s === "FAILED") return h("span", { class: "badge err", title: doc.index_error || "" }, "Lỗi index");
    if (s === "PENDING" || s === "PROCESSING") return h("span", { class: "badge info" }, h("span", { class: "spinner", style: "width:10px;height:10px" }), "Đang xử lý");
    return h("span", { class: "badge" }, s || "—");
  }

  async function renderDocuments(id, isOwner, root) {
    const fileIn = h("input", { type: "file", multiple: true, class: "hidden", accept: ".pdf,.docx,.xlsx,.pptx,.csv,.html,.htm,.md,.txt,.json" });
    const filter = h("input", { class: "input", placeholder: "Lọc theo tên…", style: "max-width:280px" });
    const tableWrap = h("div", { class: "table-wrap" }, h("div", { class: "empty" }, h("span", { class: "spinner" })));
    const drop = h("div", { class: "dropzone", onclick: () => fileIn.click() },
      icon("upload"), h("div", { style: "margin-top:6px" }, h("b", {}, "Kéo thả file vào đây"), " hoặc bấm để chọn"),
      h("div", { class: "small muted" }, "PDF (có lớp chữ), DOCX, XLSX, PPTX, HTML, MD, TXT, CSV · " + (isOwner ? "owner tải lên sẽ được publish ngay" : "tài liệu sẽ chờ owner duyệt")));
    ["dragenter", "dragover"].forEach((ev) => drop.addEventListener(ev, (e) => { e.preventDefault(); drop.classList.add("over"); }));
    ["dragleave", "drop"].forEach((ev) => drop.addEventListener(ev, (e) => { e.preventDefault(); drop.classList.remove("over"); }));
    drop.addEventListener("drop", (e) => upload(e.dataTransfer.files));
    fileIn.onchange = () => upload(fileIn.files);
    root.replaceChildren(drop, fileIn, h("div", { class: "row", style: "margin-bottom:12px" }, filter, h("span", { class: "grow" }), h("button", { class: "btn sm", onclick: load }, "Làm mới")), tableWrap);

    let docs = [];
    async function upload(files) {
      if (!files?.length) return;
      const fd = new FormData();
      for (const f of files) fd.append("file", f, f.name);
      drop.classList.add("over");
      try {
        await api(`/bff/api/departments/${encodeURIComponent(id)}/documents`, { method: "POST", body: fd });
        toast(`Đã tải lên ${files.length} file`);
        load();
      } catch (ex) { toast(ex.message, "err"); } finally { drop.classList.remove("over"); fileIn.value = ""; }
    }
    async function act(fn, okMsg) { try { await fn(); if (okMsg) toast(okMsg); load(); } catch (ex) { toast(ex.message, "err"); } }

    function draw() {
      const q = filter.value.trim().toLowerCase();
      const rows = docs.filter((d) => !q || (d.file_name || "").toLowerCase().includes(q));
      if (!rows.length) return tableWrap.replaceChildren(h("div", { class: "empty" }, docs.length ? "Không có tài liệu khớp bộ lọc." : "Chưa có tài liệu. Tải file lên để bắt đầu."));
      tableWrap.replaceChildren(h("table", { class: "data" },
        h("thead", {}, h("tr", {}, h("th", {}, "Tên file"), h("th", {}, "Kích thước"), h("th", {}, "Trạng thái"), h("th", {}, "Ngày"), h("th", {}, ""))),
        h("tbody", {}, ...rows.map((d) => h("tr", {},
          h("td", {}, h("div", { style: "font-weight:500" }, d.file_name), d.path ? h("div", { class: "small muted" }, d.path) : null, d.reject_reason ? h("div", { class: "small", style: "color:var(--err)" }, "Lý do: " + d.reject_reason) : null, d.index_error ? h("div", { class: "small", style: "color:var(--err)" }, d.index_error) : null),
          h("td", { class: "muted" }, fmtSize(d.size_bytes)),
          h("td", {}, indexBadge(d)),
          h("td", { class: "muted small" }, fmtDate(d.created_at)),
          h("td", { class: "actions" },
            d.index_state === "DONE" ? h("button", { class: "btn sm ghost", onclick: () => openDocument(d.id, d.file_name) }, "Xem") : null,
            isOwner && d.status === "PENDING_APPROVAL" ? h("button", { class: "btn sm", onclick: () => act(() => api(`/bff/api/documents/${d.id}/publish`, { method: "POST" }), "Đã publish") }, "Publish") : null,
            isOwner && d.status === "PENDING_APPROVAL" ? h("button", { class: "btn sm ghost danger", onclick: () => { const r = prompt("Lý do từ chối:"); if (r) act(() => api(`/bff/api/documents/${d.id}/reject`, { method: "POST", body: { reason: r } }), "Đã từ chối"); } }, "Từ chối") : null,
            isOwner && !d.external && d.index_state === "FAILED" ? h("button", { class: "btn sm", onclick: () => act(() => api(`/bff/api/documents/${d.id}/reindex`, { method: "POST" }), "Đang index lại") }, "Thử lại") : null,
            !d.external ? h("button", { class: "icon-btn", title: "Xoá", onclick: () => { if (confirm(`Xoá "${d.file_name}"? Tài liệu sẽ bị gỡ khỏi kho RAG.`)) act(() => api(`/bff/api/documents/${d.id}`, { method: "DELETE" }), "Đã xoá"); } }, icon("trash")) : null))))));
    }
    filter.oninput = draw;

    async function load() {
      clearTimeout(pollTimer);
      try {
        const r = await api(`/bff/api/departments/${encodeURIComponent(id)}/documents`);
        docs = r.items || [];
        draw();
        if (docs.some((d) => d.index_state === "PENDING" || d.index_state === "PROCESSING") && location.hash.includes(encodeURIComponent(id))) {
          pollTimer = setTimeout(load, 2500);
        }
      } catch (ex) { tableWrap.replaceChildren(h("div", { class: "empty" }, ex.message)); }
    }
    load();
  }

  async function renderMembers(id, isOwner, root) {
    const email = h("input", { class: "input", type: "email", placeholder: "email@congty.vn", required: true, style: "max-width:300px" });
    const role = h("select", { class: "input", style: "max-width:150px" }, h("option", { value: "member" }, "Thành viên"), h("option", { value: "owner" }, "Owner"));
    const list = h("div", { class: "table-wrap" }, h("div", { class: "empty" }, h("span", { class: "spinner" })));
    const form = isOwner ? h("form", { class: "row", style: "margin-bottom:14px", onsubmit: async (e) => {
      e.preventDefault();
      try { await api(`/bff/api/departments/${encodeURIComponent(id)}/members`, { method: "POST", body: { email: email.value, role: role.value } }); email.value = ""; toast("Đã thêm thành viên"); load(); }
      catch (ex) { toast(ex.message, "err"); }
    } }, email, role, h("button", { class: "btn primary", type: "submit" }, "Mời")) : null;
    root.replaceChildren(...[form, list].filter(Boolean));
    async function load() {
      try {
        const r = await api(`/bff/api/departments/${encodeURIComponent(id)}/members`);
        list.replaceChildren(h("table", { class: "data" },
          h("thead", {}, h("tr", {}, h("th", {}, "Thành viên"), h("th", {}, "Vai trò"), h("th", {}, "Tham gia"), h("th", {}, ""))),
          h("tbody", {}, ...r.items.map((m) => h("tr", {},
            h("td", {}, h("div", { class: "row", style: "flex-wrap:nowrap" }, h("div", { class: "avatar" }, initials(m.name)), h("div", {}, h("div", { style: "font-weight:500" }, m.name), h("div", { class: "small muted" }, m.email)))),
            h("td", {}, h("span", { class: "badge" + (m.role === "owner" ? " info" : "") }, m.role === "owner" ? "Owner" : "Thành viên")),
            h("td", { class: "muted small" }, fmtDate(m.joined_at)),
            h("td", { class: "actions" }, isOwner && m.user_id !== state.user.id ? h("button", { class: "icon-btn", title: "Xoá khỏi phòng ban", onclick: async () => {
              if (!confirm(`Xoá ${m.name} khỏi phòng ban?`)) return;
              try { await api(`/bff/api/departments/${encodeURIComponent(id)}/members/${m.user_id}`, { method: "DELETE" }); load(); } catch (ex) { toast(ex.message, "err"); }
            } }, icon("trash")) : null))))));
      } catch (ex) { list.replaceChildren(h("div", { class: "empty" }, ex.message)); }
    }
    load();
  }

  async function renderOverview(id, d, root) {
    root.replaceChildren(h("div", { class: "empty" }, h("span", { class: "spinner" })));
    try {
      const [docs, members] = await Promise.all([api(`/bff/api/departments/${encodeURIComponent(id)}/documents`), api(`/bff/api/departments/${encodeURIComponent(id)}/members`)]);
      const items = docs.items || [];
      const ready = items.filter((x) => x.index_state === "DONE").length;
      const pending = items.filter((x) => x.status === "PENDING_APPROVAL").length;
      const stat = (n, label) => h("div", { class: "card" }, h("div", { style: "font-size:26px;font-weight:700" }, n), h("div", { class: "muted" }, label));
      root.replaceChildren(
        h("div", { class: "cards", style: "margin-bottom:16px" }, stat(items.length, "Tài liệu"), stat(ready, "Sẵn sàng hỏi đáp"), stat(pending, "Chờ duyệt"), stat(members.items.length, "Thành viên")),
        h("div", { class: "card" }, h("h3", {}, "Tài liệu gần đây"),
          items.length ? h("ul", {}, ...items.slice(-5).reverse().map((x) => h("li", {}, x.file_name, " ", indexBadge(x)))) : h("div", { class: "muted" }, "Chưa có tài liệu.")));
    } catch (ex) { root.replaceChildren(h("div", { class: "empty" }, ex.message)); }
  }

  // ───────────────────────── boot ─────────────────────────
  route();
})();
