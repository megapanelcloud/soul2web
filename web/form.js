"use strict";
// A plugin's settings page: the form drawn from what the plugin describes. Uses what app.js has.

// One control: its element and how to read it. `undefined` means: leave as it is.
function control(field) {
  const common = { id: "f-" + field.key, disabled: field.readonly };
  if (field.type === "toggle") {
    const input = h("input", { ...common, type: "checkbox", class: "switch", role: "switch" });
    input.checked = field.value === true;
    return [input, () => input.checked];
  }
  if (field.type === "integer" || field.type === "number") {
    const input = h("input", { ...common, type: "number", min: field.min, max: field.max,
      step: field.step ?? (field.type === "integer" ? 1 : "any") });
    input.value = field.value ?? "";
    // What is no number goes as text, and the server says why it is wrong. So does a whole number
    // too large for the browser to hold exactly.
    const read = () => {
      if (input.value === "") return input.validity.badInput ? "?" : null;
      const number = Number(input.value);
      return field.type === "integer" && !Number.isSafeInteger(number) ? input.value : number;
    };
    return [input, read];
  }
  if (field.type === "choice") {
    const input = h("select", common, ...field.options.map((o) => h("option", { value: o.value }, o.label)));
    input.value = field.value ?? "";
    return [input, () => input.value];
  }
  if (field.type === "color") {
    const text = h("input", { ...common, type: "text", maxlength: 7 });
    const picker = h("input", { type: "color", disabled: field.readonly, "aria-label": field.label });
    text.value = field.value ?? "";
    picker.value = /^#[0-9a-f]{6}$/i.test(text.value) ? text.value : "#000000";
    picker.addEventListener("input", () => {
      text.value = picker.value;
      text.dispatchEvent(new Event("input", { bubbles: true }));
    });
    text.addEventListener("input", () => { if (/^#[0-9a-f]{6}$/i.test(text.value)) picker.value = text.value; });
    return [h("div", { class: "color" }, picker, text), () => text.value];
  }
  if (field.type === "multiline" || field.type === "list") {
    const input = h("textarea", { ...common, placeholder: field.placeholder || null });
    const list = field.type === "list";
    input.value = list ? (field.value || []).join("\n") : field.value ?? "";
    return [input, () => list ? input.value.split("\n").filter((l) => l.trim()) : input.value];
  }
  const secret = field.type === "secret";
  const input = h("input", { ...common, type: secret ? "password" : "text",
    autocomplete: secret ? "new-password" : "off", maxlength: field.max_length,
    placeholder: secret ? (field.set ? T.secretSet : T.secretEmpty) : field.placeholder || null });
  input.value = secret ? "" : field.value ?? "";
  return [input, () => input.value];
}

// One setting as a row: what it is, and its value at the right edge or, for long texts, below.
function row(field) {
  const [element, read] = control(field);
  const error = h("p", { class: "error", role: "alert" });
  const shape = { multiline: " stack", list: " stack", text: " wide", secret: " wide" }[field.type] || "";
  const box = h("div", { class: "field" + shape },
    h("div", { class: "about" },
      h("label", { for: "f-" + field.key }, field.label),
      field.help ? h("p", { class: "help" }, field.help) : null,
      field.restart ? h("p", { class: "help" }, h("span", { class: "pill warn" }, T.restart)) : null),
    h("div", { class: "control" }, element, error));
  const before = JSON.stringify(read());
  return {
    box, read, field,
    changed: () => !field.readonly && JSON.stringify(read()) !== before,
    error: (text) => { error.textContent = text || ""; box.classList.toggle("invalid", !!text); },
    words: (field.label + " " + field.key + " " + field.help).toLowerCase(),
  };
}

function group(section) {
  const own = section.fields.map(row);
  const element = h("section", { class: "section", tabindex: -1 },
    section.title ? h("h2", { class: "group-title" }, section.title) : null,
    own.length ? h("div", { class: "group" }, ...own.map((r) => r.box)) : null,
    section.description ? h("p", { class: "group-note" }, section.description) : null);
  return { element, own, note: section.description, name: section.title || T.general,
    title: section.title.toLowerCase() };
}

// The list of sections beside a long form; it follows the scrolling.
function sectionNav(sections) {
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const mark = (at) => sections.forEach((s) => s.link.setAttribute("aria-current", String(s === at)));
  for (const section of sections) {
    section.link = h("button", { type: "button", onclick: () => {
      section.element.scrollIntoView({ behavior: still ? "auto" : "smooth" });
      section.element.focus({ preventScroll: true });
      mark(section);
    } }, section.name);
  }
  spy = () => {
    const shown = sections.filter((s) => !s.element.hidden);
    const bottom = window.scrollY && window.innerHeight + window.scrollY >= document.body.scrollHeight - 4;
    const passed = shown.filter((s) => s.element.getBoundingClientRect().top < 160);
    mark((bottom ? shown : passed).at(-1) || shown[0]);
  };
  mark(sections[0]);
  return h("nav", { "aria-label": T.sections }, ...sections.map((s) => s.link));
}

// Sends the changed values; the fields say what was wrong with them.
async function saveSettings(id, rows, button) {
  const values = {};
  for (const r of rows) if (r.changed()) values[r.field.key] = r.read();
  for (const r of rows) r.error("");
  button.disabled = true;
  button.textContent = T.saving;
  button.classList.add("saving");
  try {
    const answer = await api("plugins/" + encodeURIComponent(id), { values });
    if (!answer.ok) {
      for (const r of rows) r.error(answer.errors[r.field.key]);
      toast(answer.message || T.fix, "bad");
      rows.find((r) => answer.errors[r.field.key])?.box.scrollIntoView({ block: "center" });
      return;
    }
    toast(answer.message || (answer.unchanged ? T.unchanged : T.saved));
    dirty = () => 0;
    await settings(id);
    if (answer.restart) view.querySelector(".head").after(h("div", { class: "note warn" }, T.restartNow));
  } catch (error) {
    if (error.status === 401) return loggedOut(whyOut(error));
    toast(explain(error), "bad");
  } finally {
    button.disabled = false;
    button.textContent = T.save;
    button.classList.remove("saving");
  }
}

// A form without fields still says why.
function noFields(sections) {
  const explained = sections.filter((s) => s.note).map((s) => s.element);
  return explained.length ? h("div", null, ...explained) : h("p", { class: "empty" }, T.noSettings);
}

async function settings(id) {
  const { plugin, form } = await api("plugins/" + encodeURIComponent(id));
  // An editor of a plugin without settings is its page.
  if (editing && !form && plugin.page) return location.replace("p/" + encodeURIComponent(id) + "/");
  const sections = (form ? form.sections : []).map(group);
  const rows = sections.flatMap((s) => s.own);
  const count = h("span");
  const save = h("button", { type: "submit" }, T.save);
  const bar = h("div", { class: "savebar", hidden: true }, count,
    h("button", { class: "quiet", type: "button", onclick: () => { dirty = () => 0; route(); } }, T.discard), save);
  const nothing = h("p", { class: "empty", hidden: true }, T.noMatch);
  dirty = () => rows.filter((r) => r.changed()).length;
  const update = () => {
    for (const r of rows) r.box.classList.toggle("changed", r.changed());
    bar.hidden = !dirty();
    count.textContent = T.changes(dirty());
  };
  const search = (term) => {
    for (const section of sections) {
      for (const r of section.own) r.box.hidden = !(r.words.includes(term) || section.title.includes(term));
      section.element.hidden = section.own.every((r) => r.box.hidden);
      if (section.link) section.link.hidden = section.element.hidden;
    }
    nothing.hidden = !term || sections.some((s) => !s.element.hidden);
  };
  const submit = (event) => { event.preventDefault(); saveSettings(id, rows, save); };
  const split = rows.length && sections.length > 1;
  const side = h("div", { class: "side" },
    rows.length > 3 ? h("input", { class: "search", type: "search", placeholder: T.search,
      "aria-label": T.search, oninput: (e) => search(e.target.value.trim().toLowerCase()) }) : null,
    split ? sectionNav(sections) : null);
  show(h("div", { class: "settings" + (split ? " split" : "") },
    h("div", { class: "above" }, back(), h("div", { class: "head" }, avatar(plugin),
      h("div", { class: "title" }, h("h1", null, plugin.title), h("p", { class: "muted" }, plugin.description || "")),
      plugin.page ? h("a", { class: "button quiet", href: "p/" + encodeURIComponent(id) + "/" }, T.open) : null),
      plugin.sandboxed ? h("div", { class: "note" }, h("span", null,
        h("strong", null, T.sandboxed), " · ", T.sandboxedForm)) : null),
    side,
    rows.length ? h("form", { oninput: update, onchange: update, onsubmit: submit, novalidate: true },
      ...sections.map((s) => s.element), nothing, bar)
      : noFields(sections)));
}
