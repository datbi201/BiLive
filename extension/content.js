function findSourceTextarea() {
  return (
    document.querySelector('textarea[aria-label]') ||
    document.querySelector("textarea")
  );
}

// Use textContent (not innerText) so occluded/background DOM nodes are read without requiring paint/layout.
function readTranslatedText() {
  const lineWrappers = Array.from(document.querySelectorAll('span[jsname="jqKxS"]'));
  if (lineWrappers.length > 0) {
    const lines = lineWrappers
      .map((el) => {
        const parts = Array.from(el.querySelectorAll('span[jsname="W297wb"]'));
        if (parts.length > 0) {
          return parts
            .map((p) => (p.textContent || "").trim())
            .filter(Boolean)
            .join(" ");
        }
        return (el.textContent || "").trim();
      })
      .filter((t) => t && t !== "Translating..." && t !== "Đang dịch...");
    if (lines.length > 0) return lines.join("\n");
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
  try {
    textarea.dispatchEvent(
      new InputEvent("input", {
        bubbles: true,
        cancelable: true,
        inputType: "insertText",
        data: value,
      })
    );
  } catch (_e) {
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
  }
  textarea.dispatchEvent(new Event("change", { bubbles: true }));
}

chrome.runtime.onConnect.addListener((port) => {
  if (port.name !== "bilive_job") return;
  let observer = null;

  const cleanup = () => {
    if (observer) {
      observer.disconnect();
      observer = null;
    }
  };

  port.onDisconnect.addListener(cleanup);

  port.onMessage.addListener((msg) => {
    cleanup();
    if (!msg) return;

    const expectChange = msg.type === "TRANSLATE_IN_PLACE";
    let prevOut = "";

    if (expectChange) {
      const ta = findSourceTextarea();
      if (!ta) {
        port.postMessage({
          type: "ERROR",
          error: "Không tìm thấy ô nhập liệu trên trang Google Translate.",
        });
        return;
      }
      const incoming = String(msg.text || "");
      const prevSource = (ta.value || "").trim();
      prevOut = readTranslatedText();

      if (prevSource === incoming.trim() && prevOut) {
        port.postMessage({ type: "DONE", translated: prevOut });
        return;
      }
      setNativeTextareaValue(ta, incoming);
    }

    const pushIfReady = () => {
      const current = readTranslatedText();
      if (!current) return;
      if (expectChange && prevOut && current === prevOut) return;
      port.postMessage({
        type: "CANDIDATE",
        translated: current,
        hidden: Boolean(document.hidden),
      });
    };

    observer = new MutationObserver(() => pushIfReady());
    observer.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
    });

    // Notify background immediately of visibility state + any already-rendered output
    port.postMessage({
      type: "STARTED",
      hidden: Boolean(document.hidden),
    });
    pushIfReady();
  });
});
