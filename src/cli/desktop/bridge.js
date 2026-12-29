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

  function resize() {
    const edit = $("prompt");
    edit.style.height = "auto";
    edit.style.height = Math.min(180, edit.scrollHeight) + "px";
    const send = document.querySelector('[data-do="send"]');
    if (send) send.disabled = !edit.value.trim() || sending;
  }

  function focus() {
    if ($("api")) {
      $("service").focus();
    } else if ($("command")) {
      $("command").focus();
    } else if ($("modal").querySelector('[data-do="approve"],[data-do="publish"],[data-do="restart"]')) {
      $("modal").querySelector('.secondary').focus();
    } else if ($("modal").firstChild) {
      $("modal").querySelector("input, .primary, .option, .secondary, button")?.focus();
    } else if (connected) {
      $("prompt").focus({ preventScroll: true });
    }
  }

  function render(data) {
    const stream = $("stream");
    const pinned = stream.scrollTop + stream.clientHeight >= stream.scrollHeight - 65;
    if ("delta" in data) {
      $("partial").append(document.createTextNode(data.delta));
    } else if (!data.parts) {
      $("status").textContent = data.status || "";
    } else {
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
        if (html === parts.get(id)) continue;
        const target = $(id);
        const open = Array.from(target.querySelectorAll("details"), node => node.open);
        target.innerHTML = html;
        target.querySelectorAll("details").forEach((node, index) => {
          if (index < open.length) node.open = open[index];
        });
        parts.set(id, html);
      }
      $("partial").textContent = "";
      $("status").textContent = data.status || "";
      $("prompt").placeholder = data.project ? "询问项目中的代码，输入 @ 引用文件" : "想一起做点什么？";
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
    const text = button.closest("article").querySelector(".answer").innerText;
    const field = document.createElement("textarea");
    field.value = text;
    field.style.position = "fixed";
    field.style.opacity = "0";
    document.body.append(field);
    field.select();
    const copied = document.execCommand("copy");
    field.remove();
    if (copied) {
      button.textContent = "已复制";
      setTimeout(() => { button.textContent = "复制"; }, 1500);
    }
  }

  function click(e) {
    const button = e.target.closest("button[data-do]");
    if (!button) {
      if (e.target.classList.contains("scrim") && !busy) post("dismiss");
      return;
    }
    const { do: action, value } = button.dataset;
    switch (action) {
      case "collapse": return document.body.classList.toggle("collapsed");
      case "focus": return focus();
      case "theme": {
        const dark = document.body.dataset.theme === "dark" ||
          (!document.body.dataset.theme && matchMedia("(prefers-color-scheme: dark)").matches);
        document.body.dataset.theme = dark ? "light" : "dark";
        return;
      }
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
      document.body.classList.toggle("collapsed");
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
    document.addEventListener("click", click);
    document.addEventListener("keydown", key);
    document.addEventListener("compositionstart", () => { composing = true; });
    document.addEventListener("compositionend", () => { composing = false; });
    document.addEventListener("mousedown", e => {
      if (e.button === 0 && e.target.closest("[data-drag]") && !e.target.closest("button")) post("drag");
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
    $("prompt").addEventListener("input", resize);
    window.addEventListener("resize", resize);
    post("ready");
  }, { once:true });
})();
