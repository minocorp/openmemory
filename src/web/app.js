for (const button of document.querySelectorAll("button[data-copy]")) {
  button.hidden = false;
  button.addEventListener("click", async () => {
    await navigator.clipboard.writeText(button.dataset.copy);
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
