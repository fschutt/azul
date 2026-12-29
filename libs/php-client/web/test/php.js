// The runtime as the tests of host.js see it: the interface of libs/php-client/runtime/js/php.js, without PHP.
export const calls = { started: null, runs: [] };
export let next = { answer: null };

export function readPak(bytes) {
  const text = new TextDecoder().decode(bytes);
  const [head, ...rest] = text.split("\n");
  const size = Number(/^AZLPAK1 (\d+)$/.exec(head)[1]);
  return { list: bytes.subarray(head.length + 1, head.length + 1 + size), data: bytes.subarray(head.length + 1 + size), rest };
}

export class Php {
  static async start(options) {
    calls.started = options;
    await (await options.module).arrayBuffer();
    return new Php();
  }
  async run(request) {
    calls.runs.push(request);
    const answer = typeof next.answer === "function" ? await next.answer(request) : next.answer;
    return { status: 200, headers: [["Content-Type", "text/html"]], body: new TextEncoder().encode("<html><head></head><body>x"), exit: 0, log: "", stopped: null, ...answer };
  }
}
