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

function row(field) {
  const [element, read] = control(field);
  const error = h("p", { class: "error", role: "alert" });
  const box = h("div", { class: "field" },
    h("div", null,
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

async function settings(id) {
  const { plugin, form } = await api("plugins/" + encodeURIComponent(id));
  const rows = [];
  const sections = (form ? form.sections : []).map((section) => {
    const own = section.fields.map(row);
    rows.push(...own);
    const element = h("section", { class: "card section" },
      section.title ? h("h2", null, section.title) : null,
      section.description ? h("p", null, section.description) : null,
      ...own.map((r) => r.box));
    return { element, own, title: section.title.toLowerCase() };
  });
  const banner = h("div");
  const count = h("span");
  const discard = h("button", { class: "quiet", type: "button" }, T.discard);
  const save = h("button", { type: "submit" }, T.save);
  const bar = h("div", { class: "card savebar", hidden: true }, count, discard, save);
  const nothing = h("p", { class: "empty", hidden: true }, T.noMatch);
  dirty = () => rows.filter((r) => r.changed()).length;
  const update = () => {
    for (const r of rows) r.box.classList.toggle("changed", r.changed());
    const changes = dirty();
    bar.hidden = !changes;
    count.textContent = T.changes(changes);
  };
  const search = (term) => {
    let any = false;
    for (const section of sections) {
      for (const r of section.own) r.box.hidden = !(r.words.includes(term) || section.title.includes(term));
      section.element.hidden = section.own.every((r) => r.box.hidden);
      any = any || !section.element.hidden;
    }
    nothing.hidden = any || !term;
  };
  discard.addEventListener("click", () => { dirty = () => 0; route(); });
  const submit = async (event) => {
    event.preventDefault();
    const values = {};
    for (const r of rows) if (r.changed()) values[r.field.key] = r.read();
    for (const r of rows) r.error("");
    save.disabled = true;
    save.textContent = T.saving;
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
      save.disabled = false;
      save.textContent = T.save;
    }
  };
  show(
    h("a", { class: "crumb", href: "#/" }, T.back),
    h("div", { class: "head" }, avatar(plugin),
      h("div", { class: "title" }, h("h1", null, plugin.title), h("p", { class: "muted" }, plugin.description || "")),
      plugin.page ? h("a", { class: "button quiet", href: "p/" + encodeURIComponent(id) + "/" }, T.open) : null,
      rows.length > 3 ? h("input", { class: "search", type: "search", placeholder: T.search,
        "aria-label": T.search, oninput: (e) => search(e.target.value.trim().toLowerCase()) }) : null),
    banner,
    rows.length ? h("form", { oninput: update, onchange: update, onsubmit: submit, novalidate: true },
      ...sections.map((s) => s.element), nothing, bar)
      : h("p", { class: "empty" }, T.noSettings),
  );
}
