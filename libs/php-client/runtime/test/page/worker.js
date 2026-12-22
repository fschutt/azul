import { suites } from "/test/suites.js";

onmessage = async ({ data: [name, args] }) => {
  try {
    postMessage({ result: await suites[name](args) });
  } catch (error) {
    postMessage({ error: `${error?.message ?? error}\n${error?.stack ?? ""}` });
  }
};
