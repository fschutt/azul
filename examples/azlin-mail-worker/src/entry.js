// What Cloudflare runs (`main` of wrangler.toml): the Worker of worker.js with the suite 5 module
// that `build-wasm.sh` made. Wrangler bundles a `.wasm` import as a compiled WebAssembly.Module.
// The logic is in worker.js, which the tests run under Node (Node has no `.wasm` import).

import dropWasm from "./azlin_drop.wasm";
import { handler } from "./worker.js";

export default handler({ dropWasm });
