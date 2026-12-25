"use strict";
// Relative URLs: the page works on its own address and below /p/soul2web-demo/public/.
const online = document.getElementById("online");
const state = document.getElementById("state");
const show = (data) => { online.textContent = data.online; };

fetch("status").then((response) => response.json()).then(show);

// Soul2Web keeps the latest event, so a new visitor gets it at once.
const source = new EventSource("live");
source.addEventListener("online", (event) => show(JSON.parse(event.data)));
source.onopen = () => { state.textContent = "live"; };
source.onerror = () => { state.textContent = "reconnecting"; };
