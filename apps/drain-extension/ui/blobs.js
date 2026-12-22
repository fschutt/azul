// Chromium's background has no blob addresses, and a data: address holds the whole file: the browser writes it into its profile with the
// download. This page (it is never shown) makes a blob address for the background, which names the file and holds nothing of it.
const api = globalThis.browser || globalThis.chrome;
api.runtime.onMessage.addListener((msg, sender, reply) => {
  // only the background asks: it has no tab
  if (sender.id !== api.runtime.id || sender.tab) return false;
  if (msg?.type === "drain-blob" && typeof msg.dataUrl === "string") {
    const bytes = Uint8Array.from(atob(msg.dataUrl.slice(msg.dataUrl.indexOf(",") + 1)), (c) => c.charCodeAt(0));
    // with this type the browser keeps the name it is given; without one it makes drain.json a drain.txt
    reply({ url: URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" })) });
  } else if (msg?.type === "drain-blob-done" && typeof msg.url === "string") {
    URL.revokeObjectURL(msg.url);
    reply({ ok: true });
  }
  return false;
});
