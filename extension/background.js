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
        setTimeout(resolve, 200);
      }
    }
    chrome.tabs.onUpdated.addListener(onUpdated);
  });
}

async function ensureContentScript(tabId) {
  try {
    return chrome.tabs.connect(tabId, { name: "bilive_job" });
  } catch (_e) {
    await chrome.scripting
      ?.executeScript?.({
        target: { tabId },
        files: ["content.js"],
      })
      .catch(() => {});
    return chrome.tabs.connect(tabId, { name: "bilive_job" });
  }
}

function runJobOverPort(tabId, payload, allowInject = true) {
  return new Promise(async (resolve, reject) => {
    let port;
    let settleTimer = null;
    let hardTimer = null;
    let latestText = "";
    let tabHidden = false;
    let started = false;
    let finished = false;

    const finish = (val, err) => {
      if (finished) return;
      finished = true;
      if (settleTimer) clearTimeout(settleTimer);
      if (hardTimer) clearTimeout(hardTimer);
      try {
        port?.disconnect();
      } catch (_e) {}
      if (err) reject(err);
      else resolve(val);
    };

    try {
      port = chrome.tabs.connect(tabId, { name: "bilive_job" });
    } catch (e) {
      finish(null, e);
      return;
    }

    // Service worker timers are NOT throttled when the Chrome window is occluded!
    hardTimer = setTimeout(() => {
      if (latestText) {
        finish(latestText, null);
      } else if (tabHidden) {
        finish(
          null,
          new Error(
            "Chrome đang tạm dừng tab Google Translate vì cửa sổ bị che khuất hoàn toàn (Window Occlusion). Hãy để hở 1 góc nhỏ cửa sổ Translate."
          )
        );
      } else {
        finish(
          null,
          new Error("Không đọc được kết quả dịch trên trang Google Translate.")
        );
      }
    }, 3500);

    port.onDisconnect.addListener(async () => {
      if (finished) return;
      if (!started && allowInject) {
        finished = true;
        if (settleTimer) clearTimeout(settleTimer);
        if (hardTimer) clearTimeout(hardTimer);
        try {
          await chrome.scripting?.executeScript?.({
            target: { tabId },
            files: ["content.js"],
          });
          const retryResult = await runJobOverPort(tabId, payload, false);
          resolve(retryResult);
        } catch (err) {
          reject(err);
        }
        return;
      }
      if (latestText) finish(latestText, null);
      else
        finish(
          null,
          new Error(
            "Mất kết nối tới tab Google Translate (hãy tải lại tab translate.google.com)."
          )
        );
    });

    port.onMessage.addListener((msg) => {
      if (!msg) return;
      if (msg.type === "STARTED") {
        started = true;
        tabHidden = Boolean(msg.hidden);
        return;
      }
      if (msg.type === "ERROR") {
        finish(null, new Error(msg.error || "Lỗi đọc trang Google Translate."));
        return;
      }
      if (msg.type === "DONE") {
        finish(msg.translated || "", null);
        return;
      }
      if (msg.type === "CANDIDATE") {
        latestText = msg.translated || "";
        tabHidden = Boolean(msg.hidden);
        if (settleTimer) clearTimeout(settleTimer);
        settleTimer = setTimeout(() => {
          if (latestText) finish(latestText, null);
        }, 140);
      }
    });

    port.postMessage(payload);
  });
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

    let translated;
    if (needsNav) {
      const targetUrl =
        `https://translate.google.com/?sl=${encodeURIComponent(job.sl)}` +
        `&tl=${encodeURIComponent(job.tl)}` +
        `&text=${encodeURIComponent(job.text)}` +
        `&op=translate`;
      await chrome.tabs.update(tab.id, { url: targetUrl });
      await waitForTabComplete(tab.id);
      translated = await runJobOverPort(tab.id, {
        type: "READ_TRANSLATION",
        expectedText: job.text,
        jobId: job.id,
      });
    } else {
      translated = await runJobOverPort(tab.id, {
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
        translated: translated ?? "",
        error: null,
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
