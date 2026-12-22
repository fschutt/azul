import { suites } from "/test/suites.js";

oninstall = () => skipWaiting();
onactivate = (event) => event.waitUntil(clients.claim());
onmessage = (event) => {
  const [name, args] = event.data;
  event.waitUntil(
    suites[name](args).then(
      (result) => event.ports[0].postMessage({ result }),
      (error) => event.ports[0].postMessage({ error: `${error?.message ?? error}\n${error?.stack ?? ""}` }),
    ),
  );
};
