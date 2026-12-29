// The Rust controller owns all actions and all rendered fragments. Only
// ephemeral editor state and native DOM interactions live in this view.
(() => {
  "use strict";
  const $ = id => document.getElementById(id);
  const post = (action, value) => window.ipc.postMessage(JSON.stringify({ action, value }));
  const parts = new Map();
  let busy = false;
  let sending = false;
  let generation;
  let connected;
  let composing = false;
  let project = false;
  let ticket = 0;
  let pending = false;
  let selected = 0;
  let mention = null;

  function clearFiles() {
    ticket++;
    pending = false;
    mention = null;
    $("picker").hidden = true;
    $("picker").replaceChildren();
  }

  function lookup() {
    clearFiles();
    if (!project || composing || busy) return;
    const field = $("prompt");
    const prefix = field.value.slice(0, field.selectionStart);
    const match = /(?:^|\s)@([^"\s@]*)$/u.exec(prefix);
    if (!match) return;
    const query = match[1];
    mention = { from: prefix.length - query.length, to: prefix.length };
    const request = ticket;
    pending = true;
    setTimeout(() => { if (request === ticket) post("files", { query, ticket }); }, 45);
  }

  function showFiles(data) {
    if (ticket !== data.ticket || !mention) return;
    pending = false;
    const panel = $("picker");
    panel.replaceChildren();
    panel.hidden = !data.paths.length && !data.error;
    if (panel.hidden) return;
    selected = 0;
    const title = document.createElement("small");
    title.textContent = data.error || "项目文件    ↑↓ 选择    ↵ 插入";
    panel.append(title);
    for (const path of data.paths) {
      const item = document.createElement("button");
      item.type = "button";
      item.dataset.do = "file";
      item.dataset.value = path;
      item.setAttribute("role", "option");
      item.className = "cut";
      item.textContent = path;
      item.title = path;
      panel.append(item);
    }
    cycleFiles(0);
    panel.scrollTop = 0;
  }

  function cycleFiles(by) {
    const entries = $("picker").querySelectorAll("button");
    if (!entries.length) return;
    selected = (selected + by + entries.length) % entries.length;
    entries.forEach((e, i) => e.setAttribute("aria-selected", i === selected));
    entries[selected].scrollIntoView({ block: "nearest" });
  }

  function insertFile(path) {
    if (!mention || !path) return;
    const edit = $("prompt");
    const text = /\s/u.test(path) ? '"' + path + '"' : path;
    edit.setRangeText(text + " ", mention.from, mention.to, "end");
    clearFiles();
    resize();
    focus();
  }

  function resize() {
    const edit = $("prompt");
    edit.style.height = "auto";
    edit.style.height = Math.min(180, edit.scrollHeight) + "px";
    const send = document.querySelector('[data-do="send"]');
    if (send) send.disabled = !edit.value.trim() || sending;
  }

  function focus() {
    const choices = $("modal").querySelector(".choices");
    if (choices) {
      (choices.querySelector('[aria-pressed="true"]') || choices.querySelector("button"))?.focus();
    } else if ($("api")) {
      $("service").focus();
    } else if ($("command")) {
      $("command").focus();
    } else if ($("modal").querySelector('[data-do="approve"],[data-do="publish"],[data-do="restart"],[data-do="runDemo"]')) {
      $("modal").querySelector('.secondary').focus();
    } else if ($("modal").firstChild) {
      $("modal").querySelector("input, .primary, .option, .secondary, button")?.focus();
    } else if (connected) {
      $("prompt").focus({ preventScroll: true });
    }
  }

  function render(data) {
    if ("ticket" in data) return showFiles(data);
    const stream = $("stream");
    const pinned = stream.scrollTop + stream.clientHeight >= stream.scrollHeight - 65;
    if ("delta" in data) {
      const partial = $("partial");
      if (partial.lastChild) partial.lastChild.appendData(data.delta);
      else partial.append(document.createTextNode(data.delta));
    } else if ("row" in data) {
      $("partial").textContent = "";
      // Only Rust-rendered, escaped message fragments come through this channel.
      $("transcript").insertAdjacentHTML("beforeend", data.row);
      parts.set("transcript", (parts.get("transcript") || "") + data.row);
    } else if (!data.parts) {
      $("status").textContent = data.status || "";
    } else {
      clearFiles();
      project = data.project;
      if (generation === undefined) {
        $("theme").value = data.appearance.theme;
        document.body.dataset.theme = data.appearance.theme;
        document.body.classList.toggle("collapsed", data.appearance.collapsed);
      }
      const fresh = generation !== data.generation;
      const changed = connected !== data.connected;
      const modal = data.parts.modal !== parts.get("modal");
      if (fresh || (sending && data.status)) $("prompt").value = "";
      const sent = sending && data.status;
      sending = false;
      generation = data.generation;
      connected = data.connected;
      busy = !!data.status;
      for (const [id, html] of Object.entries(data.parts)) {
        if (html === parts.get(id) && !(fresh && id === "transcript")) continue;
        const target = $(id);
        const open = fresh ? [] : Array.from(target.querySelectorAll("details"), node => node.open);
        target.innerHTML = html;
        target.querySelectorAll("details").forEach((node, index) => {
          if (index < open.length) node.open = open[index];
        });
        parts.set(id, html);
      }
      $("partial").textContent = "";
      $("status").textContent = data.status || "";
      $("prompt").placeholder = data.project ? "询问项目中的代码，输入 @ 引用文件" : "想一起做点什么？";
      document.body.classList.toggle("example", !!data.example);
      document.body.classList.toggle("empty", data.empty);
      document.body.classList.toggle("connected", connected);
      document.body.classList.toggle("busy", busy);
      document.body.classList.add("ready");
      for (const node of [$("side"), document.querySelector("main")]) {
        node.inert = !!data.parts.modal;
      }
      if ($("api")) {
        $("api").querySelectorAll("input,select,button").forEach(node => {
          node.disabled = busy && node.dataset.do !== "stop";
        });
        if (data.models?.length) {
          const list = $("catalog");
          list.replaceChildren(...data.models.map(name => new Option(name, name)));
          list.hidden = false;
          if (data.models.includes($("model").value)) list.value = $("model").value;
          else $("model").value = list.value;
          list.focus();
        }
      }
      resize();
      if (fresh || modal || changed || sent) focus();
      if (fresh || sent) stream.scrollTop = stream.scrollHeight;
    }
    if (pinned) stream.scrollTop = stream.scrollHeight;
  }

  function send() {
    const message = $("prompt").value;
    if (busy || sending || !message.trim() || !connected || composing) return;
    sending = true;
    resize();
    post("send", message);
  }

  function copy(button) {
    const source = button.closest(".snippet")?.querySelector("code");
    const text = source ? source.textContent : button.closest("article").querySelector(".answer").innerText;
    const active = document.activeElement;
    const field = document.createElement("textarea");
    field.value = text;
    field.style.position = "fixed";
    field.style.opacity = "0";
    document.body.append(field);
    field.select();
    const copied = document.execCommand("copy");
    field.remove();
    active?.focus({ preventScroll: true });
    button.dataset.feedback = copied ? "已复制" : "请选中后按 ⌘C";
    setTimeout(() => { delete button.dataset.feedback; }, 1500);
  }

  function saveAppearance() {
    const theme = $("theme").value;
    document.body.dataset.theme = theme;
    post("appearance", { theme, collapsed: document.body.classList.contains("collapsed") });
    resize();
  }

  function toggleSidebar() {
    document.body.classList.toggle("collapsed");
    saveAppearance();
  }

  function click(e) {
    if (!e.target.closest("#picker, #prompt")) clearFiles();
    const button = e.target.closest("button[data-do]");
    if (!button) {
      if (e.target.classList.contains("scrim") && !busy) post("dismiss");
      return;
    }
    const { do: action, value } = button.dataset;
    switch (action) {
      case "file": return insertFile(value);
      case "attach": {
        if (busy) return;
        const edit = $("prompt");
        const prefix = edit.value.slice(0, edit.selectionStart);
        edit.setRangeText(prefix && !/\s$/u.test(prefix) ? " @" : "@", edit.selectionStart, edit.selectionEnd, "end");
        resize();
        focus();
        return lookup();
      }
      case "collapse": return toggleSidebar();
      case "focus": return focus();
      case "fill":
        $("prompt").value = button.textContent;
        resize();
        return focus();
      case "copy": return copy(button);
      case "showCommand": return post(action, $("command").value);
      case "connect":
      case "discover": {
        if (busy) return;
        const address = $("address");
        return post(action, {
          address: address.value, key: $("api-key").value, model: $("model").value,
          structured: $("structured").checked, temporary: $("temporary").checked,
          reuse: address.dataset.saved !== "" && address.dataset.saved === address.value
        });
      }
      case "send": return send();
      default:
        if (!busy || action === "stop") post(action, value);
    }
  }

  function key(e) {
    if (e.isComposing || composing || e.keyCode === 229) return;
    if (e.target.closest(".choices") && ["ArrowUp", "ArrowDown", "Home", "End"].includes(e.key)) {
      e.preventDefault();
      const items = Array.from(e.target.closest(".choices").querySelectorAll("button"));
      const i = items.indexOf(e.target);
      const next = e.key === "Home" ? 0 : e.key === "End" ? items.length - 1
        : (i + (e.key === "ArrowUp" ? -1 : 1) + items.length) % items.length;
      return items[next]?.focus();
    }
    if (e.target === $("prompt") && (pending || !$("picker").hidden)) {
      if (["ArrowDown", "ArrowUp", "Tab", "Enter", "Escape"].includes(e.key) && !e.shiftKey) {
        e.preventDefault();
        if (e.key === "Escape") clearFiles();
        else if (e.key === "ArrowDown") cycleFiles(1);
        else if (e.key === "ArrowUp") cycleFiles(-1);
        else insertFile($("picker").querySelector('[aria-selected="true"]')?.dataset.value);
        return;
      }
      if (["ArrowRight","ArrowLeft","Home","End"].includes(e.key)) clearFiles();
    }
    if (e.target.id === "command" && e.key === "Enter") {
      e.preventDefault();
      post("showCommand", e.target.value);
    } else if (e.target.id === "search" && e.key === "Enter") {
      e.preventDefault();
      $("modal").querySelector(".option:not([hidden])")?.click();
    } else if (e.key === "Escape") {
      if (busy) post("stop");
      else if ($("modal").firstChild || $("notice").firstChild) post("dismiss");
      else focus();
    } else if (e.key === "Tab" && $("modal").firstChild) {
      const list = Array.from($("modal").querySelectorAll("button:not(:disabled), input, select"));
      const edge = e.shiftKey ? list[0] : list.at(-1);
      if (document.activeElement === edge) {
        e.preventDefault();
        (e.shiftKey ? list.at(-1) : list[0])?.focus();
      }
    } else if (e.metaKey && e.key.toLowerCase() === "b") {
      e.preventDefault();
      if (!$("modal").firstChild) toggleSidebar();
    } else if (e.target === $("prompt") && e.key === "Enter" && !e.shiftKey && !e.altKey) {
      e.preventDefault();
      send();
    }
  }

  window.flashRender = render;
  document.addEventListener("DOMContentLoaded", () => {
    const dark = matchMedia("(prefers-color-scheme: dark)");
    const sync = () => document.body.classList.toggle("system-dark", dark.matches);
    dark.addEventListener("change", sync);
    sync();
    $("theme").addEventListener("change", saveAppearance);
    document.addEventListener("click", click);
    document.addEventListener("keydown", key);
    document.addEventListener("compositionstart", () => { composing = true; });
    document.addEventListener("compositionend", e => {
      composing = false;
      if (e.target === $("prompt")) lookup();
    });
    document.addEventListener("mousedown", e => {
      if (e.button === 0 && e.target.closest("[data-drag]") && !e.target.closest("button, select, label")) post("drag");
    });
    for (const name of ["dragover", "drop"]) {
      document.addEventListener(name, e => e.preventDefault());
    }
    const resetService = () => {
      const address = $("address");
      $("api-key").value = "";
      $("api-key").placeholder = address.dataset.saved && address.dataset.saved === address.value ?
        "留空可沿用此地址的密钥" : "输入密钥";
      $("catalog").hidden = true;
    };
    $("modal").addEventListener("submit", e => e.preventDefault());
    $("modal").addEventListener("change", e => {
      if (e.target.id === "service") {
        const preset = $("service").selectedOptions[0].dataset;
        $("address").value = preset.url;
        $("address").readOnly = preset.fixed === "true";
        $("model").value = preset.model;
        $("structured").checked = false;
        resetService();
      }
      if (e.target.id === "catalog") $("model").value = e.target.value;
    });
    $("modal").addEventListener("input", e => {
      if (e.target.id === "address") resetService();
      if (e.target.id === "search") {
        const needle = e.target.value.trim().toLowerCase();
        $("modal").querySelectorAll(".option").forEach(node => {
          node.hidden = !(node.textContent + node.dataset.value).toLowerCase().includes(needle);
        });
      }
    });
    $("prompt").addEventListener("input", () => { resize(); lookup(); });
    $("prompt").addEventListener("click", lookup);
    window.addEventListener("resize", resize);
    post("ready");
  }, { once:true });
})();
