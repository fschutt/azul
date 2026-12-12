# Network, loopback and local stack

The same simulators can be reached in two ways. Both go through the `Transport` trait of `azlin-storage`, which is the seam of every HTTP call of the app.

## The virtual network (`src/net.rs`)

No sockets. Each host name is registered with a simulator. A call to a name nobody registered fails like a mistyped name (`dns failed`). Calls are listed, so a test can ask which calls were made. A host can be broken on purpose: its calls fail before they reach the simulator.

Use it for tests that must be fast and exact.

## The loopback client (`src/loopback.rs`)

Real HTTP over a real socket. One request per connection, with the limits of the call: the overall time and the cap of the answer. An answer longer than the cap is an error and is never cut short.

It refuses to call anything that is not on this machine. An address must be `http` on `127.0.0.1`, `[::1]` or `localhost`, or a name that was routed with `with_route`. A routed name goes to its loopback port whatever the scheme says. So the app asks `https://api.cloudflare.com/...` as it does in production, and the call reaches the simulator on a port. The `Host` header carries the name. A route to an address outside the loopback is refused when it is made.

There is no TLS, no redirect following and no proxy.

## The local stack (`src/stack.rs`)

The test DNS server, the signing service with a throw-away key, a Domain Connect provider and a Cloudflare API, each on a port of `127.0.0.1`. The program is `azworkspace-sim stack`.

`LocalConfig` is the dev-only file that says where the stack is: the address of the signing service, the resolver, the routed names, the domain, the server address and a made-up Cloudflare token. It is read with `LocalConfig::from_json`, which refuses a file that points outside this machine: an `https` signing address, a resolver or route that is not on the loopback, a wrong format.

Production code has no such object. It builds the signing client with `HttpSigner::production`, which allows `https` only, and it uses the system's resolvers and the real transport. The testbeds are not a dependency of the app.

## Known deviations

- Provider pages and the signing service are served by a small HTTP server that reads one request per connection. A real server keeps connections open.
- The routed names do not need DNS or TLS. A mistake in either is not found here.

## Tests that use it

- `loopback_tests.rs`: the client against real servers: the request on the wire, the routes, the refused addresses, the cap, the timeout, a server that is not HTTP, a chunked answer.
- `stack_tests.rs`: the one-click journey for every provider over real sockets, the Cloudflare API beside it, the return page and the logo, a refused link, and the file of the stack.

## What it does not prove

It does not prove TLS, certificates, the real DNS or any behaviour of a real network. The own-server test in [real-server.md](real-server.md) covers the install on a real computer.
