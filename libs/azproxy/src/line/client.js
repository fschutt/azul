// The line of a page to its own site: one WebSocket with many streams, for the PHP in the browser and for every other script of the site.
// Served by azproxy; no dependency. It runs in a page, in a worker and in a service worker (importScripts("/_azl/line.js")).
//
//   const stream = azl.line.open({ kind: "sql" });       // connects when nothing is connected
//   await stream.opened; await stream.write(bytes); const bytes = await stream.read();   // null: the other side has ended
//   const answer = await azl.line.call("checkout.begin", { cart_id: 7 });
//   await azl.line.mail({ to: "self", subject: "Hello", text: "..." });
//
// window.azl is one object for all scripts of the proxy: each one adds its own names to it, none replaces it. This one adds line.
(function (root) {
  "use strict";
  var azl = root.azl || (root.azl = {});
  if (azl.line) return;

  var CREDIT = 65536, PIECE = 65536;
  var OPEN = 1, OPENED = 2, DATA = 3, WINDOW = 4, END = 5, CLOSE = 6, TOKEN = 7, HELLO = 8, LEAVE = 9;
  // Without a stream the socket is closed after this time; in a tab that nobody sees sooner.
  var IDLE_MS = 60000, HIDDEN_MS = 5000;
  // A stream waits for the connection as long as this, over all tries.
  var WAIT_MS = 15000;
  var text = new TextEncoder(), read = new TextDecoder();

  function failed(code, message, after) {
    var error = new Error(message || code);
    error.code = code;
    if (after) error.retryAfter = after;
    return error;
  }
  function later(ms) { return new Promise(function (go) { setTimeout(go, ms); }); }
  function parse(bytes) {
    try { return bytes.length ? JSON.parse(read.decode(bytes)) : {}; } catch (_) { return {}; }
  }
  function hidden() { return Boolean(root.document && root.document.visibilityState === "hidden"); }

  // ---- The token of a visitor who has signed in. The page never sees it.
  var token = { text: null, until: 0, none: false };
  var asking = null;
  function askToken() {
    if (token.none || Date.now() < token.until) return Promise.resolve(token.text);
    asking = asking || root.fetch("/_azl/auth/token", { method: "POST", credentials: "same-origin", cache: "no-store", headers: { "Content-Type": "application/json" }, body: "{}" }).then(function (reply) {
      // A site without a sign-in has no such address.
      if (reply.status === 404) { token.none = true; return {}; }
      if (!reply.ok) throw failed("AZ_AWAY", "the sign-in does not answer");
      return reply.json();
    }).then(function (answer) {
      token.text = answer.signedIn && answer.token ? answer.token : null;
      token.until = Date.now() + (token.text ? Math.max(5, answer.expiresIn - 60) : 60) * 1000;
      return token.text;
    }).finally(function () { asking = null; });
    return asking;
  }
  function forgetToken() { token.text = null; token.until = 0; }

  // ---- The socket.
  var now = null;        // the connection that takes new streams
  var connecting = null; // the promise of the next one
  var tries = 0, notBefore = 0, off = false;

  function connect() {
    if (off) return Promise.reject(failed("AZ_OFF", "the line of this site is switched off"));
    if (now && !now.leaving) return Promise.resolve(now);
    connecting = connecting || later(Math.max(0, notBefore - Date.now())).then(askToken).then(dial).finally(function () { connecting = null; });
    return connecting;
  }

  function dial(word) {
    return new Promise(function (good, bad) {
      var socket = new root.WebSocket((root.location.protocol === "http:" ? "ws://" : "wss://") + root.location.host + "/_azl/line", word ? ["azl.v1", "azl.token." + word] : ["azl.v1"]);
      var connection = { socket: socket, streams: new Map(), last: 0, hello: null, leaving: false, idle: null, renew: null };
      socket.binaryType = "arraybuffer";
      socket.onmessage = function (event) {
        if (!(event.data instanceof ArrayBuffer) || event.data.byteLength < 5) return;
        var kind = new Uint8Array(event.data, 0, 1)[0], id = new DataView(event.data).getUint32(1), body = new Uint8Array(event.data, 5);
        if (id === 0) {
          if (kind === HELLO) {
            connection.hello = parse(body);
            tries = 0;
            if (!now || now.leaving) now = connection;
            rest(connection);
            renewLater(connection);
            good(connection);
          } else if (kind === LEAVE) {
            connection.leaving = true;
            if (now === connection) now = null;
            // Many pages hear this at once: each comes back at a time of its own, and only when it needs to.
            notBefore = Date.now() + (Number(parse(body).retry_ms) || 0);
          }
          return;
        }
        var stream = connection.streams.get(id);
        if (stream) stream._take(kind, body);
      };
      socket.onclose = function (event) {
        clearTimeout(connection.idle);
        clearTimeout(connection.renew);
        if (now === connection) now = null;
        var why = event.code === 4401 ? "AZ_TOKEN" : event.code === 4403 ? "AZ_OFF" : event.code === 4429 ? "AZ_LIMIT" : "AZ_LINE_LOST";
        if (event.code === 4401) forgetToken();
        if (event.code === 4403) off = true;
        if (event.code !== 1000 && event.code !== 1001 && event.code !== 4408) {
          tries += 1;
          // Twice as long after each failure, at most half a minute, and never all pages at the same moment.
          var wait = Math.min(30000, 250 * Math.pow(2, tries)) * (0.5 + Math.random() / 2);
          notBefore = Math.max(notBefore, Date.now() + (event.code === 4401 && tries < 2 ? 0 : event.code === 4429 ? Math.max(wait, 10000) : wait));
        }
        var error = failed(why, "the connection to the site ended");
        connection.streams.forEach(function (stream) { stream._over(error); });
        connection.streams.clear();
        bad(error);
      };
    });
  }

  function send(connection, kind, id, body) {
    var frame = new Uint8Array(5 + body.length);
    frame[0] = kind;
    new DataView(frame.buffer).setUint32(1, id);
    frame.set(body, 5);
    if (connection.socket.readyState === 1) connection.socket.send(frame);
  }

  // A socket that nobody uses is closed after a while; the next stream opens a new one.
  function rest(connection) {
    clearTimeout(connection.idle);
    if (connection.streams.size) return;
    connection.idle = setTimeout(function () {
      if (!connection.streams.size) connection.socket.close(1000);
    }, connection.leaving ? 0 : hidden() ? HIDDEN_MS : IDLE_MS);
  }
  if (root.document) root.document.addEventListener("visibilitychange", function () { if (now) rest(now); });

  // The socket lives as long as its token, so a newer one is sent before that ends.
  function renewLater(connection) {
    clearTimeout(connection.renew);
    if (!connection.hello.signed_in) return;
    connection.renew = setTimeout(function () {
      if (!connection.streams.size) return;
      askToken().then(function (word) {
        if (word) send(connection, TOKEN, 0, text.encode(word));
      }).catch(function () { renewLater(connection); });
    }, Math.max(1000, token.until - Date.now() + 100));
  }

  // ---- A stream.
  function Stream(what) {
    var self = this;
    this.what = what;
    this._connection = null;
    this._id = 0;
    this._pieces = [];
    this._readers = [];
    this._ended = false;     // the other side sends no more
    this._done = false;      // the stream is over
    this._error = null;
    this._credit = CREDIT;
    this._owed = 0;
    this._writes = [];
    this._finish = false;
    this.opened = new Promise(function (good, bad) { self._opened = good; self._unopened = bad; });
    this.closed = new Promise(function (good, bad) { self._closed = good; self._broken = bad; });
    // Whoever does not look at them is not told by the browser.
    this.opened.catch(function () {});
    this.closed.catch(function () {});
  }
  Stream.prototype._start = function (connection) {
    if (this._done) return;
    this._connection = connection;
    this._id = connection.last += 1;
    connection.streams.set(this._id, this);
    clearTimeout(connection.idle);
    send(connection, OPEN, this._id, text.encode(JSON.stringify(this.what)));
    this._push();
  };
  Stream.prototype._push = function () {
    if (!this._connection || this._done) return;
    while (this._writes.length && this._credit > 0) {
      var write = this._writes[0], count = Math.min(PIECE, this._credit, write.bytes.length - write.at);
      if (write.whole && count < write.bytes.length) return;
      if (count > 0) send(this._connection, DATA, this._id, write.bytes.subarray(write.at, write.at + count));
      write.at += count;
      this._credit -= count;
      if (write.at === write.bytes.length) { this._writes.shift(); write.good(); }
    }
    if (this._finish && !this._writes.length) { this._finish = false; send(this._connection, END, this._id, new Uint8Array(0)); }
  };
  Stream.prototype._take = function (kind, body) {
    if (kind === DATA) {
      this._pieces.push(body);
      this._serve();
    } else if (kind === OPENED) {
      this._opened(parse(body));
    } else if (kind === WINDOW && body.length === 4) {
      this._credit += new DataView(body.buffer, body.byteOffset).getUint32(0);
      this._push();
    } else if (kind === END) {
      this._ended = true;
      this._serve();
    } else if (kind === CLOSE) {
      var why = parse(body), connection = this._connection;
      connection.streams.delete(this._id);
      this._over(why.error ? failed(why.error, why.message, why.retry_after) : null);
      rest(connection);
    }
  };
  Stream.prototype._over = function (error) {
    if (this._done) return;
    this._done = this._ended = true;
    this._error = error;
    if (error) { this._unopened(error); this._broken(error); } else { this._opened({}); this._closed(); }
    this._writes.splice(0).forEach(function (write) { if (error) write.bad(error); else write.good(); });
    this._serve();
  };
  // Gives what is there to the ones who wait, in their order: first the bytes, then the end or the reason.
  Stream.prototype._serve = function () {
    while (this._readers.length) {
      if (this._pieces.length) {
        var piece = this._pieces.shift();
        this._owed += piece.length;
        if (this._owed >= CREDIT / 2 && !this._ended && !this._done) {
          var credit = new Uint8Array(4);
          new DataView(credit.buffer).setUint32(0, this._owed);
          this._owed = 0;
          send(this._connection, WINDOW, this._id, credit);
        }
        this._readers.shift().good(piece);
      } else if (this._error) {
        this._readers.shift().bad(this._error);
      } else if (this._ended) {
        this._readers.shift().good(null);
      } else {
        return;
      }
    }
  };
  Stream.prototype.read = function () {
    var self = this;
    return new Promise(function (good, bad) { self._readers.push({ good: good, bad: bad }); self._serve(); });
  };
  Stream.prototype.write = function (bytes) {
    var self = this;
    if (this._done) return Promise.reject(this._error || failed("AZ_CLOSED", "the stream is closed"));
    if (!bytes.length) return Promise.resolve();
    return new Promise(function (good, bad) {
      // The bytes are copied: they may be a piece of the memory of a program that goes on.
      self._writes.push({ bytes: bytes.slice(), at: 0, whole: self.what.kind === "udp", good: good, bad: bad });
      self._push();
    });
  };
  Stream.prototype.end = function () { this._finish = true; this._push(); };
  Stream.prototype.cancel = function () {
    if (this._done) return;
    var connection = this._connection;
    if (connection) {
      send(connection, CLOSE, this._id, new Uint8Array(0));
      connection.streams.delete(this._id);
    }
    this._pieces = [];
    this._over(null);
    if (connection) rest(connection);
  };

  function open(what) {
    var stream = new Stream(what), until = Date.now() + WAIT_MS;
    (function next() {
      if (stream._done) return;
      connect().then(function (connection) {
        // The page signed in or out since the socket was opened: the next one is of the visitor of now.
        return askToken().then(function (word) {
          if (Boolean(word) === Boolean(connection.hello.signed_in) || connection.leaving) return connection;
          connection.leaving = true;
          if (now === connection) now = null;
          rest(connection);
          return connect();
        });
      }).then(function (connection) { stream._start(connection); }).catch(function (error) {
        if (error.code === "AZ_OFF" || error.code === "AZ_LIMIT" || Math.max(Date.now(), notBefore) >= until) stream._over(error.code ? error : failed("AZ_AWAY", "the site does not answer"));
        else next();
      });
    })();
    return stream;
  }

  function join(pieces) {
    var size = pieces.reduce(function (sum, piece) { return sum + piece.length; }, 0), out = new Uint8Array(size), at = 0;
    pieces.forEach(function (piece) { out.set(piece, at); at += piece.length; });
    return out;
  }
  // Sends one JSON object and gives the bytes of the answer.
  function ask(what, value) {
    var stream = open(what), pieces = [];
    stream.write(text.encode(JSON.stringify(value))).catch(function () {});
    stream.end();
    return (function more() {
      return stream.read().then(function (piece) {
        if (!piece) return join(pieces);
        pieces.push(piece);
        return more();
      });
    })();
  }

  // ---- For the PHP runtime: open(kind, name, port) -> { read, write, close }.
  function words(value) {
    // =?utf-8?B?...?= and =?utf-8?Q?...?=, as PHP writes a subject that is not ASCII.
    return String(value).replace(/\?=\s+=\?/g, "?==?").replace(/=\?([\w-]+)\?([bq])\?([^?]*)\?=/gi, function (all, set, how, coded) {
      try { return new TextDecoder(set).decode(how.toLowerCase() === "b" ? base64(coded) : quoted(coded.replace(/_/g, " "))); } catch (_) { return all; }
    });
  }
  function base64(coded) { return Uint8Array.from(root.atob(coded.replace(/\s+/g, "")), function (letter) { return letter.charCodeAt(0); }); }
  function quoted(coded) {
    var out = [];
    coded = coded.replace(/=\r?\n/g, "");
    for (var at = 0; at < coded.length; at++) {
      var hex = coded[at] === "=" ? parseInt(coded.substr(at + 1, 2), 16) : NaN;
      if (isNaN(hex)) out.push.apply(out, text.encode(coded[at]));
      else { out.push(hex); at += 2; }
    }
    return new Uint8Array(out);
  }
  function addresses(value) {
    return String(value || "").split(",").map(function (one) {
      var inside = /<([^<>]+)>\s*$/.exec(one);
      return (inside ? inside[1] : one).trim();
    }).filter(Boolean);
  }
  // What mail() was given becomes the mail of the line. The server writes the headers, so only what it can use is read here.
  function letter(given) {
    var fields = {};
    var lines = Array.isArray(given.headers) ? given.headers : String(given.headers || "").replace(/\r?\n[ \t]+/g, " ").split(/\r?\n/);
    lines.forEach(function (line) {
      var at = line.indexOf(":");
      if (at > 0) fields[line.slice(0, at).trim().toLowerCase()] = line.slice(at + 1).trim();
    });
    var kind = fields["content-type"] || "text/plain", coding = (fields["content-transfer-encoding"] || "").toLowerCase(), body = String(given.body || "");
    if (!/^text\/(plain|html)\b/i.test(kind)) throw failed("AZ_BAD_REQUEST", "a mail of the browser is one text or one HTML page, without attachments");
    if (fields.cc || fields.bcc) throw failed("AZ_BAD_REQUEST", "a mail of the browser has no Cc and no Bcc");
    if (coding === "base64") body = read.decode(base64(body));
    if (coding === "quoted-printable") body = read.decode(quoted(body));
    var mail = { to: addresses(given.to), subject: words(given.subject || "") };
    mail[/^text\/html/i.test(kind) ? "html" : "text"] = body;
    var reply = addresses(fields["reply-to"])[0];
    if (reply) mail.reply_to = reply;
    return mail;
  }
  function phpMail() {
    // One answer: for the one who waits already, or for the next one who asks. After it the stream is at its end.
    var answer = new Promise(function (go) { say = function (value) { go(text.encode(JSON.stringify(value))); }; }), say;
    return {
      write: function (bytes) {
        Promise.resolve().then(function () { return line.mail(letter(JSON.parse(read.decode(bytes)))); }).then(function () { say({ ok: true }); }, function (error) { say({ ok: false, code: error.code || "AZ_BAD_REQUEST", message: error.message }); });
      },
      read: function () {
        var given = answer;
        answer = Promise.resolve(null);
        return given;
      },
      close: function () {}
    };
  }
  function php(kind, name, port) {
    if (kind === "mail") return Promise.resolve(phpMail());
    var stream = kind === "mysql" ? open({ kind: "sql" }) : open(port ? { kind: kind, to: name + ":" + port } : { kind: kind, name: name });
    return stream.opened.then(function () {
      return {
        read: function () { return stream.read(); },
        write: function (bytes) { stream.write(bytes).catch(function () {}); },
        close: function () { stream.cancel(); }
      };
    });
  }

  var line = azl.line = {
    open: open,
    call: function (name, input) { return ask({ kind: "call", name: name }, input || {}).then(function (bytes) { return JSON.parse(read.decode(bytes)); }); },
    mail: function (mail) { return ask({ kind: "mail" }, mail).then(function () {}); },
    kinds: function () { return connect().then(function (connection) { return connection.hello.kinds.slice(); }); },
    php: php
  };
  if (typeof root.dispatchEvent === "function" && root.document) root.dispatchEvent(new Event("azl-line"));
})(typeof self !== "undefined" ? self : globalThis);
