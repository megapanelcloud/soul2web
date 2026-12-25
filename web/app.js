"use strict";
// Soul2Web's own interface. Everything a plugin or a player wrote is set as text, never as HTML.
// All URLs are relative, so it also works below a sub-path.

const view = document.getElementById("view");
const byId = (id) => document.getElementById(id);
let lang = localStorage.getItem("s2w-lang") || (navigator.language.startsWith("de") ? "de" : "en");
let T = TEXTS[lang] || TEXTS.en;
let me = null;
let dirty = () => 0;
let spy = () => {};
let current = location.hash;
// Below editor/<plugin>/ this page is the editor of that plugin and nothing else; the server
// refuses everything else there.
const editing = (location.pathname.match(/\/editor\/([^/]+)\/(index\.html)?$/) || [])[1];
const commandKey = "s2w-command-" + editing;

// Builds an element: h("a", {href: "#"}, "text", child).
function h(tag, attributes, ...children) {
  const element = document.createElement(tag);
  for (const [key, value] of Object.entries(attributes || {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith("on")) element.addEventListener(key.slice(2), value);
    else if (key === "class") element.className = value;
    else element.setAttribute(key, value === true ? "" : value);
  }
  element.append(...children.filter((c) => c !== null && c !== undefined && c !== false));
  return element;
}

class Refused extends Error {
  constructor(code, status) { super(code); this.code = code; this.status = status; }
}

async function api(path, body) {
  let response;
  try {
    const options = body === undefined ? {} : {
      method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body),
    };
    const separator = path.includes("?") ? "&" : "?";
    response = await fetch("api/" + path + separator + "lang=" + lang, options);
  } catch {
    throw new Refused("network", 0);
  }
  const answer = await response.json().catch(() => ({}));
  if (!response.ok) throw new Refused(answer.error || "other", response.status);
  return answer;
}

const explain = (error) => T.errors[error.code] || T.errors.other;

let fading;
function toast(text, kind = "ok") {
  const box = byId("toast");
  box.textContent = text;
  box.className = "toast " + kind;
  box.hidden = false;
  clearTimeout(fading);
  fading = setTimeout(() => { box.hidden = true; }, kind === "bad" ? 6000 : 3000);
}

// A question before something that cannot be undone; resolves to whether it was confirmed.
function ask(title, text, confirm) {
  const dialog = byId("ask");
  return new Promise((resolve) => {
    dialog.returnValue = "";
    dialog.replaceChildren(h("h2", { id: "ask-title" }, title), h("p", null, text), h("div", { class: "buttons" },
      h("button", { class: "quiet", autofocus: true, onclick: () => dialog.close() }, T.cancel),
      h("button", { class: "danger", onclick: () => dialog.close("yes") }, confirm)));
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "yes"), { once: true });
    dialog.showModal();
  });
}

function show(...children) {
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(location.hostname);
  const insecure = location.protocol === "http:" && !local && !(me && me.secure);
  view.replaceChildren(...[insecure && h("div", { class: "note warn" }, T.insecure), ...children].filter(Boolean));
}

const center = (...children) => h("div", { class: "center card" }, h("img", { src: "ui/icon.png", alt: "" }), ...children);
const back = () => !editing && h("a", { class: "crumb", href: "#/" }, T.back);

function loggedOut(message) {
  me = null;
  dirty = () => 0;
  header();
  // The command of an editor is known once it was open in this browser; nothing is asked
  // about plugins without a login.
  const command = editing ? localStorage.getItem(commandKey) : "web";
  show(center(
    h("h1", null, editing ? T.editorTitle : T.loginTitle),
    message ? h("div", { class: "note warn" }, message) : null,
    h("p", null, ...(command
      ? [(editing ? T.editorText : T.loginText) + " ", h("kbd", null, "/" + command), " " + T.loginAfter]
      : [T.editorAny])),
  ));
}

function loggedIn(user) {
  me = user;
  if (editing && me.command) localStorage.setItem(commandKey, me.command);
}

function header() {
  const account = byId("account");
  account.hidden = !me;
  const name = me && (me.user.console ? T.console : me.user.name);
  account.textContent = me ? (editing ? T.connectedAs(name) : name) : "";
  account.title = editing ? T.disconnect : T.sessions;
  account.classList.toggle("editing", !!editing);
  byId("language").textContent = lang === "de" ? "EN" : "DE";
  byId("language").setAttribute("aria-label", T.language);
  byId("theme").setAttribute("aria-label", T.theme);
  document.documentElement.lang = lang;
}

