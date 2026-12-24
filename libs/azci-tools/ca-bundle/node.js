// The authorities of node in a guest of azci: those of the one CA file, in place of the list inside the program. NODE_EXTRA_CA_CERTS adds to them,
// as node documents it. The modes of files are in modes.js. Loaded by NODE_OPTIONS=--require, so child processes have it too. It prints nothing.
"use strict";
{
  const tls = require("tls");
  if (typeof tls.setDefaultCACertificates === "function") {
    const file = "/etc/ssl/certs/ca-certificates.crt";
    const read = (name) => {
      try {
        return require("fs").readFileSync(name, "utf8").match(/-----BEGIN CERTIFICATE-----[^-]+-----END CERTIFICATE-----/g) || [];
      } catch {
        return []; // without the file nothing is trusted: the list inside the program may hold an authority that was dropped
      }
    };
    const extra = process.env.NODE_EXTRA_CA_CERTS;
    tls.setDefaultCACertificates(extra && extra !== file ? [...read(file), ...read(extra)] : read(file));
  }
}
require("./modes.js");
