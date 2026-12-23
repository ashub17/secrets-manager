import { fillLogin } from "./fill.js";

const HOST = "com.secrets_manager.browser";

const MESSAGES = {
  closed: "Open Secrets Manager and unlock it, then click here again.",
  locked: "Unlock Secrets Manager, then click here again.",
  approve: "Allow this browser in the Secrets Manager window, then click here again.",
  missing: "That login has changed. Click here again.",
  insecure: "This page isn't secure (HTTPS), so logins can't be filled in here.",
};

const message = document.getElementById("message");
const list = document.getElementById("logins");

function say(text) {
  message.textContent = text;
}

/** Asks the app, or explains why it can't answer and returns null. */
async function ask(request, expected) {
  let reply;
  try {
    reply = await chrome.runtime.sendNativeMessage(HOST, request);
  } catch (error) {
    console.error(error);
    say("Chrome can't reach Secrets Manager. Set up the browser helper as the README describes.");
    return null;
  }
  if (reply.status === expected) return reply;
  list.replaceChildren();
  say(MESSAGES[reply.status] ?? "Secrets Manager gave an unexpected answer. Update both parts.");
  return null;
}

async function fill(tabId, documentId, url, id) {
  const login = await ask({ type: "get", url, id }, "login");
  if (!login) return;
  try {
    // Naming the document means a page that has since changed gets nothing.
    const [{ result: filled }] = await chrome.scripting.executeScript({
      target: { tabId, documentIds: [documentId] },
      func: fillLogin,
      args: [login.username, login.password],
    });
    if (filled) window.close();
    else say("There's no login form to fill in on this page.");
  } catch {
    say("The page changed. Click here again.");
  }
}

async function start() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  let page;
  try {
    [page] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => location.origin,
    });
  } catch {
    say("Logins can't be filled in on this page.");
    return;
  }
  const { result: url, documentId } = page;
  if (!url.startsWith("https://")) {
    say(MESSAGES.insecure);
    return;
  }
  const { host } = new URL(url);
  document.getElementById("site").textContent = host;

  const reply = await ask({ type: "find", url }, "found");
  if (!reply) return;
  if (reply.logins.length === 0) {
    say(`No logins saved for this site. To add one, set its website to ${host} in Secrets Manager.`);
    return;
  }
  say("");
  for (const { id, name, username } of reply.logins) {
    const button = document.createElement("button");
    for (const text of [name, username || "No username"]) {
      const line = document.createElement("span");
      line.textContent = text;
      button.append(line);
    }
    button.addEventListener("click", () => fill(tab.id, documentId, url, id));
    const item = document.createElement("li");
    item.append(button);
    list.append(item);
  }
  list.querySelector("button").focus();
}

start();
