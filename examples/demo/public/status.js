"use strict";
// Relative URLs: the page works on its own address and below /p/soul2web-demo/public/.
const online = document.getElementById("online");
const state = document.getElementById("state");
const show = (data) => { online.textContent = data.online; };

// An address of its own has no settings of Soul2Web: the browser's language counts.
const german = navigator.language.startsWith("de");
const T = german
  ? { title: "Serverstatus", unit: "online", connecting: "verbindet", live: "live", again: "verbindet neu" }
  : { title: "Server status", unit: "online", connecting: "connecting", live: "live", again: "reconnecting" };
document.documentElement.lang = german ? "de" : "en";
document.title = T.title;
document.getElementById("title").textContent = T.title;
document.getElementById("unit").textContent = T.unit;
state.textContent = T.connecting;

fetch("status").then((response) => response.json()).then(show);

// Soul2Web keeps the latest event, so a new visitor gets it at once.
const source = new EventSource("live");
source.addEventListener("online", (event) => show(JSON.parse(event.data)));
source.onopen = () => { state.textContent = T.live; };
source.onerror = () => { state.textContent = T.again; };