// What the login screen says after a refused request.
const whyOut = (error) => error.code === "resting" || error.status !== 401 ? explain(error) : "";

function fail(error) {
  if (error.status === 401) return loggedOut(whyOut(error));
  show(back(), h("div", { class: "empty", role: "alert" }, h("h2", null, T.errorTitle),
    h("p", null, explain(error)), h("button", { class: "quiet", onclick: route }, T.retry)));
}

function avatar(plugin) {
  const badge = h("div", { class: "avatar", "aria-hidden": "true" }, plugin.title.slice(0, 1).toUpperCase());
  let hue = 7;
  for (const c of plugin.id) hue = (hue * 31 + c.codePointAt(0)) % 360;
  badge.style.setProperty("--hue", hue);
  return badge;
}

// A plugin's own address; without a public URL it is on the host this page came from.
function ownAddress(plugin) {
  const address = plugin.address;
  if (!address || address.problem) return null;
  const href = (address.url || "http://" + location.hostname + ":" + address.port) + address.start;
  return h("a", { class: "button quiet", href, target: "_blank", rel: "noreferrer" }, T.openOwn);
}

function card(plugin) {
  const id = encodeURIComponent(plugin.id);
  const pill = (text, title) => h("span", { class: "pill warn", title }, text);
  return h("article", { class: "card plugin" },
    h("div", { class: "top" }, avatar(plugin), h("div", null, h("h2", null, plugin.title),
      h("span", { class: "muted small" }, plugin.version ? "v" + plugin.version : ""))),
    h("p", { class: "text" }, plugin.description || ""),
    h("div", { class: "marks" },
      plugin.sandboxed ? h("span", { class: "pill", title: T.sandboxedHint }, T.sandboxed) : null,
      plugin.broken ? pill(T.broken) : null,
      plugin.untrusted ? pill(T.untrusted, T.untrustedHint) : null,
      plugin.address?.problem ? pill(T.addressClosed, plugin.address.problem) : null),
    h("div", { class: "actions" },
      plugin.settings ? h("a", { class: "button quiet", href: "#/plugin/" + id }, T.settings) : null,
      plugin.page ? h("a", { class: "button quiet", href: "p/" + id + "/" }, T.open) : null,
      ownAddress(plugin)),
  );
}

async function overview() {
  const { plugins } = await api("plugins");
  const list = h("div", { class: "cards" });
  const draw = (term) => {
    const found = plugins.filter((p) => (p.title + " " + p.id + " " + (p.description || "")).toLowerCase().includes(term));
    list.replaceChildren(...found.map(card));
    if (!found.length) list.replaceChildren(h("p", { class: "empty" }, plugins.length ? T.noMatch : T.none));
  };
  draw("");
  show(
    h("div", { class: "head" },
      h("div", { class: "title" }, h("h1", null, T.plugins), h("p", { class: "muted" }, T.pluginsHint)),
      h("input", { class: "search", type: "search", placeholder: T.search, "aria-label": T.search,
        oninput: (e) => draw(e.target.value.trim().toLowerCase()) })),
    list,
  );
}

function ago(seconds) {
  const format = new Intl.RelativeTimeFormat(lang, { numeric: "auto" });
  if (seconds < 90) return format.format(-seconds, "second");
  if (seconds < 5400) return format.format(-Math.round(seconds / 60), "minute");
  return format.format(-Math.round(seconds / 3600), "hour");
}

// "Firefox · Linux" instead of the whole user agent.
function browser(agent) {
  const match = (list) => (list.find(([pattern]) => pattern.test(agent)) || [])[1];
  const name = match([[/Edg/, "Edge"], [/OPR/, "Opera"], [/Firefox/, "Firefox"], [/Chrom/, "Chrome"], [/Safari/, "Safari"]]);
  const system = match([[/Android/, "Android"], [/iPhone|iPad/, "iOS"], [/Windows/, "Windows"], [/Mac OS/, "macOS"],
    [/Linux/, "Linux"]]);
  return [name, system].filter(Boolean).join(" · ") || agent.slice(0, 40);
}

