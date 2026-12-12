# BuyVM: the order pages and the stock

The public order pages of BuyVM (FranTech) at `my.frantech.ca`, on the virtual network. The module is `src/buyvm_sim.rs`. The reader and the watcher of the app are `azworkspace_core::vm::stock`. The guided path is `azworkspace_core::vm::guided`.

BuyVM has no programming interface for ordering. So the app opens the order page in the user's own browser and reads one public page, the list of plans of a place, to see what is in stock. This is the only thing the app ever asks of BuyVM.

## Sources

- One request on 2026-12-09 to `https://my.frantech.ca/cart.php?gid=38` (New York, a public page). The trimmed copy is `fixtures/buyvm/cart_gid38_new-york_2026-12-09.html`. The block of plan cards is whole and unchanged; the head, the sidebar and the footer are cut. On that day 10 of the 11 plans said `0 Available` and one (the 2 GB plan) said `-1 Available`. Nothing was in stock. A count of zero or below is read as sold out.
- The places are the groups of the shop: `gid` 37 Las Vegas, 38 New York, 48 Miami, 39 Switzerland. The marketing site names others that the shop does not sell now.

## What it does

- Serves the page of a group with the plan cards in the layout of the real page: a name (`NY RYZEN KVM 2GB`), a price (`$10.00 USD/mo`), an order link (`cart.php?a=add&pid=1414`) and a stock line (`1 Available`).
- Serves the real page of New York as it was read (`serve_real_page`).
- The stock of every plan is set by the test. `0` or below is out of stock.
- On request: a 403 with a challenge page, a 200 with the challenge text, a 429 or a 503 with or without `Retry-After`, another status, and a page with no plan cards.
- Counts every request, keeps the `User-Agent` of each, and counts the requests that would put a plan into a cart (`a=add`).

## What the tests check

- The watcher asks at most once in five minutes in all, however often the window ticks, over a whole day.
- The places are asked in turn, and only the four known groups are ever asked. A place the user names is not.
- The app says what it is in the `User-Agent`.
- A refusal, a challenge, a lost call and a page with no plan make the next look later (the wait doubles up to an hour; a `Retry-After` is kept and cut at an hour) and say nothing about stock.
- A plan that comes into stock and is big enough and cheap enough is told once, a sell-out is told, and the next restock is told again.
- The watcher never puts a plan into a cart and sends no cookie and no login.

## Known deviations from the real service

- The shop is read for New York only. The other groups are generated in the same layout from the plans the app knows, with stock `0`.
- It is not known whether the real shop sends a challenge page to a program, with which status, or whether it sends `Retry-After`. The simulator plays several answers that are plausible.
- A restock on the real shop may be a stock number that goes from `0` to `1` and back in minutes: the small plans sell out the same day. The simulator changes a number when the test says so.
- The shop's layout can change. The reader finds the order links and reads the text around each, and a page it cannot read is "the page looks different", never "out of stock".

## What it does not prove

It does not prove how often the real shop lets a program look at its pages. The app asks once in five minutes and says what it is. The owner may stop the watcher in the settings.
