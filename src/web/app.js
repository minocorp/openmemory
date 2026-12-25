"use strict";

const bytes = (text) =>
  Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
const text = (buffer) =>
  buffer &&
  btoa(String.fromCharCode(...new Uint8Array(buffer)))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
const known = (list) => list?.map((entry) => ({ ...entry, id: bytes(entry.id) }));

async function send(address, body) {
  const reply = await fetch(address, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!reply.ok) throw new Error(await reply.text());
  return reply.json();
}

async function passkey(kind, options) {
  options.challenge = bytes(options.challenge);
  if (kind === "create") {
    options.user.id = bytes(options.user.id);
    options.excludeCredentials = known(options.excludeCredentials);
  } else {
    options.allowCredentials = known(options.allowCredentials);
  }
  const made = await navigator.credentials[kind]({ publicKey: options });
  const answer = made.response;
  const response = { clientDataJSON: text(answer.clientDataJSON) };
  if (kind === "create") {
    response.attestationObject = text(answer.attestationObject);
    response.transports = answer.getTransports?.();
  } else {
    response.authenticatorData = text(answer.authenticatorData);
    response.signature = text(answer.signature);
    response.userHandle = text(answer.userHandle);
  }
  return { id: made.id, rawId: text(made.rawId), type: made.type, extensions: {}, response };
}

function explain(error) {
  if (error.name === "NotAllowedError") return "No passkey was used. Try again.";
  if (error.name === "InvalidStateError") return "This device already has a passkey here.";
  if (!window.PublicKeyCredential) return "This browser cannot use passkeys.";
  return error.message;
}

for (const form of document.querySelectorAll("form[data-passkey]")) {
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const failure = form.querySelector("[role=alert]");
    failure.textContent = "";
    try {
      const start = await send(form.dataset.start, Object.fromEntries(new FormData(form)));
      const credential = await passkey(form.dataset.passkey, start.options);
      const done = await send(form.getAttribute("action"), { ceremony: start.ceremony, credential });
      location.assign(form.dataset.next || done.next);
    } catch (error) {
      failure.textContent = explain(error);
    }
  });
}

for (const button of document.querySelectorAll("[data-copy]")) {
  button.addEventListener("click", async () => {
    await navigator.clipboard.writeText(document.getElementById(button.dataset.copy).textContent);
    button.textContent = "Copied";
  });
}

const folder = document.querySelector("#folder");
folder?.addEventListener("change", async () => {
  const status = document.querySelector("#status");
  const form = new FormData();
  let count = 0;
  for (const file of folder.files) {
    // The first part is the name of the chosen folder itself.
    const path = file.webkitRelativePath.split("/").slice(1).join("/") || file.name;
    if (!/\.(md|markdown|txt)$/i.test(path) || path.split("/").some((part) => part.startsWith("."))) continue;
    form.append("path", path);
    form.append("file", file);
    count += 1;
  }
  if (!count) {
    status.textContent = "No Markdown or text files in that folder.";
    return;
  }
  folder.disabled = true;
  status.textContent = `Bringing ${count} ${count === 1 ? "file" : "files"}…`;
  try {
    const response = await fetch("/import", { method: "POST", body: form });
    if (!response.ok) throw new Error(await response.text());
    const answer = new DOMParser().parseFromString(await response.text(), "text/html");
    document.querySelector("main").replaceWith(answer.querySelector("main"));
  } catch (error) {
    status.textContent = `Nothing was brought in: ${error.message}`;
    folder.disabled = false;
  }
});

const utc = document.querySelector("[data-utc]");
if (utc && new Date().getTimezoneOffset() !== 0) {
  utc.querySelector("[data-zone]").textContent = Intl.DateTimeFormat().resolvedOptions().timeZone;
  utc.hidden = false;
}
