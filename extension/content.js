function findSourceTextarea() {
  return (
    document.querySelector('textarea[aria-label]') ||
    document.querySelector("textarea")
  );
}

function readTranslatedText() {
  const lineWrappers = Array.from(document.querySelectorAll('span[jsname="jqKxS"]'));
  if (lineWrappers.length > 0) {
    const text = lineWrappers
      .map((el) => (el.innerText || "").trim())
      .filter((t) => t && t !== "Translating..." && t !== "Đang dịch...")
      .join("\n");
    if (text) return text;
  }

  const spans = Array.from(document.querySelectorAll('span[jsname="W297wb"]'));
  if (spans.length > 0) {
    const text = spans
      .map((el) => (el.textContent || "").trim())
      .filter((t) => t && t !== "Translating..." && t !== "Đang dịch...")
      .join(" ");
    if (text) return text;
  }

  return "";
}

function setNativeTextareaValue(textarea, value) {
  const proto = Object.getOwnPropertyDescriptor(
    window.HTMLTextAreaElement.prototype,
    "value"
  );
  if (proto && proto.set) {
    proto.set.call(textarea, value);
  } else {
    textarea.value = value;
  }
  textarea.dispatchEvent(new Event("input", { bubbles: true }));
  textarea.dispatchEvent(new Event("change", { bubbles: true }));
}

function waitForStableTranslation(prevText, expectChange, timeoutMs = 6500) {
  return new Promise((resolve, reject) => {
    let settledTimer = null;
    let done = false;

    const finish = (val, err) => {
      if (done) return;
      done = true;
      clearTimeout(hardTimer);
      if (settledTimer) clearTimeout(settledTimer);
      observer.disconnect();
      if (err) reject(err);
      else resolve(val);
    };

    const hardTimer = setTimeout(() => {
      const current = readTranslatedText();
      if (current) finish(current, null);
      else finish(null, new Error("Không đọc được kết quả dịch trên trang Google Translate."));
    }, timeoutMs);

    const scheduleCheck = () => {
      const current = readTranslatedText();
      if (!current) return;
      if (expectChange && prevText && current === prevText) {
        return;
      }
      if (settledTimer) clearTimeout(settledTimer);
      settledTimer = setTimeout(() => {
        const latest = readTranslatedText();
        if (latest) finish(latest, null);
      }, 140);
    };

    const observer = new MutationObserver(() => scheduleCheck());
    observer.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
    });

    scheduleCheck();
  });
}

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg?.type === "TRANSLATE_IN_PLACE") {
    (async () => {
      try {
        const ta = findSourceTextarea();
        if (!ta) {
          sendResponse({ error: "Không tìm thấy ô nhập liệu trên trang Google Translate." });
          return;
        }
        const incoming = String(msg.text || "");
        const prevSource = (ta.value || "").trim();
        const prevOut = readTranslatedText();

        if (prevSource === incoming.trim() && prevOut) {
          sendResponse({ translated: prevOut, error: null });
          return;
        }

        setNativeTextareaValue(ta, incoming);
        const translated = await waitForStableTranslation(prevOut, prevSource !== incoming.trim());
        sendResponse({ translated, error: null });
      } catch (e) {
        sendResponse({ translated: null, error: e?.message || String(e) });
      }
    })();
    return true;
  }

  if (msg?.type === "READ_TRANSLATION") {
    (async () => {
      try {
        const translated = await waitForStableTranslation("", false);
        sendResponse({ translated, error: null });
      } catch (e) {
        sendResponse({ translated: null, error: e?.message || String(e) });
      }
    })();
    return true;
  }

  return false;
});