async function sessions() {
  const list = (await api("sessions")).sessions;
  const end = async (session) => {
    if (!await ask(T.endTitle, T.endText, T.end)) return;
    await api("sessions/end", { id: session.id });
    if (session.current) return loggedOut(T.loggedOut);
    route();
  };
  const logout = async () => {
    if (!await ask(T.logoutTitle, T.logoutText, T.logout)) return;
    await api("logout", {});
    loggedOut(T.loggedOut);
  };
  show(h("div", { class: "narrow" }, back(),
    h("div", { class: "head" },
      h("div", { class: "title" }, h("h1", null, T.sessions)),
      h("button", { class: "quiet danger", onclick: () => logout().catch(fail) }, T.logout)),
    h("ul", { class: "group sessions" }, ...list.map((s) => h("li", null,
      h("div", null,
        h("strong", null, s.name), " ", s.current ? h("span", { class: "pill ok" }, T.thisOne) : null,
        s.editor ? h("span", { class: "pill" }, T.editorOf(s.editor)) : null,
        h("div", { class: "muted small" }, s.address + " · " + T.ago + " " + ago(s.idle)),
        h("div", { class: "muted small", title: s.agent }, browser(s.agent))),
      h("button", { class: "plain danger", onclick: () => end(s).catch(fail) }, T.end)))),
    h("p", { class: "group-note" }, T.sessionsHint)));
}

// Ends the editor this page is.
async function disconnect() {
  if (!await ask(T.disconnectTitle, T.disconnectText, T.disconnect)) return;
  try {
    await api("logout", {});
    loggedOut(T.disconnected);
  } catch (error) {
    fail(error);
  }
}

async function route() {
  dirty = () => 0;
  spy = () => {};
  current = location.hash;
  header();
  if (!me) return loggedOut();
  const [, page, id] = location.hash.split("/");
  // Only when it takes noticeably long: a plugin may need a while, or not answer at all.
  const waiting = setTimeout(() => show(h("p", { class: "empty loading", role: "status" }, T.loading)), 400);
  try {
    if (editing) await settings(editing);
    else if (page === "plugin" && id) await settings(decodeURIComponent(id));
    else if (page === "sessions") await sessions();
    else await overview();
  } catch (error) {
    fail(error);
  } finally {
    clearTimeout(waiting);
  }
}

async function start() {
  header();
  const link = location.hash.match(/^#login=([0-9a-f]+)$/);
  if (link) {
    history.replaceState(null, "", location.pathname);
    current = location.hash;
    show(center(h("p", { class: "loading", role: "status" }, T.loggingIn)));
    try {
      loggedIn(await api("login", { token: link[1] }));
      if (me.path && me.path !== "/") return location.assign("." + me.path);
    } catch (error) {
      const spent = editing ? T.editorSpent : T.spent;
      return loggedOut(error.code === "link-spent" ? spent : whyOut(error));
    }
  } else {
    try {
      loggedIn(await api("session"));
    } catch (error) {
      return loggedOut(whyOut(error));
    }
  }
  route();
}

// Asks before unsaved changes are lost; true when they may go.
const mayLeave = async () => !dirty() || ask(T.leaveTitle, T.leave, T.discard);

window.addEventListener("hashchange", async () => {
  if (location.hash.startsWith("#login=")) return start();
  if (location.hash === current) return;
  if (dirty()) {
    // Stay where we are while asking, then go.
    const wanted = location.hash;
    history.replaceState(null, "", location.pathname + current);
    if (!await mayLeave()) return;
    dirty = () => 0;
    location.hash = wanted;
    return;
  }
  route();
});
window.addEventListener("beforeunload", (event) => { if (dirty()) event.preventDefault(); });
window.addEventListener("scroll", () => spy(), { passive: true });
byId("account").addEventListener("click", () => {
  if (editing) disconnect();
  else location.hash = "#/sessions";
});
byId("language").addEventListener("click", async () => {
  if (!await mayLeave()) return;
  lang = lang === "de" ? "en" : "de";
  T = TEXTS[lang];
  localStorage.setItem("s2w-lang", lang);
  route();
});
byId("theme").addEventListener("click", () => {
  const dark = document.documentElement.dataset.theme
    ? document.documentElement.dataset.theme === "dark"
    : matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme = dark ? "light" : "dark";
  localStorage.setItem("s2w-theme", document.documentElement.dataset.theme);
});
if (localStorage.getItem("s2w-theme")) document.documentElement.dataset.theme = localStorage.getItem("s2w-theme");
start();
