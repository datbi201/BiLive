const BRIDGE_URL = "http://127.0.0.1:17890";
let pollingRunning = false;

async function findGoogleTranslateTab() {
  const active = await chrome.tabs.query({
    url: "https://translate.google.com/*",
    active: true,
  });
  if (active.length > 0) return active[0];
  const all = await chrome.tabs.query({ url: "https://translate.google.com/*" });
  return all.length > 0 ? all[0] : null;
}

function waitForTabComplete(tabId, timeoutMs = 7000) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      chrome.tabs.onUpdated.removeListener(onUpdated);
      reject(new Error("Tab Google Translate tải quá lâu."));
    }, timeoutMs);

    function onUpdated(id, info) {
      if (id === tabId && info.status === "complete") {
        clearTimeout(timer);
        chrome.tabs.onUpdated.removeListener(onUpdated);
        setTimeout(resolve, 250);
      }
    }
    chrome.tabs.onUpdated.addListener(onUpdated);
  });
}

async function sendTabMessageWithRetry(tabId, payload) {
  try {
    return await chrome.tabs.sendMessage(tabId, payload);
  } catch (_e) {
    // Tab might have been open before extension was installed/reloaded; inject content.js dynamically
    await chrome.scripting?.executeScript?.({
      target: { tabId },
      files: ["content.js"],
    }).catch(() => {});
    return await chrome.tabs.sendMessage(tabId, payload);
  }
}

async function handleJob(job) {
  try {
    const tab = await findGoogleTranslateTab();
    if (!tab || !tab.id) {
      throw new Error("Không tìm thấy tab https://translate.google.com đang mở.");
    }

    let needsNav = true;
    try {
      const parsed = new URL(tab.url || "");
      const sl = parsed.searchParams.get("sl");
      const tl = parsed.searchParams.get("tl");
      const op = parsed.searchParams.get("op");
      if (sl === job.sl && tl === job.tl && (!op || op === "translate")) {
        needsNav = false;
      }
    } catch (_e) {
      needsNav = true;
    }

    let response;
    if (needsNav) {
      const targetUrl =
        `https://translate.google.com/?sl=${encodeURIComponent(job.sl)}` +
        `&tl=${encodeURIComponent(job.tl)}` +
        `&text=${encodeURIComponent(job.text)}` +
        `&op=translate`;
      await chrome.tabs.update(tab.id, { url: targetUrl });
      await waitForTabComplete(tab.id);
      response = await chrome.tabs.sendMessage(tab.id, {
        type: "READ_TRANSLATION",
        expectedText: job.text,
        jobId: job.id,
      });
    } else {
      response = await sendTabMessageWithRetry(tab.id, {
        type: "TRANSLATE_IN_PLACE",
        text: job.text,
        jobId: job.id,
      });
    }

    await fetch(`${BRIDGE_URL}/result`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: job.id,
        translated: response?.translated ?? "",
        error: response?.error ?? null,
      }),
    });
  } catch (err) {
    await fetch(`${BRIDGE_URL}/result`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        id: job.id,
        translated: null,
        error: err?.message || String(err),
      }),
    }).catch(() => {});
  }
}

async function pollLoop() {
  if (pollingRunning) return;
  pollingRunning = true;
  try {
    while (true) {
      try {
        const tabs = await chrome.tabs.query({ url: "https://translate.google.com/*" });
        const hasTab = tabs.length > 0 ? "1" : "0";
        const resp = await fetch(`${BRIDGE_URL}/poll?tab=${hasTab}`);
        if (resp.ok) {
          const data = await resp.json();
          if (data && data.job) {
            await handleJob(data.job);
          }
        } else {
          await new Promise((r) => setTimeout(r, 1500));
        }
      } catch (_err) {
        // BiLive desktop app is not running yet; retry gently
        await new Promise((r) => setTimeout(r, 1500));
      }
    }
  } finally {
    pollingRunning = false;
  }
}

chrome.runtime.onInstalled.addListener(() => {
  chrome.alarms.create("bilive_keepalive", { periodInMinutes: 0.4 });
  pollLoop();
});

chrome.runtime.onStartup.addListener(() => {
  chrome.alarms.create("bilive_keepalive", { periodInMinutes: 0.4 });
  pollLoop();
});

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === "bilive_keepalive") {
    pollLoop();
  }
});

pollLoop();
