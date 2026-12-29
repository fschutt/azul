# Send mail reliably

## What it is
A mail server that can receive mail needs one more thing to send it: an open outgoing port 25, or a relay that sends for it. The sub-page Sending of Mail checks the port, helps you ask your provider to open it, and switches a domain to a relay.

## How it works
Most providers close outgoing port 25 on a new server to stop spam, and open it when you ask. Azlin connects to your server and tests port 25 against a few big mail hosts without sending mail. The answer is one of: open, shut, could not tell, server not reached. A relay is a company that sends your mail from its own addresses. It sees every message, it costs money and it has its own signup.

## Set up
Open Mail, sub-page Sending.
1. Press Check now. The page asks "Can this server send mail?". If port 25 is open, the page says the server can send mail and there is nothing more to do.
2. If it is shut, the page says the server can receive mail but cannot send yet. Under "Where does your server run?" pick your provider, for example Linode or Hetzner.
3. The page shows what the provider asks for, the ticket text in English, and the link to the provider's support page. Fill Server purpose, Your first and last name and Messages per day, for example `200`.
4. Press "Copy ticket" and paste it into the provider's support form. For providers with a ticket call, press "Send ticket": paste a key of your provider once, read the preview of exactly what is sent, and press "Send now". The sheet shows the ticket number.
5. After you sent it yourself, press "Mark as sent". The page looks again every four hours.

<!-- scene: send-mail-port25 -->

## Use it
To send through a relay instead, find the card "Outgoing mail of example.com" below the port 25 card and press "Set up relay".
1. Pick the relay: eight services are listed, and "My own relay".
2. Use "Sign up at <relay>" and "SMTP page of <relay>" to find the login. Choose the Region and the Port, type the User name and paste the key or password. The key is kept in the key store of this computer and sent to your server over SSH only.
3. Press "Test relay". The test runs from your server and sends no mail. It reports whether the relay answered, protects the connection and accepted the login.
4. Press "Switch on relay". Azlin tests again and changes your server only when the test works.
5. Copy the SPF include shown and add it to the SPF record of the domain.
The card then shows where the mail goes and the last test, with "Test relay", "Change relay" and "Send directly again".

When the test reports a relay that offers no protected connection on this port, nothing is switched on and mail goes out only over protected connections. Try another port of the relay.

## Reference
Results of the port check: open, shut, could not tell, server not reached.
Buttons: Check now, Copy ticket, Send ticket, Send now, Mark as sent, Mark as not sent, Set up relay, Test relay, Switch on relay, Change relay, Send directly again.
Ports of a relay: shown per service as TLS or STARTTLS.
The ticket is in English. A ticket sent from the app is sent once; sending again asks first.

## Limits
A ticket answer comes by email from the provider. After 30 days of a shut port the page suggests asking the provider what happened, or using a relay.
Some providers keep port 25 closed for good. The lights in the provider list of "Add server" show this before you rent one.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [Add a server](/apps/workspace/docs/add-a-server)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
