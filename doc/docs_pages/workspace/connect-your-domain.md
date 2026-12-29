# Connect your domain

## What it is
Email at your own domain needs a handful of DNS records at the company that has the DNS of your domain. Workspace lists those records, shows which ones the internet already sees, and in many cases adds them for you. This guide uses the domain `example.com`.

## How it works
Each domain has a row: the provider of its DNS, and how many DNS records need a look. The app looks up the registrar and the name servers and picks one of four ways:
- The provider can add the records: the page names the provider and offers "Continue to <provider>". You log in there and press Approve. Your password goes to the provider only.
- Cloudflare, GoDaddy, Porkbun, Gandi, IONOS, Hetzner, OVHcloud, Hostinger and Epik: you paste a key and Workspace writes the records.
- The provider is known and you add the records yourself: "Add DNS records at your provider" is a checklist with where to click and the traps of that provider.
- You manage your DNS yourself: the page shows the records as a table or a zone file.

Every record has a status: Found, Waiting, Missing, Optional, Wrong value. Workspace looks again every 30 seconds.

## Set up
1. Open Domains. Under "Add domain" type the part after the @ of your mail address, `example.com`, and press Add.
2. If you have no domain yet, use "Buy domain" on the same page: type a name, press "Check domain", and Azlin asks the registry first. A free name can be bought at Cloudflare or Epik with your own key; the price is shown and you confirm before anything is bought. Otherwise the page checks a few names and opens the seller's page.
3. Open the domain. The sub-page DNS records says for example "DNS at Namecheap", with the table of records: Name, Type, Value, Status.
4. Add the records the way the page offers:
   - "Continue to <provider>": a window shows the provider's own page. Log in, press Approve, then press "Check DNS records". "Open in browser" opens it outside the app.
   - At Cloudflare: make a token at My Profile, API Tokens, Create Token, with the template `Edit zone DNS` for only this domain. Paste it in "Cloudflare token", press "Check access", then "Add DNS records". The result reads for example "7 DNS records added, 1 were already correct."
   - At GoDaddy, Porkbun, Gandi, IONOS, Hetzner, OVHcloud, Hostinger or Epik: the card says where to make the key. Paste it in "API key", press "Check access", then "Add DNS records". A key of several parts goes in with a space between the parts.
   - By hand: press "I manage my DNS myself". Press "Copy all" and add one record per row, or press "Copy zone file" and import it, or "Save as file". Choose which name server Check now asks: the name servers of the domain, a public DNS server, or one you name.
5. Press Check now. Rows turn to Found. A record with a wrong value shows "Now" and "Correct value" and a button "Copy new DNS record".
6. When all records are found, the card "Certificate" has the button "Get certificate". Press it. The server asks for a certificate, which takes a minute or two. Press "Check again" until the card says the certificate is valid.

<!-- scene: connect-domain-names -->

## Use it
A record of your own that is in the way, for example an old DMARC record, is left alone and named. Press "Replace DNS records" to take it away and put ours there.

To let Cloudflare have the DNS of a domain that is bought elsewhere, press "Move DNS" on the page DNS records:
1. Paste a Cloudflare token with the permissions Zone Edit, DNS Edit and Account Settings Read and press "Add to Cloudflare".
2. The table shows the old records next to Cloudflare: Copied, To copy, Different at Cloudflare, Cannot be copied, Only at Cloudflare. Paste a zone file of the old provider for records the app could not read.
3. Press "Add 8 DNS records". Each goes in as DNS only, visitors see no change.
4. Turn DNSSEC off at your registrar first if the page says it is on, then press "Next: name servers".
5. At the registrar, enter the two Cloudflare name servers shown, remove the old ones, and press "I changed the name servers".
6. The page waits and looks every 30 seconds until Cloudflare says active. You can close the window; "Open move" shows it again later.
7. Every record is checked at the new name servers. The page ends with "The DNS of example.com is at Cloudflare. All DNS records are there."
Press "Undo move" to see the old name servers and enter them again at the registrar. The domain stays at Cloudflare.

## Reference
Record types: MX, A, TXT (SPF, DKIM, DMARC), TLS report and service records for mail programs.
Status of a row: Found, Waiting, Missing, Optional, Wrong value, No answer.
Buttons: Continue to <provider>, Check DNS records, Open in browser, Check access, Add DNS records, Show DNS records, Replace DNS records, Copy all, Copy zone file, Save as file, Check now, Get certificate, Check again, Move DNS.
Providers with their own hints: Cloudflare, GoDaddy, Namecheap, Porkbun, Gandi, IONOS, Hetzner, OVH, Squarespace, Strato, INWX, Hostinger, Epik.

## Limits
A new record can take a few minutes to show. Timeouts during that time are normal.
A record at Cloudflare needs to be `DNS only`, not proxied. Workspace adds it that way.
A domain with DNSSEC on needs it switched off at the registrar and a day of waiting before the name servers change.
The Cloudflare token for the records stays in the window and is not saved. The token for the move is kept in the key store of the device.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [Publish a page](/apps/workspace/docs/publish-a-page)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
