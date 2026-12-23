// Served in place of sw.js when the owner has switched the worker off. A browser asks for sw.js by itself, past the worker that is there, so this
// one arrives also where the old worker answers nothing any more. It deletes what was kept, removes itself, and loads the open tabs again.
"use strict";
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) =>
  event.waitUntil(
    (async () => {
      for (const name of await caches.keys()) if (name.startsWith("azl-")) await caches.delete(name);
      const tabs = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      await self.registration.unregister();
      await Promise.all(tabs.map((tab) => tab.navigate(tab.url.split("#")[0]).catch(() => {}))); // with it the browser would only scroll
    })(),
  ),
);
