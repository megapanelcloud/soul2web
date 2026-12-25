"use strict";
// Soul2Web's own interface. Everything a plugin or a player wrote is set as text, never as HTML.
// All URLs are relative, so it also works below a sub-path.

const view = document.getElementById("view");
let lang = localStorage.getItem("s2w-lang") || (navigator.language.startsWith("de") ? "de" : "en");
let T = TEXTS[lang] || TEXTS.en;
let me = null;
let dirty = () => 0;
let current = location.hash;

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

function toast(text, kind = "ok") {
  const box = document.getElementById("toast");
  const note = h("div", { class: "note " + kind }, text);
  box.replaceChildren(note);
  setTimeout(() => note.remove(), 4000);
}

function insecure() {
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(location.hostname);
  return location.protocol === "http:" && !local && !(me && me.secure);
}

function show(...children) {
  view.replaceChildren(...(insecure() ? [h("div", { class: "note warn" }, T.insecure)] : []),
    ...children.filter(Boolean));
}

function center(...children) {
  return h("div", { class: "center card" }, h("img", { src: "ui/icon.png", alt: "" }), ...children);
}

function loggedOut(message) {
  me = null;
  dirty = () => 0;
  header();
  show(center(
    h("h1", null, T.loginTitle),
    message ? h("div", { class: "note warn" }, message) : null,
    h("p", null, T.loginText + " ", h("kbd", null, "/web"), " " + T.loginAfter),
  ));
}

function header() {
  const account = document.getElementById("account");
  account.hidden = !me;
  account.textContent = me ? me.user.name : "";
  document.getElementById("language").textContent = lang === "de" ? "EN" : "DE";
  document.documentElement.lang = lang;
}

// What the login screen says after a refused request.
const whyOut = (error) => error.code === "resting" || error.status !== 401 ? explain(error) : "";

function fail(error) {
  if (error.status === 401) return loggedOut(whyOut(error));
  show(h("a", { class: "crumb", href: "#/" }, T.back), h("div", { class: "note bad" }, explain(error)));
}

function hue(text) {
  let sum = 7;
  for (const c of text) sum = (sum * 31 + c.codePointAt(0)) % 360;
  return sum;
}

function avatar(plugin) {
  const badge = h("div", { class: "avatar", "aria-hidden": "true" }, plugin.title.slice(0, 1).toUpperCase());
  badge.style.setProperty("--hue", hue(plugin.id));
  return badge;
}

// A plugin's own address; without a public URL it is on the host this page came from.
function ownAddress(plugin) {
  const address = plugin.address;
  if (!address || address.problem) return null;
  const base = address.url || "http://" + location.hostname + ":" + address.port;
  return h("a", { class: "button quiet", href: base + address.start, target: "_blank", rel: "noreferrer" }, T.openOwn);
}

function card(plugin) {
  const version = plugin.version ? "v" + plugin.version : "";
  return h("article", { class: "card plugin" },
    h("div", { class: "top" }, avatar(plugin),
      h("div", null, h("h2", null, plugin.title), h("span", { class: "muted" }, version))),
    h("p", { class: "text" }, plugin.description || ""),
    plugin.broken ? h("span", { class: "pill warn" }, T.broken) : null,
    plugin.untrusted ? h("span", { class: "pill warn", title: T.untrustedHint }, T.untrusted) : null,
    plugin.address?.problem ? h("span", { class: "pill warn", title: plugin.address.problem }, T.addressClosed) : null,
    h("div", { class: "actions" },
      plugin.settings ? h("a", { class: "button", href: "#/plugin/" + encodeURIComponent(plugin.id) }, T.settings) : null,
      plugin.page ? h("a", { class: "button" + (plugin.settings ? " quiet" : ""), href: "p/" + encodeURIComponent(plugin.id) + "/" }, T.open) : null,
      ownAddress(plugin),
    ),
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
  const system = match([[/Android/, "Android"], [/iPhone|iPad/, "iOS"], [/Windows/, "Windows"], [/Mac OS/, "macOS"], [/Linux/, "Linux"]]);
  return [name, system].filter(Boolean).join(" · ") || agent.slice(0, 40);
}

async function sessions() {
  const list = (await api("sessions")).sessions;
  const end = async (session) => {
    await api("sessions/end", { id: session.id });
    if (session.current) return loggedOut(T.loggedOut);
    route();
  };
  show(
    h("a", { class: "crumb", href: "#/" }, T.back),
    h("div", { class: "head" },
      h("div", { class: "title" }, h("h1", null, T.sessions), h("p", { class: "muted" }, T.sessionsHint)),
      h("button", { class: "quiet", onclick: async () => { await api("logout", {}); loggedOut(T.loggedOut); } }, T.logout)),
    h("div", { class: "card" }, h("ul", { class: "sessions" }, ...list.map((s) => h("li", null,
      h("div", null,
        h("strong", null, s.name), " ", s.current ? h("span", { class: "pill ok" }, T.thisOne) : null,
        h("div", { class: "muted" }, s.address + " · " + T.ago + " " + ago(s.idle)),
        h("div", { class: "muted", title: s.agent }, browser(s.agent))),
      h("button", { class: "quiet", onclick: () => end(s).catch(fail) }, T.end))))),
  );
}

async function route() {
  dirty = () => 0;
  current = location.hash;
  header();
  if (!me) return loggedOut();
  const [, page, id] = location.hash.split("/");
  // Only when it takes noticeably long: a plugin may need a while, or not answer at all.
  const waiting = setTimeout(() => show(h("p", { class: "empty" }, T.loading)), 400);
  try {
    if (page === "plugin" && id) await settings(decodeURIComponent(id));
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
    show(center(h("p", null, T.loggingIn)));
    try {
      me = await api("login", { token: link[1] });
      if (me.path && me.path !== "/") return location.assign("." + me.path);
    } catch (error) {
      return loggedOut(error.code === "link-spent" ? T.spent : whyOut(error));
    }
  } else {
    try {
      me = await api("session");
    } catch (error) {
      return loggedOut(whyOut(error));
    }
  }
  route();
}

window.addEventListener("hashchange", () => {
  if (location.hash.startsWith("#login=")) return start();
  if (location.hash === current) return;
  if (dirty() && !confirm(T.leave)) {
    location.hash = current;
    return;
  }
  route();
});
window.addEventListener("beforeunload", (event) => { if (dirty()) event.preventDefault(); });
document.getElementById("account").addEventListener("click", () => { location.hash = "#/sessions"; });
document.getElementById("language").addEventListener("click", () => {
  if (dirty() && !confirm(T.leave)) return;
  lang = lang === "de" ? "en" : "de";
  T = TEXTS[lang];
  localStorage.setItem("s2w-lang", lang);
  route();
});
document.getElementById("theme").addEventListener("click", () => {
  const dark = document.documentElement.dataset.theme
    ? document.documentElement.dataset.theme === "dark"
    : matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme = dark ? "light" : "dark";
  localStorage.setItem("s2w-theme", document.documentElement.dataset.theme);
});
if (localStorage.getItem("s2w-theme")) document.documentElement.dataset.theme = localStorage.getItem("s2w-theme");
start();
