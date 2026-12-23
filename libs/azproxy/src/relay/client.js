// The database client of a page: runs approved statements of the site through /_azl/sql. Served by azproxy; no dependency.
// A statement is named by its handle, SQL text is never sent:
//   const answer = await azl.sql("0123456789ab", ["term"]);   // { columns, rows, objects() }
// window.azl is one object for all scripts of the proxy: each one adds its own names to it, none replaces it. This one adds sql.
(function () {
  "use strict";
  var azl = window.azl || (window.azl = {});
  // The script of the sign-in brings azl.fetch, which adds the token of a visitor who signed in. It may load before this one or after.
  function send(body) {
    var options = { method: "POST", credentials: "same-origin", cache: "no-store", headers: { "Content-Type": "application/json" }, body: body };
    return azl.fetch ? azl.fetch("/_azl/sql", options) : window.fetch("/_azl/sql", options);
  }
  function objects() {
    var result = this;
    return result.rows.map(function (row) {
      var object = {};
      result.columns.forEach(function (column, at) { object[column.name] = row[at]; });
      return object;
    });
  }
  function later(seconds) {
    return new Promise(function (go) { setTimeout(go, seconds * 1000); });
  }
  // The yellow bar of the page (azl-check): it shows when an answer takes longer than a second, and counts down when the site stays busy.
  var numbers = 0;
  function bar(call, first, second) {
    var there = window.__azlBusy;
    if (there && typeof there[call] === "function") there[call](first, second);
  }
  azl.sql = function (handle, args, retries) {
    // A number of a browser is exact up to 2^53: a larger id comes as text, and goes back as text or as a BigInt.
    var body = JSON.stringify({ handle: handle, args: args || [] }, function (_, value) { return typeof value === "bigint" ? String(value) : value; });
    function run(left) {
      return send(body).then(function (answer) {
        return answer.json().catch(function () { return {}; }).then(function (result) {
          if (answer.ok && result.rows) {
            result.objects = objects;
            return result;
          }
          var wait = Number(answer.headers.get("Retry-After")) || 1;
          // The queue of the database was full: the statement did not run, so it may be sent again.
          if (answer.status === 503 && result.error === "AZ_BUSY" && left > 0) {
            return later(wait).then(function () { return run(left - 1); });
          }
          var error = new Error(result.message || "the server answered " + answer.status);
          error.code = result.error || "away";
          error.status = answer.status;
          error.retryAfter = wait;
          throw error;
        });
      });
    }
    var id = "sql" + (numbers += 1);
    bar("wait", id);
    return run(retries === undefined ? 2 : retries).then(function (result) {
      bar("done", id);
      return result;
    }, function (error) {
      bar("done", id);
      if (error.code === "AZ_BUSY") bar("busy", error.retryAfter);
      throw error;
    });
  };
  window.dispatchEvent(new Event("azl-sql"));
})();
