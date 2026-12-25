"use strict";
// Every URL is relative, so the page also works behind a proxy with a sub-path.
const $ = (id) => document.getElementById(id);

// Text from players is only ever set as text, never as HTML.
function line(list, who, text) {
  const item = document.createElement("li");
  const name = document.createElement("b");
  name.textContent = who + " ";
  item.append(name, text);
  list.append(item);
  while (list.children.length > 100) list.firstChild.remove();
  list.scrollTop = list.scrollHeight;
}

async function refresh() {
  const response = await fetch("api/me");
  if (!response.ok) return;
  const me = await response.json();
  $("me").textContent = me.name ? "Signed in as " + me.name : "";
  $("players").replaceChildren(...(me.players.length ? me.players : ["Nobody"]).map((name) => {
    const item = document.createElement("li");
    item.textContent = name;
    return item;
  }));
}

function events() {
  const source = new EventSource("api/events");
  for (const kind of ["join", "leave"]) {
    source.addEventListener(kind, (event) => {
      line($("events"), JSON.parse(event.data).name, kind === "join" ? "joined" : "left");
      refresh();
    });
  }
}

let socket;
function chat() {
  const url = new URL("api/chat", location.href);
  url.protocol = url.protocol.replace("http", "ws");
  socket = new WebSocket(url);
  socket.onopen = () => { $("chat-state").textContent = "live"; $("chat-state").classList.add("ok"); };
  socket.onmessage = (event) => {
    const message = JSON.parse(event.data);
    line($("chat"), (message.web ? "[Web] " : "") + message.from, message.text);
  };
  socket.onclose = () => {
    $("chat-state").textContent = "offline";
    $("chat-state").classList.remove("ok");
    setTimeout(chat, 3000);
  };
}

$("say").addEventListener("submit", (event) => {
  event.preventDefault();
  const text = $("message").value.trim();
  if (text && socket.readyState === WebSocket.OPEN) {
    socket.send(text);
    $("message").value = "";
  }
});

async function files() {
  const response = await fetch("api/files");
  if (!response.ok) return;
  const list = await response.json();
  $("files").replaceChildren(...list.map(([name, size]) => {
    const item = document.createElement("li");
    const link = document.createElement("a");
    link.href = "files/" + encodeURIComponent(name);
    link.textContent = name;
    const info = document.createElement("span");
    info.className = "muted";
    info.textContent = size > 1048576 ? (size / 1048576).toFixed(1) + " MB" : Math.ceil(size / 1024) + " KB";
    item.append(link, info);
    return item;
  }));
}

$("upload").addEventListener("submit", (event) => {
  event.preventDefault();
  const file = $("file").files[0];
  if (!file) return;
  const request = new XMLHttpRequest();
  request.open("POST", "upload/" + encodeURIComponent(file.name));
  $("progress").hidden = false;
  request.upload.onprogress = (e) => { $("progress").value = e.loaded / e.total; };
  request.onloadend = () => {
    $("progress").hidden = true;
    if (request.status !== 201) alert("Upload failed (" + request.status + ")");
    files();
  };
  request.send(file);
});

refresh();
events();
chat();
files();
