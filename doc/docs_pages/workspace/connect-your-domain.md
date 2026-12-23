# Connect your domain

## What it is
Mail on your own address needs a handful of DNS lines at the company that keeps the names of your domain. Workspace lists those lines, shows which ones the internet already sees, and in many cases adds them for you. This guide uses the domain `example.com`.

## How it works
Each domain has a card: who keeps its names, and how many lines need a look. The app looks up the seller and the name servers and picks one of four ways:
- The provider can add the lines: the card names the provider and offers "Continue to <provider>". You log in there and press Approve. Your password goes to the provider only.
- Cloudflare, GoDaddy, Porkbun, Gandi, IONOS, Hetzner, OVHcloud, Hostinger and Epik: you paste a key and Workspace writes the lines.
- The provider is known and you add the lines yourself: the page "Add these lines at your provider" is a checklist with where to click and the traps of that provider.
- You manage your DNS yourself: the page shows the lines as a table or a zone file.

Every line has a state: Found, Waiting, Missing, Optional, Needs a change. Workspace looks again every 30 seconds.

## Set up
1. Open Domains and press "Add a domain". Type the part after the @ of your mail address, `example.com`, and press Add.
2. If you have no domain yet, press "Get a domain": type a name and Azlin asks the registry first. A free name can be bought at Cloudflare or Epik with your own key; the price is shown and you confirm before anything is bought. Otherwise the page checks a few names and opens the seller's page.
3. Open the domain, sub-page Names. The card says "Names kept at Namecheap" or the provider that was found, with the table of lines: Name, Type, Should be, State.
4. Add the lines the way the page offers:
   - "Continue to <provider>": a window shows the provider's own page. Log in, press Approve, then press "I added them". "Open in the browser" opens it outside the app.
   - At Cloudflare: make a key at My Profile, API Tokens, Create token, with the template "Edit zone DNS" for only this domain. Paste it in "Key from Cloudflare", press "Check the key", then "Add the lines". The result reads for example "7 lines added, 1 was already right".
   - At GoDaddy, Porkbun, Gandi, IONOS, Hetzner, OVHcloud, Hostinger or Epik: the card says where to make the key. Paste it in "Key", press "Check the key", then "Add the lines". A key of several parts goes in with a space between the parts.
   - By hand: press "I manage my DNS myself". Press "Copy all" and add one line per row, or press "Copy the zone file" and import it, or "Save as a file". Choose which name server Check now asks: the zone's own, a public resolver, or one you name.
5. Press Check now. Rows turn to Found. A line that needs a change shows "Now" and "After the change" and a button "Copy the new line".
6. When all lines are found, the card "Get the certificate" appears. Press it. The server asks for a certificate, which takes a minute or two. Press "Look again" until the card says the certificate is valid.

<!-- scene: connect-domain-names -->

## Use it
A line of your own that is in the way, for example an old DMARC record, is left alone and named. Press "Replace them" to take it away and put ours there.

To let Cloudflare keep the DNS of a domain that is bought elsewhere, press "Move the DNS" on the names page:
1. Paste a key from Cloudflare with the rights Zone Edit, DNS Edit and Account Settings Read and press "Make the zone".
2. The table shows the old lines next to Cloudflare: Copied, To copy, Different at Cloudflare, Cannot be copied, Only at Cloudflare. Paste a zone file of the old provider for lines the app could not read.
3. Press "Add 8 lines". Each goes in as DNS only, visitors see no change.
4. Turn DNSSEC off at your registrar first if the page says it is on, then press "Go on to the name servers".
5. At the seller, enter the two Cloudflare name servers shown, remove the old ones, and press "I changed the name servers".
6. The page waits and looks every 30 seconds until Cloudflare says active. You can close the window; open the move again later.
7. Every line is checked at the new name servers. The page ends with "Cloudflare looks after the DNS of example.com. Every line is there."
Press "Go back" to see the old name servers and enter them again at the seller. The zone at Cloudflare stays.

## Reference
Line types: MX, A, TXT (SPF, DKIM, DMARC), TLS report and service lines for mail programs.
Row states: Found, Waiting, Missing, Optional, Needs a change, Could not ask.
Buttons: Continue to <provider>, I added them, Open in the browser, Check the key, Add the lines, Show me the lines instead, Replace them, Copy all, Copy the zone file, Save as a file, Check now, Get the certificate, Look again, Move the DNS.
Providers with their own hints: Cloudflare, GoDaddy, Namecheap, Porkbun, Gandi, IONOS, Hetzner, OVH, Squarespace, Strato, INWX, Hostinger, Epik.

## Limits
A new line can take a few minutes to show. Timeouts during that time are normal.
A line at Cloudflare needs to be "DNS only", not proxied. Workspace adds it that way.
A domain with DNSSEC on needs it switched off at the registrar and a day of waiting before the name servers change.
The Cloudflare key for the lines stays in the window and is not saved. The key for the move is kept in the key store of the device.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [Publish a page](/apps/workspace/docs/publish-a-page)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
