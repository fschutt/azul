//! The help text, made from the same table the arguments are read against, so the two never disagree.
//! The numbers in it are printed from the limits themselves.

use crate::{
    args::{Command, Flag},
    limits::Limits,
};

const ROOT_FLAG: Flag = Flag { name: "root", value: Some("DIR"), help: "the state folder of the proxy (default /var/lib/azproxy)" };
const CONFIG_FLAG: Flag = Flag { name: "config", value: Some("FILE"), help: "the settings file (default /etc/azproxy/azproxy.conf; the built-in settings when it is not there)" };
const SITE_FLAG: Flag = Flag { name: "site", value: Some("HOST"), help: "the site, by its host (pages.example.org); not needed when the proxy has just one site. A host that is new makes a new site" };
const NETWORK_FLAG: Flag = Flag { name: "network", value: Some("NAME"), help: "do it for every proxy of this network (azproxy help network), one after the other, instead of for one proxy; a proxy that fails does not stop the others. Needs --site" };
const LIMIT_FLAG: Flag = Flag { name: "limit", value: Some("NAME=VALUE"), help: "raise or lower a cap for this run (see: azproxy help limits); can be given more than once" };

const INSTANCE_HELP: &str = "an instance name: from 1 to 24 lower case letters, digits and dashes, the first a letter, no dash last, no two dashes in a row";

static INSTALL_FLAGS: [Flag; 25] = [
    Flag { name: "ssh", value: Some("USER@HOST[:PORT]"), help: "the same as naming the server after install" },
    Flag { name: "server", value: Some("NAME"), help: "a server of the list that AzWorkspace keeps in the folder of azproxy (servers/NAME): the login, the ssh port, the host key and the key come from it, and the proxy is called after it; a flag you give wins" },
    Flag { name: "key", value: Some("FILE"), help: "the private key that signs in to the server (default: the first of id_ed25519, id_ecdsa and id_rsa in your .ssh folder)" },
    Flag { name: "name", value: Some("NAME"), help: "what to call this proxy on this computer (default: the host; for an instance: the host and the instance)" },
    Flag { name: "instance", value: Some("NAME"), help: "a second proxy on a server that has one: it gets a service, a user, a state folder and a settings file of its own, made from this name (azproxy-NAME). The program is the same file. Needs --port, because two proxies cannot listen on one port. Without this flag the names are the ones azproxy has always used" },
    Flag { name: "binary", value: Some("FILE"), help: "the program for the server (default: azproxy-<triple> beside this program, else the one of the signed release manifest)" },
    Flag { name: "port", value: Some("N"), help: "the port the proxy listens on (default 8080); rewrites the settings" },
    Flag { name: "bind", value: Some("ADDRESS"), help: "the address of the plain listener: 127.0.0.1 (the default) or ::1, this computer only; rewrites the settings" },
    Flag { name: "https-bind", value: Some("ADDRESS"), help: "turn HTTPS on, on this address (0.0.0.0 is every address of the server); rewrites the settings" },
    Flag { name: "public", value: None, help: "the server is reached from the internet: HTTPS on every address, port 443, and port 80 for the redirect (the same as --https-bind 0.0.0.0); rewrites the settings" },
    Flag { name: "https-port", value: Some("N"), help: "the HTTPS port (default 443)" },
    Flag { name: "redirect-port", value: Some("N"), help: "the port of plain HTTP that sends visitors to HTTPS (default 80; 0 for none)" },
    Flag { name: "tls-require-post-quantum", value: None, help: "refuse a visitor whose browser lists no post-quantum key exchange (off by default: such a visitor gets a classical one)" },
    Flag { name: "proxy-from", value: Some("LIST"), help: "the addresses of the balancers in front of the proxy, ADDRESS or ADDRESS/PREFIX separated by commas (none takes the line out): a connection from one of them starts with a PROXY protocol v2 header that names the visitor; rewrites the settings" },
    Flag { name: "runner", value: None, help: "put the app runner (azrun) on the server too: the service that starts the apps of the sites of the kind wasix, under Wasmer. A proxy with a runner takes such a site; see azproxy help install" },
    Flag { name: "mode", value: Some("system|user"), help: MODE_HELP },
    Flag { name: "runner-files", value: Some("DIR"), help: "a folder of your own with azrun-<triple>, wasmer-<triple> and a folder tools with packages (default: the newest signed release)" },
    Flag { name: "runner-memory", value: Some("PERCENT"), help: "with --runner: the share of the memory of the server that all apps together may take, from 10 to 90 (default: 60, at least 1 GB). The server keeps it when it is updated" },
    Flag { name: "network", value: Some("NAME"), help: "after the install, put the server in this network (made when there is none; without this flag it is default, and a server that is in a network stays in it): the pages of the network go to it, and the picture of status --network and the order of the certificates take it in. Run again on a server that is a member and it stays one" },
    Flag { name: "location", value: Some("LAT,LON"), help: "where the server is, in decimal degrees (37.77,-122.42; the latitude is from -90 to 90, the longitude from -180 to 180). status --network shows the places and the nearest servers of each server" },
    Flag { name: "label", value: Some("TEXT"), help: "with --location: a name for the place, for people (\"San Francisco\"; at most 64 characters)" },
    Flag { name: "dns", value: Some("NAME"), help: "with --network: the name in DNS that has an address record for each server of the network (main.pages.example.org, or the name of the one site). It is kept for the network; install and remove print the records it has to have, or write them with --token -" },
    Flag { name: "token", value: Some("-"), help: "with a DNS name: the token of the DNS host (Cloudflare, with the permission Zone DNS Edit) comes on the standard input, --token - < FILE, and the records of the name are written: one per address of the network, not proxied, TTL 300. A record of the name that azproxy did not write stays as it is. The token is kept in memory only" },
    Flag { name: "host-key", value: Some("SHA256:..."), help: "the fingerprint of the server's host key as your provider shows it; asked on the terminal when it is not given" },
    Flag { name: "lan", value: None, help: "the server is a machine on your local network (a name or an address of 10.x, 172.16-31, 192.168 or 169.254): a name that only the machine announces is found by azproxy discover; a public address is refused. For debugging. Any machine of the network can announce a name, so the host key is shown and must be confirmed like any other, and --host-key makes the check exact" },
];

static MCP_FLAGS: [Flag; 2] = [
    Flag { name: "root", value: Some("DIR"), help: "the tools are for the proxy that runs on this computer in this state folder, and for no other" },
    Flag { name: "tools", value: None, help: "print the tools and what they cost a session, and end" },
];

static ACME_FLAGS: [Flag; 4] = [
    JSON_FLAG,
    Flag { name: "network", value: Some("NAME"), help: "every server of this network" },
    Flag { name: "proxy", value: Some("NAME"), help: "the one server (made by install)" },
    Flag { name: "root", value: Some("DIR"), help: "the state folder of a proxy that runs on this computer; run as the user the proxy runs as" },
];

static CERT_FLAGS: [Flag; 21] = [
    Flag { name: "acme", value: None, help: "ask a certificate authority (Let's Encrypt) for the certificate of HOST: every server answers the authority on port 80, asks for its own certificate and renews it by itself. This is the way in" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network (azproxy help network), with --acme or with --cert" },
    Flag { name: "proxy", value: Some("NAME"), help: "the one server to put the certificate on (made by install)" },
    Flag { name: "root", value: Some("DIR"), help: "put it in this state folder on this computer instead; run as the user the proxy runs as" },
    Flag { name: "name", value: Some("NAME"), help: "with --acme: one more name in the same certificate, a host or a wildcard like *.example.org (a wildcard needs --dns-01 or --dns-hook); give the flag once for each name, 16 names at most. It adds to the names that the servers have; azproxy acme off HOST starts afresh. The certificate goes to every site of the server that it names and that has none" },
    Flag { name: "staging", value: None, help: "with --acme: the staging service of Let's Encrypt. Its certificates are for trying and no browser trusts them; its limits are much higher" },
    Flag { name: "accept-terms", value: None, help: "with --acme: you have read the terms of service of the authority and agree (the command shows their address and stops without this flag)" },
    Flag { name: "email", value: Some("ADDRESS"), help: "with --acme: an address for the authority to write to. Optional, and typed here only: it is never read from a file or a setting. Without it the authority has no contact" },
    Flag { name: "new-account", value: None, help: "with --acme: make a new account key (the file of this computer is replaced). Use it after a server left a network without azproxy remove: the key it still holds is then good for nothing" },
    Flag { name: "renew", value: None, help: "with --acme: ask for a new certificate now, also when the one in place is the one that is asked for (the limits of the authority apply)" },
    Flag { name: "wait", value: Some("SECONDS"), help: "with --acme: the seconds to wait for the first try of each server (default 150, at most 900)" },
    Flag { name: "acme-directory", value: Some("URL"), help: "with --acme: the directory of the authority: an https address, or letsencrypt (the default) or letsencrypt-staging" },
    Flag { name: "dns-hook", value: Some("COMMAND"), help: "with --acme: the proof over DNS by a program of yours on this computer: COMMAND is its path (./hook.sh or /opt/hook) and is run as COMMAND present HOST VALUE and afterwards as COMMAND cleanup HOST VALUE; a command that runs longer than 120 seconds is stopped together with the programs it started. With --root the proxy runs it itself at every renewal; for a server the certificate is a file there: run the command again before it runs out" },
    Flag { name: "dns-01", value: Some("cloudflare"), help: "with --acme: the proof over DNS, written by the servers themselves at Cloudflare with the token of --token -, now and at every renewal: the record _acme-challenge.HOST is added with the comment azlin, TTL 60, and deleted after the proof. For a wildcard name, and for a server whose port 80 the authority cannot reach" },
    Flag { name: "token", value: Some("-"), help: "with --dns-01 cloudflare: the token of the zone (Cloudflare, Zone DNS Edit, for this one zone) comes on the standard input, --token - < FILE, and goes over ssh to a file of mode 0600 on each server; this computer keeps no copy" },
    Flag { name: "dns-wait", value: Some("SECONDS"), help: "with --dns-hook or --dns-01: the seconds to wait after the record is put (default 30, at most 900)" },
    Flag { name: "dns-hook-env", value: Some("NAME"), help: "with --dns-hook: a variable of this computer's environment that COMMAND gets (for example the token of the zone's provider; with --root it is kept in a file of mode 0600 beside the site); give the flag once for each variable. COMMAND gets exactly the variables named here and PATH=/usr/local/bin:/usr/bin:/bin (on Windows the ones of the system besides: PATH, SystemRoot, TEMP and the like)" },
    SITE_FLAG,
    LIMIT_FLAG,
    Flag { name: "cert", value: Some("FILE"), help: "a certificate that you have: the chain, PEM text, the certificate of the site first (without --acme)" },
    Flag { name: "key", value: Some("FILE"), help: "with --cert: the private key, PEM text, unencrypted (not needed when --cert holds it); the file must not be readable by others" },
];

static CONNECT_FLAGS: [Flag; 5] = [
    Flag { name: "proxy", value: Some("NAME"), help: "the proxy to connect (made by install)" },
    Flag { name: "root", value: Some("DIR"), help: "connect a proxy that runs on this computer, in this state folder, instead; run as the user the proxy runs as" },
    Flag { name: "publisher", value: Some("HEX"), help: "only take files signed by this publisher (the id of 64 hexadecimal digits that package prints); default: the owner key of this computer, made when there is none" },
    Flag { name: "no-pin", value: None, help: "tie the proxy to no key: it takes the key that signed the first file it sees, and refuses a file that another key signed after that" },
    SITE_FLAG,
];

static FOLLOW_FLAGS: [Flag; 8] = [
    Flag { name: "from-before", value: None, help: "a server that was in another network has files of the visitors of this site, or secrets of its app: the site takes them over" },
    Flag { name: "empty", value: None, help: "as --from-before, but the site begins without them; they stay on the server" },
    Flag { name: "runs-on", value: Some("SERVER"), help: "with --from-before: the server whose files the site takes over, when more than one has some" },
    Flag { name: "without", value: Some("SERVER"), help: "for a server that does not answer and that may have files of this site from the network before: the site goes on for good without them. They stay on that server. More than once for more servers" },
    Flag { name: "proxy", value: Some("NAME"), help: "the proxy that follows the link (made by install)" },
    NETWORK_FLAG,
    Flag { name: "root", value: Some("DIR"), help: "tie a proxy that runs on this computer, in this state folder, instead; run as the user the proxy runs as" },
    SITE_FLAG,
];

static ACCEPT_FLAGS: [Flag; 6] = [
    CONFIG_FLAG,
    ROOT_FLAG,
    SITE_FLAG,
    Flag { name: "staged", value: None, help: "set the mode of the site to staged first: the file is kept and nobody sees it until a deploy gives it a share" },
    Flag { name: "live-elsewhere", value: None, help: "the site is live on another server of its network: take the version as it is there, also with its database in a file" },
    LIMIT_FLAG,
];

static TRUST_FLAGS: [Flag; 4] = [
    Flag { name: "key-file", value: Some("FILE"), help: "the same as naming KEYFILE after trust" },
    CONFIG_FLAG,
    ROOT_FLAG,
    Flag { name: "replace", value: None, help: "replace the owner key this proxy takes records from (without it a proxy that has one refuses another)" },
];

static APPLY_FLAGS: [Flag; 2] = [CONFIG_FLAG, ROOT_FLAG];

const OUT_FLAG: Flag = Flag { name: "out", value: Some("FILE"), help: "write the signed records to this file and send nothing; it is replaced when it is there" };

const VALID_DAYS_FLAG: Flag = Flag { name: "valid-days", value: Some("N"), help: "the records end N days from now, from 1 to 366 (default: they are valid for the setting record-days of the proxy, 30 days). Only a proxy of this version takes a record that has an end; an older one refuses it" };
const FILE_VALID_DAYS_FLAG: Flag = Flag { name: "valid-days", value: Some("N"), help: "with a folder: the file names an end N days from now, from 1 to 366, in its signed text (default: no end). A proxy takes no file after its end, and a version that is live shows as expired in azproxy status once the end has passed" };
const PHP_RUNTIME_FLAG: Flag = Flag { name: "php-runtime", value: Some("DIR"), help: "for a site with \"runs\": \"browser\": the folder with the PHP runtime for browsers (default: the one of the signed release, which is fetched once and kept)" };
const FRAMEWORK_FLAG: Flag = Flag { name: "framework", value: Some("NAME"), help: "with a folder without azproxy.json: what makes its pages (default: what its files say; a name that is not known lists all of them)" };
const OUTPUT_FLAG: Flag = Flag { name: "output", value: Some("DIR"), help: "with a folder without azproxy.json: the folder of the finished pages in it (default: the usual one of the framework)" };
const SECRET_OK_FLAG: Flag = Flag { name: "secret-ok", value: Some("PLACE"), help: "a place where the scan finds a secret and everybody may read it, as PATH, PATH:LINE or COMMIT:PATH; can be given more than once. For a folder without azproxy.json, and for the scripts of a site with \"runs\": \"browser\"" };
const PUBLIC_CODE_FLAG: Flag = Flag { name: "public-code", value: Some("CODE"), help: "for a site with \"runs\": \"browser\": you agree that every visitor can read the listed files of its code and what its approved statements show. Without it the command stops with the list and the CODE; the CODE changes when the list does, not when the text of a listed file does. With a deploy key the PHP runs on the servers without it" };
const DEPLOY_VALID_DAYS_FLAG: Flag = Flag { name: "valid-days", value: Some("N"), help: "the records end N days from now, from 1 to 366 (default: they are valid for the setting record-days of the proxy, 30 days); with a folder the packaged file names the same end in its signed text. Only a proxy of this version takes a record or a file that has an end; an older one refuses it" };

const RECORDS_PROXY_FLAG: Flag = Flag { name: "proxy", value: Some("NAME"), help: "the proxy installed from this computer; the records go to it over ssh" };
const RECORDS_ROOT_FLAG: Flag = Flag { name: "root", value: Some("DIR"), help: "the state folder of a proxy that runs on this computer; the records are applied to it (run as the user the proxy runs as)" };
const RECORDS_NETWORK_FLAG: Flag = Flag { name: "network", value: Some("NAME"), help: "every proxy of this network (azproxy help network): one record for each of them, sent one after the other over ssh; with --out, one file for each, named after the proxy (records.txt becomes records.NAME.txt)" };

static SITE_FLAGS: [Flag; 17] = [
    Flag { name: "from-before", value: None, help: "with site uploads: the site takes over the files of its visitors and the secrets of its app that a server has from the network before. With site remove: only the copies from the network before go, and without HOST all of them" },
    Flag { name: "empty", value: None, help: "with site uploads: the site begins without them; they stay on the server" },
    Flag { name: "runs-on", value: Some("SERVER"), help: "with --from-before: the server whose files the site takes over, when more than one has some" },
    Flag { name: "without", value: Some("SERVER"), help: "for a server that does not answer and that may have files of this site from the network before: the site goes on for good without them. They stay on that server. More than once for more servers" },
    Flag { name: "version", value: Some("N"), help: "with site preview: a version one browser may see: the number of a build (default: the version that is next to be rolled out, the newest staged one; any number the servers name will do). Give it twice for two browsers: each gets its own link" },
    Flag { name: "minutes", value: Some("M"), help: "with site preview: how long the links work: from 1 to 10080 minutes (7 days); default 60" },
    Flag { name: "revoke", value: None, help: "with site preview: take back every link of the site" },
    SETUP_PASSWORD_FLAG,
    SETUP_FILE_FLAG,
    RECORDS_PROXY_FLAG,
    RECORDS_ROOT_FLAG,
    RECORDS_NETWORK_FLAG,
    OUT_FLAG,
    VALID_DAYS_FLAG,
    Flag { name: "yes", value: None, help: "do not ask; needed when there is no terminal to ask on (site remove)" },
    Flag { name: "later", value: None, help: "with site approve HOST FILE.sdt: later builds of the same publisher go on the site too when they ask for nothing that this build does not ask for" },
    JSON_FLAG,
];

static ROLLBACK_FLAGS: [Flag; 6] = [
    Flag { name: "site", value: Some("HOST"), help: "the site, by its host (default: the site this folder was deployed as, else the only site the servers have)" },
    RECORDS_PROXY_FLAG,
    RECORDS_ROOT_FLAG,
    Flag { name: "network", value: Some("NAME"), help: "every proxy of this network (default: the network this site was deployed to, else default)" },
    OUT_FLAG,
    VALID_DAYS_FLAG,
];
static PREVIEW_FLAGS: [Flag; 2] = [
    Flag { name: "port", value: Some("N"), help: "the port (default 8080)" },
    Flag { name: "lan", value: None, help: "let every device in your network open it (plain HTTP)" },
];

static CONTROL_LINK_FLAGS: [Flag; 3] = [
    Flag { name: "proxy", value: Some("NAME"), help: "the proxy installed from this computer; it is told over ssh" },
    Flag { name: "root", value: Some("DIR"), help: "the state folder of a proxy that runs on this computer (run as the user the proxy runs as)" },
    Flag { name: "remove", value: None, help: "the proxy follows no control link from now on" },
];

static SET_FLAGS: [Flag; 11] = [
    RECORDS_PROXY_FLAG,
    RECORDS_NETWORK_FLAG,
    RECORDS_ROOT_FLAG,
    OUT_FLAG,
    VALID_DAYS_FLAG,
    Flag { name: "no-restart", value: None, help: "write the settings and leave the running proxy as it is (it reads them when it starts again)" },
    Flag { name: "site", value: Some("HOST"), help: "the site whose secret file is written (used with --secret)" },
    Flag { name: "secret", value: Some("NAME"), help: "write a mode-0600 secret file from standard input or --file" },
    Flag { name: "runs-on", value: Some("SERVER"), help: "the server of the network that runs the app of --site, when the app keeps files (here: the one named by --proxy)" },
    Flag { name: "file", value: Some("PATH"), help: "read the secret value from this file instead of standard input (used with --secret)" },
    JSON_FLAG,
];

static LINE_FLAGS: [Flag; 5] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "proxy", value: Some("NAME"), help: "the server, installed from this computer; the command runs there over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network, one after the other" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    JSON_FLAG,
];

static MAIL_FLAGS: [Flag; 16] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "host", value: Some("NAME"), help: "set: the mail server (a new one is needed for a site that has none)" },
    Flag { name: "port", value: Some("N"), help: "set: its port (default 587, with STARTTLS; 465 is TLS from the first byte)" },
    Flag { name: "user", value: Some("NAME"), help: "set: the user of the login; its password comes on the standard input or with --file" },
    Flag { name: "keep-password", value: None, help: "set: the password stays the one that is kept, for the same server and user" },
    Flag { name: "no-login", value: None, help: "set: the mail server asks for no login" },
    Flag { name: "file", value: Some("PATH"), help: "set: read the password from this file instead of standard input" },
    Flag { name: "from", value: Some("ADDRESS"), help: "set: the sender of every mail of the site" },
    Flag { name: "per-hour", value: Some("N"), help: "set: the most recipients in one hour on each server (default 200)" },
    Flag { name: "previews", value: Some("WHAT"), help: "set: hold (default) or send the mails of the previews of the site" },
    Flag { name: "to", value: Some("ADDRESS"), help: "test: who gets the test mail" },
    Flag { name: "limit", value: Some("N"), help: "status: so many of the last mails (default 20)" },
    Flag { name: "proxy", value: Some("NAME"), help: "the server, installed from this computer; the command runs there over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network, one after the other" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    JSON_FLAG,
];

static HOSTS_FLAGS: [Flag; 5] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "proxy", value: Some("NAME"), help: "the server, installed from this computer; the command runs there over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network, one after the other" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    JSON_FLAG,
];

static ALERT_FLAGS: [Flag; 9] = [
    Flag { name: "proxy", value: Some("NAME"), help: "the server, installed from this computer; the command runs there over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    Flag { name: "state", value: Some("DIGEST"), help: "with approve: the state that was shown, at least 16 digits of it" },
    Flag { name: "program", value: Some("PATH"), help: "with expect: the program on the server" },
    Flag { name: "file", value: Some("FILE"), help: "with expect: the new program, on this computer" },
    Flag { name: "minutes", value: Some("N"), help: "with expect: how long it may take, 1 to 60 (15)" },
    Flag { name: "all", value: None, help: "with seen: every alert" },
    JSON_FLAG,
];

static HTTP2_FLAGS: [Flag; 4] = [
    Flag { name: "proxy", value: Some("NAME"), help: "the server, installed from this computer; the command runs there over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network, one after the other" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    JSON_FLAG,
];

static REFRESH_FLAGS: [Flag; 5] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "proxy", value: Some("NAME"), help: "the server, installed from this computer; the command runs there over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network, one after the other" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    JSON_FLAG,
];

static RELAY_FLAGS: [Flag; 27] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "proxy", value: Some("NAME"), help: "the server, installed from this computer; the command runs there over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "every server of this network, one after the other" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    Flag { name: "alias", value: Some("ALIAS"), help: "the database alias (default: main)" },
    Flag { name: "engine", value: Some("ENGINE"), help: "mysql (MySQL and MariaDB) or libsql" },
    Flag { name: "url", value: Some("URL"), help: "where the database is, without the password: mysql://USER@HOST:3306/DATABASE or libsql://HOST" },
    Flag { name: "access", value: Some("MODE"), help: "ro or rw; needed for a new relay. With ro every session is read only; give a database user with SELECT alone as well (check says when it may do more)" },
    Flag { name: "secret", value: Some("NAME"), help: "the name of the secret that holds the password (default DB_URL)" },
    Flag { name: "browser", value: Some("MODE"), help: "what a visitor's browser may do with approved statements: off, read (the default) or write. With write a visitor may also begin a transaction (one at the same moment, 10 seconds), in which a statement that is approved as a read is held to that by its approval alone: approve no read that calls a stored function which writes. Visitors without a sign-in share the places of the site: 4, 2 for an address" },
    Flag { name: "only-our-writes", value: Some("on|off"), help: "on when nobody writes to the database but the apps of this network: then it is never asked whether something changed. Off by default: a change by another way is in the pages after ten minutes at most, or at once with azproxy refresh" },
    Flag { name: "browser-text", value: Some("on|off"), help: "whether PHP in the browser may name an approved statement by its text as well (off by default). The text is looked up and never run; whoever tries can find out whether a text is one of the approved ones" },
    Flag { name: "tls", value: Some("MODE"), help: "system (the default: the certificate of the database is checked by the authorities of the server), ca (by the one of --ca) or plaintext (no TLS: the password and every row cross the network unprotected)" },
    Flag { name: "ca", value: Some("FILE"), help: "the certificate (PEM) of the authority that signed the one of the database" },
    Flag { name: "until", value: Some("SEQ"), help: "audit --export: up to this entry" },
    Flag { name: "part", value: Some("N"), help: "audit --export: one part of the text as JSON, for a program that reads it over ssh" },
    Flag { name: "id", value: Some("ID"), help: "approve, enable and disable: the id, the handle or the name of a statement, as statements lists them" },
    Flag { name: "folder", value: Some("DIR"), help: "add and push-statements: the folder of the site, with its azproxy.json" },
    Flag { name: "name", value: Some("NAME"), help: "add: the name of the statement in the list" },
    Flag { name: "file", value: Some("PATH"), help: "add: read the SQL from this file and not from the standard input" },
    Flag { name: "pair", value: Some("-"), help: "push-statements: both halves as one JSON text on the standard input, for a program" },
    Flag { name: "manifest", value: Some("PATH"), help: "path to handle-only statements.toml (push-statements)" },
    Flag { name: "text-store", value: Some("PATH"), help: "path to server-side statements.text.toml (push-statements)" },
    Flag { name: "limit", value: Some("N"), help: "maximum number of audit entries to return" },
    Flag { name: "verify", value: None, help: "verify the hash chain of the audit log" },
    Flag { name: "export", value: Some("FORMAT"), help: "export the audit log as json or csv" },
    JSON_FLAG,
];

static ACCESS_FLAGS: [Flag; 12] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "proxy", value: Some("NAME"), help: "the proxy that serves the site (a name of this computer)" },
    Flag { name: "network", value: Some("NAME"), help: "every proxy of this network: they get the same settings and the same keys, so a visitor stays signed in on each of them" },
    Flag { name: "root", value: Some("DIR"), help: "the state folder of a proxy that runs on this computer (run as the user the proxy runs as)" },
    Flag { name: "file", value: Some("PATH"), help: "read the settings from this file instead of standard input (set)" },
    Flag { name: "member", value: Some("ID"), help: "the person of the team who is invited, by id or mail address (invite), or whose passkeys are removed (remove: an id as passkeys lists it)" },
    Flag { name: "days", value: Some("N"), help: "how long the invitation is good for, 1 to 30 days (invite; default 7)" },
    Flag { name: "adopt", value: None, help: "take the settings over that an earlier control key of yours signed (after azproxy trust --replace)" },
    Flag { name: "replace", value: None, help: "begin again when the settings on the servers cannot be read (set): everybody is signed out, and the people of a provider or an app key get new ids" },
    Flag { name: "quiet", value: None, help: "end with 0 whatever was found (check; the owner's computer asks this way)" },
    Flag { name: "at", value: Some("ADDRESS:PORT"), help: "where the proxy of this server answers (visitor with --root; the owner's computer asks this way)" },
    Flag { name: "json", value: None, help: "print one object for each server (passkeys, remove)" },
];

static NUMBERS_FLAGS: [Flag; 7] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "proxy", value: Some("NAME"), help: "ask this server, installed from this computer, over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "ask every server of this network, one after the other, and put the answers together" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    Flag { name: "days", value: Some("N"), help: "how many days, with today: from 1 to 1826; default 30. Up to 3 days are shown by the hour" },
    Flag { name: "csv", value: Some("WHAT"), help: "a CSV file on the standard output: rows (each hour or day, all servers together and each one), pages (the pages opened most) or sites (where visitors came from)" },
    JSON_FLAG,
];

static CHANGES_FLAGS: [Flag; 7] = [
    Flag { name: "site", value: Some("HOST"), help: "only the changes of this site" },
    Flag { name: "proxy", value: Some("NAME"), help: "ask this server, installed from this computer, over ssh" },
    Flag { name: "network", value: Some("NAME"), help: "ask every server of this network, one after the other, and show the changes as one list" },
    Flag { name: "root", value: Some("DIR"), help: "on the server itself: the state folder of the proxy" },
    Flag { name: "limit", value: Some("N"), help: "how many changes of each server, the newest: from 1 to 5000; default 200" },
    Flag { name: "csv", value: None, help: "a CSV file on the standard output" },
    JSON_FLAG,
];

const ALLOW_FOUND_FLAG: Flag = Flag { name: "allow-found", value: None, help: "with a folder: you have looked at the files that the packager lists as secrets, and they belong to the site: each is written into package.allow of azproxy.json. A .env, an id_* and .git/ still need --allow" };
const OPTIMIZE_FLAG: Flag = Flag { name: "optimize", value: Some("LIST"), help: "with a folder: what is made smaller, written into optimize of azproxy.json: all (the default), none, or some of pictures, texts and copies with commas between them" };
static WORKFLOW_FLAGS: [Flag; 3] = [
    Flag { name: "site", value: Some("HOST"), help: "for a project without azproxy.json: the host of the site" },
    FRAMEWORK_FLAG,
    OUTPUT_FLAG,
];

static TEMPLATE_FLAGS: [Flag; 4] = [
    Flag { name: "site", value: Some("HOST"), help: "with init: the host of the site, in place of the example in azproxy.json" },
    Flag { name: "download", value: None, help: "with init wordpress: gets WordPress, the plugin of the small database and the texts of the language from wordpress.org; program code is taken only with the checksum that this program knows" },
    Flag { name: "language", value: Some("LANGUAGE"), help: "with init wordpress: the language of the site, such as de_DE_formal (default: en_US)" },
    Flag { name: "database", value: Some("KIND"), help: "with init wordpress: small, a file of the app (the default), or outside, a MySQL database that you connect with azproxy relay bind" },
];

static PACKAGE_FLAGS: [Flag; 20] = [
    Flag { name: "version", value: Some("N"), help: "the number of this build (default: one more than the highest build of the site that this computer made, 1 for a new site); a number that is given has to be above every build of the site" },
    Flag { name: "allow", value: Some("PATH"), help: "a path that looks like a secret (.env, .env.*, *.pem, *.key, id_*, .git/) or like a copy or a backup, and goes into the page on purpose, as /PATH; can be given more than once" },
    ALLOW_FOUND_FLAG,
    OPTIMIZE_FLAG,
    Flag { name: "files", value: None, help: "a line for each file, the largest first: its bytes in the folder, the bytes a visitor gets, what became of it, and why a browser keeps it for a year" },
    Flag { name: "site", value: Some("HOST"), help: "with a file of an earlier version, or a folder without azproxy.json: the host the page serves; give it once for each host of a file of an earlier version (the hosts of a folder with azproxy.json are in it)" },
    FRAMEWORK_FLAG,
    OUTPUT_FLAG,
    Flag { name: "overlay", value: Some("DIR"), help: "with a PHP site without azproxy.json: files laid over the repository by the same paths, such as a config file that was never committed" },
    Flag { name: "sql", value: Some("MODE"), help: "with a PHP site without azproxy.json: text, the only mode: the app sends its SQL as it is" },
    Flag { name: "engine", value: Some("ENGINE"), help: "with a PHP site without azproxy.json: the database its SQL is written for, mysql (the default) or libsql" },
    SECRET_OK_FLAG,
    PUBLIC_CODE_FLAG,
    Flag { name: "dry-run", value: None, help: "with a PHP site without azproxy.json: write .azproxy/ and the report, and make no .sdt file" },
    Flag { name: "lenient", value: None, help: "with a PHP site without azproxy.json: count, strlen, in_array, array_key_exists and implode answer as in PHP 7 when a value is no list, where PHP 8 stops the page; it hides mistakes of the code" },
    Flag { name: "no-history", value: None, help: "with a PHP site without azproxy.json: do not scan the git history for secrets (the working tree is always scanned)" },
    Flag { name: "fix-history", value: None, help: "with a PHP site without azproxy.json: also write the clean-up commands of the secrets into .azproxy/fix-history.sh for review; nothing is run" },
    LIMIT_FLAG,
    FILE_VALID_DAYS_FLAG,
    PHP_RUNTIME_FLAG,
];

static SERVE_FLAGS: [Flag; 5] = [
    CONFIG_FLAG,
    ROOT_FLAG,
    Flag { name: "bind", value: Some("ADDRESS"), help: "listen on this address, whatever the settings say (127.0.0.1 or ::1: this computer only)" },
    Flag { name: "port", value: Some("N"), help: "listen on this port, whatever the settings say" },
    LIMIT_FLAG,
];

static SYNC_FLAGS: [Flag; 4] = [CONFIG_FLAG, ROOT_FLAG, SITE_FLAG, LIMIT_FLAG];

static STATUS_FLAGS: [Flag; 7] = [
    Flag { name: "proxy", value: Some("NAME"), help: "ask the proxy installed on a server (over ssh); the same as giving its name" },
    Flag { name: "network", value: Some("NAME"), help: "ask every proxy of this network (over ssh), one after the other; the lines add each server's place, its nearest servers with the distance, and the server that orders the certificate of each site served over HTTPS (--json: members and orders)" },
    CONFIG_FLAG,
    ROOT_FLAG,
    Flag { name: "site", value: Some("HOST"), help: "say only this site (default: every site)" },
    Flag { name: "long", value: None, help: "print the whole status of the proxy on each server, as the server prints it (needs a server name or --network)" },
    JSON_FLAG,
];

static SITE_CHECK_FLAGS: [Flag; 2] = [
    Flag { name: "site", value: Some("HOST"), help: "the site to check" },
    Flag { name: "network", value: Some("NAME"), help: "the network of the site (default: the network the site was deployed to, else default)" },
];

static DNS_FLAGS: [Flag; 6] = [
    Flag { name: "network", value: Some("NAME"), help: "the network whose server addresses to plan or sync" },
    Flag { name: "site", value: Some("HOST"), help: "find the network of this site when --network is omitted" },
    Flag { name: "to", value: Some("NAME"), help: "the DNS name to point at the network servers (for example example.org)" },
    Flag { name: "token", value: Some("-"), help: "read the Cloudflare API token from standard input (--token - < FILE)" },
    Flag { name: "replace", value: None, help: "with sync: replace or remove existing non-azproxy A/AAAA records and print the old IPs for rollback" },
    Flag { name: "json", value: None, help: "print the plan or sync result as JSON" },
];

const SETUP_PASSWORD_FLAG: Flag = Flag { name: "generate-password", value: None, help: "make the password of the admin: it is shown once on a terminal, or written to the file of --password-file" };
const SETUP_FILE_FLAG: Flag = Flag { name: "password-file", value: Some("PATH"), help: "where the password of --generate-password goes: a new file that only you read" };
static DEPLOY_FLAGS: [Flag; 42] = [
    Flag { name: "from-before", value: None, help: "a server that was in another network has files of the visitors of this site, or secrets of its app: the site takes them over" },
    Flag { name: "empty", value: None, help: "as --from-before, but the site begins without them; they stay on the server" },
    Flag { name: "runs-on", value: Some("SERVER"), help: "with --from-before: the server whose files the site takes over, when more than one has some" },
    Flag { name: "without", value: Some("SERVER"), help: "for a server that does not answer and that may have files of this site from the network before: the site goes on for good without them. They stay on that server. More than once for more servers" },
    Flag { name: "setup", value: Some("FILE"), help: "the one-off setup of an app with an installer (WordPress and others): a JSON file with title, admin, email and language; the password comes from the standard input, from AZPROXY_SETUP_PASSWORD or from --generate-password" },
    SETUP_PASSWORD_FLAG,
    SETUP_FILE_FLAG,
    Flag { name: "setup-later", value: None, help: "the setup comes afterwards, with azproxy site setup: the deploy ends well with the site closed" },
    Flag { name: "percent", value: Some("N"), help: "the share of the visitors that get the new version: a whole number from 0 to 100, with or without % (default: deploy.percent of azproxy.json, else 100)" },
    Flag { name: "site", value: Some("HOST"), help: "the site, by its host: one of the hosts of the file, or with no file the site to give a share to (default: all the hosts of the file; the site this folder was deployed as before). A folder without azproxy.json needs it the first time" },
    FRAMEWORK_FLAG,
    OUTPUT_FLAG,
    Flag { name: "network", value: Some("NAME"), help: "every server of this network, one after the other over ssh (default: the network the site was deployed to, else default)" },
    Flag { name: "proxy", value: Some("NAME"), help: "the one server installed from this computer; the file and the records go to it over ssh. It takes no later version of this site from your other servers, and gives them none: that is what the servers of a network do (--network)" },
    Flag { name: "root", value: Some("DIR"), help: "the state folder of a proxy that runs on this computer; the file is put there and the records are applied (run as the user the proxy runs as)" },
    Flag { name: "version", value: Some("N"), help: "with a folder: the number of this build (default: one more than the highest build of the site that this computer made or a server holds, 1 for a new site); with no folder: the version that gets the share" },
    Flag { name: "old", value: Some("N"), help: "with no folder: the version that the rest of the visitors keep (default: the live one; at 100 none is needed)" },
    Flag { name: "allow", value: Some("PATH"), help: "with a folder: a path that looks like a secret (.env, .env.*, *.pem, *.key, id_*, .git/) and goes into the page on purpose, as /PATH; can be given more than once" },
    ALLOW_FOUND_FLAG,
    OPTIMIZE_FLAG,
    DEPLOY_VALID_DAYS_FLAG,
    PHP_RUNTIME_FLAG,
    SECRET_OK_FLAG,
    PUBLIC_CODE_FLAG,
    LIMIT_FLAG,
    Flag { name: "acme", value: None, help: "after the file is on the servers, ask Let's Encrypt for the certificate of the site, as cert HOST --acme does for the network or the server that the deploy went to. It is asked for when the name of the site has an address of one of the servers and no certificate is in place; else the line says what is left to do and the command to type" },
    Flag { name: "accept-terms", value: None, help: "with --acme: you have read the terms of service of the authority and agree (needed with --acme; azproxy cert HOST --acme shows their address)" },
    Flag { name: "email", value: Some("ADDRESS"), help: "with --acme: an address for the authority to write to (optional, typed here only)" },
    Flag { name: "staging", value: None, help: "with --acme: the staging service of Let's Encrypt, whose certificates are for trying" },
    Flag { name: "new-account", value: None, help: "with --acme: make a new account key (see azproxy help cert)" },
    Flag { name: "key-env", value: Some("NAME"), help: "upload the folder over HTTPS with the deploy key in this variable of the environment (azproxy help deploy-key), for a CI job: no login on a server and no key of yours is needed. NAME is the name of the variable, never the key" },
    Flag { name: "key-file", value: Some("FILE"), help: "the same, with the deploy key in this file" },
    Flag { name: "key-stdin", value: None, help: "the same, with the deploy key on the standard input" },
    Flag { name: "preview", value: None, help: "with a deploy key: only who has the link sees the version. The link is printed" },
    Flag { name: "ask", value: None, help: "with a deploy key: the version waits until a person lets it live (azproxy deploy-key approve)" },
    Flag { name: "minutes", value: Some("N"), help: "with --preview: how long the link works (default 10080, 7 days, which is the most)" },
    Flag { name: "commit", value: Some("ID"), help: "with a deploy key: the commit, for the list of the owner (default: what GitHub, Forgejo, GitLab or azci say in the environment)" },
    Flag { name: "at", value: Some("ADDRESS"), help: "with a deploy key: ask this server and not the addresses of the site's name, ADDRESS or ADDRESS:PORT; can be given more than once. http://127.0.0.1:PORT is a proxy on this computer" },
    Flag { name: "json", value: None, help: "with a deploy key: print what was done as one line of JSON, with the link of a preview" },
    Flag { name: "dns", value: Some("NAME"), help: "after deploying, sync this DNS name at Cloudflare to the network servers (requires --token -)" },
    Flag { name: "token", value: Some("-"), help: "with --dns (or the saved DNS name of the network): read the Cloudflare API token from standard input" },
    Flag { name: "replace", value: None, help: "with --token -: allow replacing or removing existing non-azproxy A/AAAA records and print the old IPs for rollback" },
];

static DEPLOY_KEY_FLAGS: [Flag; 13] = [
    Flag { name: "site", value: Some("HOST"), help: "the site" },
    Flag { name: "proxy", value: Some("NAME"), help: "the proxy that serves the site (a name of this computer)" },
    Flag { name: "network", value: Some("NAME"), help: "every proxy of this network: they hold the same keys, and a key that is stopped is over on each of them" },
    Flag { name: "root", value: Some("DIR"), help: "the state folder of a proxy that runs on this computer (run as the user the proxy runs as)" },
    Flag { name: "may", value: Some("WORD"), help: "create: what the key may do. preview: versions that only who has their link sees. ask: these, and versions that wait until you let them live. live: all of it, and versions that are live at once" },
    Flag { name: "days", value: Some("N"), help: "create: the key ends after N days, 1 to 366 (default 90)" },
    Flag { name: "previews", value: Some("N"), help: "create: at most N previews are open at the same moment, 0 to 8 (default 4); a new one closes the oldest" },
    Flag { name: "mb-day", value: Some("N"), help: "create: at most N MiB in 24 hours (default 1024)" },
    Flag { name: "key-file", value: Some("FILE"), help: "create: write the key into this new file, which only you can read, and do not show it" },
    Flag { name: "yes", value: None, help: "approve: also when the version asks for something new" },
    Flag { name: "by", value: Some("ID"), help: "create and rotate: the id of the account that makes the key (the owner without it); list: the keys that this account made, on every site when --site is left out" },
    Flag { name: "asks", value: Some("HEX"), help: "approve: only what this digest names, as list --json gave it with the version" },
    JSON_FLAG,
];

static PRINT_UNIT_FLAGS: [Flag; 3] = [ROOT_FLAG, Flag { name: "instance", value: Some("NAME"), help: INSTANCE_HELP }, Flag { name: "mode", value: Some("system|user"), help: MODE_HELP }];

/// What `--mode` means, for `install` and `print-unit`.
static MODE_HELP: &str = "system (the default): a service of the system with a user of its own, installed with root or sudo. user: a service of the user that signs in (systemctl --user), with the program, the settings and the state folder in its home; it needs no sudo and listens on the ports the server lets a user take (from 1024 up on most servers). A proxy that is installed again keeps its mode";

static ACME_CHECK_FLAGS: [Flag; 5] = [
    CONFIG_FLAG,
    ROOT_FLAG,
    Flag { name: "site", value: Some("HOST"), help: "the host the certificate is for" },
    Flag { name: "key-file", value: Some("FILE"), help: "the account key, PEM text, mode 0600" },
    Flag { name: "settings-file", value: Some("FILE"), help: "the settings of the site (the text of sites/HOST/acme.txt)" },
];

static CHECK_FLAGS: [Flag; 2] = [Flag { name: "site", value: Some("HOST"), help: "refuse a certificate that does not name this host" }, LIMIT_FLAG];

static PROBE_FLAGS: [Flag; 6] = [
    Flag { name: "port", value: Some("N"), help: "the port to ask (required)" },
    Flag { name: "host", value: Some("ADDRESS"), help: "the address to ask (default 127.0.0.1)" },
    Flag { name: "path", value: Some("PATH"), help: "the path to ask for (default /)" },
    Flag { name: "site", value: Some("HOST"), help: "the site to ask for, by its host name" },
    Flag { name: "seconds", value: Some("N"), help: "how long an answer may take: from 1 to 120 seconds; default 5" },
    Flag { name: "tls", value: None, help: "ask the HTTPS listener which certificate it shows for --site" },
];


static KEYGEN_FLAGS: [Flag; 2] = [
    Flag { name: "new-link-key", value: None, help: "make a new key for the links to the other servers in place of the one that is there. azproxy network move does it for a server that was in the network before" },
    ROOT_FLAG,
];
static NETWORK_FLAGS: [Flag; 4] = [
    Flag { name: "yes", value: None, help: "with move and delete --forget: do not ask; needed for a server with sites, and for a network with servers, when there is no terminal to ask on" },
    Flag { name: "forget", value: None, help: "with delete: only this computer forgets the network, also one with servers; they are not asked and go on as before" },
    Flag { name: "leave-open", value: None, help: "with delete --forget --yes: also when the ACME account of the network is not changed to its end, so that a server that was taken out goes on knowing a good key" },
    JSON_FLAG,
];
const JSON_FLAG: Flag = Flag { name: "json", value: None, help: "print the result as JSON (one object) instead of lines" };

static LIST_FLAGS: [Flag; 1] = [JSON_FLAG];

static KEEP_FLAGS: [Flag; 4] = [
    Flag { name: "root", value: Some("DIR"), help: "the folder of the proxy (default /var/lib/azproxy)" },
    Flag { name: "runner-home", value: Some("DIR"), help: "the folder of the app runner, when apps run there" },
    Flag { name: "site", value: Some("HOST"), help: "list only this website" },
    Flag { name: "to", value: Some("DIR"), help: "save it below this folder; the services must not run" },
];

static REMOVE_FLAGS: [Flag; 4] = [
    Flag { name: "forget", value: None, help: "do not ask the server: only take it out of your list (the machine is gone or cannot be reached; if it is still on, the proxy keeps running there)" },
    Flag { name: "yes", value: None, help: "do not ask; needed when there is no terminal to ask on" },
    Flag { name: "token", value: Some("-"), help: "the token of the DNS host (Cloudflare, Zone DNS Edit) on the standard input, --token - < FILE: the record of the server is deleted from the DNS name of each network it leaves. Needs --yes, because the standard input holds the token" },
    JSON_FLAG,
];

static UPDATE_FLAGS: [Flag; 4] = [
    Flag { name: "network", value: Some("NAME"), help: "the servers of this network (default: all your servers)" },
    Flag { name: "check", value: None, help: "say what each server runs and what the newest release is; change nothing" },
    Flag { name: "rollback", value: None, help: "start the programs again that ran before the last update" },
    JSON_FLAG,
];

static DISCOVER_FLAGS: [Flag; 2] = [Flag { name: "seconds", value: Some("N"), help: "how long to listen: from 1 to 30 seconds; default 3" }, JSON_FLAG];

static ANNOUNCE_FLAGS: [Flag; 4] = [
    Flag { name: "name", value: Some("NAME"), help: "the name of this machine (default: its host name)" },
    Flag { name: "ssh-port", value: Some("N"), help: "the port of its ssh server (default 22)" },
    Flag { name: "port", value: Some("N"), help: "the port of its proxy, when it has one (default: none)" },
    Flag { name: "seconds", value: Some("N"), help: "how long to answer: from 1 to 86400 seconds; default 3600" },
];

/// Every command, in the order the help prints them.
pub static COMMANDS: [Command; 49] = [
    Command {
        name: "install",
        summary: "put azproxy on a server over ssh and start it, or bring it to this version",
        usage: "install (USER@HOST[:PORT] | --server NAME) [--key FILE] [--name NAME] [--instance NAME] [--binary FILE] [--port N] [--bind ADDRESS] [--https-bind ADDRESS | --public] [--https-port N] [--redirect-port N] [--tls-require-post-quantum] [--proxy-from LIST] [--mode system|user] [--runner] [--runner-files DIR] [--host-key SHA256:...] [--lan] [--network NAME [--dns NAME] [--token -]] [--location LAT,LON [--label TEXT]]",
        details: "Four steps. Connect: the host key is confirmed first and checked on every later run. Copy: the program goes to a private folder. Install: the user azproxy, its folders, the program, the key of the proxy, the public control key of this computer (made at the first run, see azproxy help control-key) and a systemd service. A proxy that takes records from another owner key already keeps it, and the command says so. Check: the service is active and answers.\n\nWith --server NAME the login, the ssh port, the host key and the key file come from servers/NAME in the folder of azproxy, the list that AzWorkspace keeps (a flag you give wins, and the proxy is called after the server unless --name says otherwise). A server whose key is in the key store of AzWorkspace is installed from AzWorkspace; this program reads a key from a file.\n\nYou can run it again and again. What is as wanted is left alone. A program that changed is replaced and the service is restarted. The settings are kept unless --port, --bind or an HTTPS flag is given. The user needs root, or sudo without a password.\n\nHTTPS is on when --https-bind (or --public, which is --https-bind 0.0.0.0) is given. When the server has a firewall that is on (ufw or firewalld) and does not list port 443 or 80, the last lines say so and name the command that opens them; the install changes no firewall. The proxy then listens on that address for HTTPS (port 443) and on port 80 for a redirect to HTTPS. Plain HTTP is never served on a public address. Put a certificate in place with azproxy cert. Until then the HTTPS port refuses handshakes and the redirect answers 503.\n\nA visitor whose browser lists a post-quantum key exchange gets one. Any other visitor gets a classical key exchange. With --tls-require-post-quantum that visitor gets no answer.\n\nThe program for the server is a static Linux binary. Build it with --no-default-features and a musl target. The error says the exact command when it is not found.\n\nWith --instance NAME the proxy is a second one on a server that has one. It gets a service azproxy-NAME, a user azproxy-NAME, a state folder /var/lib/azproxy-NAME and a settings file /etc/azproxy/azproxy-NAME.conf. Give --port too, because two proxies cannot listen on one port. The program file is the same for every proxy of the server: installing a new program restarts the proxy that is installed, and the others run the old program until they are installed again. On this computer the proxy is called HOST-NAME unless --name says otherwise. Without --instance the names are the ones azproxy has always used.\n\nWithout --key the key is the first of id_ed25519, id_ecdsa and id_rsa in your .ssh folder. The ssh of this computer runs as you run it by hand, so your own ~/.ssh/config applies to every connection (Host entries, ProxyJump, ProxyCommand, Match). To bring every proxy of this computer to the program that is here, run azproxy update. With --lan the machine is one on your local network, for debugging with a machine of your own: azproxy discover lists the machines that answer azproxy announce, and the host key that is shown must be the one the machine says.\n\nWith --runner the app runner goes on the server as well, after the proxy: azrun, the service that starts the apps of the sites of the kind wasix under Wasmer, and its engine. They come with PHP from the newest signed release. --runner-files names a folder of your own instead: azrun-<triple> and wasmer-<triple> for the server, and a folder tools with the packages that your sites name. Each package is put in the tools folder of the runner under its SHA-256. The runner is a service of its own with a user of its own, azrun (azrun-NAME for an instance), and the apps get the loopback network and no other. The proxy joins the group azrun, so it reaches the socket of the runner and hands it the files of a version; it restarts once for that. A proxy that has a runner takes sites of the kind wasix, and one that has none refuses them and names this flag.\n\nWith --network NAME the server joins that network once the program runs (the network is made when there is none), and --location LAT,LON, with --label TEXT for a name, keeps where the server is. The flags are read before the server is touched. A server that is a member stays one when install runs again. azproxy status --network NAME shows the places and the nearest servers. The new server then gets the sites of the network, one line each: a site that follows a link follows it there too when your key signs what lies there, or one that you approved for the site (for any other link the line names the command), a site that was deployed as a file gets the build of this computer when it is the version live on the other servers, in the same mode, and a certificate from the authority comes with it when this computer holds the account of the network. A site that cannot be brought is named with the command that brings it.\n\nAfter a server joins, the signed proxy list of the network goes to every server of it: the name, the key fingerprint, the addresses and the place of each server, signed with the control key of this computer. Each server keeps the list with the highest serial and asks the other servers of the list for a newer one every poll-seconds, on port 80. With --dns NAME the network has a name in DNS, and a line names the address records that name has to have.",
        flags: &INSTALL_FLAGS,
        positionals: 1,
        examples: &["azproxy install root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --binary target/x86_64-unknown-linux-musl/release/azproxy", "azproxy install --server pages --public", "azproxy install --server pages --public --runner", "azproxy install root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --https-bind 0.0.0.0", "azproxy install root@203.0.113.7 --name us-east --public --network main --location 37.77,-122.42 --label \"San Francisco\"", "azproxy install root@203.0.113.8 --name eu-west --public --network main --dns main.pages.example.org --token - < cloudflare-token.txt"],
    },
    Command {
        name: "network",
        summary: "the servers that show the same sites",
        usage: "network [--json] | network create NAME | network move SERVER NAME [--yes] | network remove SERVER | network delete NAME [--forget [--yes [--leave-open]]]",
        details: "azproxy network shows every network of this computer, its servers and whether each one answers; default stands first. The exit status is 75 when a server does not answer.\n\nA network is a group of servers that show the same sites. A deploy to it puts the same file on each of them, and a server that was off takes what it missed from the others. A server is in one network at most, and a network has at most 15 servers. azproxy install puts a new server into default, or into the one of --network.\n\ncreate makes an empty network. move takes a server out of the network where it is and puts it into the other one, which brings its sites; the server has to answer. The sites that it shows go on there with the version and the certificate that they have, and get no new one of either, until each of them is published in the new network: move names them, and the ones with files of visitors, and asks first. remove takes a server out of its network: the others refuse it from then on, and it gets no further version. It keeps the sites that it has and still answers with them; to take one away: azproxy site remove HOST --proxy SERVER --from-before (without HOST: all of them). A server that was off during a move or a removal is told by the same command later. delete takes away a network that has no server. With --forget it goes from this computer alone, whoever is in it, after the command said what goes on without it and asked: that is for a network that another computer of yours has deleted and made again. A change of the ACME account that is open is tried once more before; what stays open is in the question, and without a terminal it needs --yes --leave-open. This computer refuses to change such a network and says so.\n\nThe servers know each other by a list that the control key of this computer signs. Each change signs a new one, and the servers hand it to each other. Before that each server is asked for the list it has: when another computer of yours changed the network, that is taken over first and said. A server that was taken out stays out; when it is moved back, the command has it make a new key for its links to the others.",
        flags: &NETWORK_FLAGS,
        positionals: 3,
        examples: &["azproxy network", "azproxy network create shop", "azproxy network move web1 shop", "azproxy network remove web1", "azproxy network delete shop"],
    },
    Command {
        name: "follow",
        summary: "tie a proxy to a public link of your page",
        usage: "follow LINK (--proxy NAME | --network NAME | --root DIR) [--site HOST] [--from-before [--runs-on SERVER] | --empty] [--without SERVER]...",
        details: "LINK is the whole link, with the part after the #: https://drive.azlin.io/l/abcdefghijkl#pk=<64 hexadecimal digits>. The part after the # is the id of the publisher: the 64 hexadecimal digits that package prints. The proxy keeps it and takes only files that this publisher signed. Quote the link in your shell: the # starts a comment there.\n\nThe proxy asks the link every poll-seconds (60 by default) with the tag of the file it saw last. The answer 304 means the file is the same and costs one small request. A new file is read in pieces, checked with every rule (it must be for this proxy, signed by the key of the link, the same site, not older than the live version), and switched in. The old version answers until then. A link that is gone (404 or 410) or does not answer leaves the live version in place, and the proxy asks again, with longer waits (backoff-seconds) while it fails.\n\nOnly https links are followed (http only for this computer). A link whose name resolves to an address of this computer or of a private network (127.x, 10.x, 172.16 to 172.31, 192.168.x, 169.254.x and the like) is refused when the proxy connects, and followed when the setting link-private is 1 (a test bed). A redirect is never followed: use the address it points to. The fragment is not sent to the server and is not kept apart from the key.\n\nThe site is named with --site HOST: the host of its address (pages.example.org). The first time that names a new site, the proxy makes its folder. A proxy with one site needs no --site.\n\nThe proxy looks at once and says what it found.\n\nWith --network NAME every proxy of the network follows the same link, each on its own: they ask it every poll-seconds, so a new file reaches them within that time of each other, and not at one moment. The site is needed then. A proxy that fails does not stop the others. The exit status is 1 when one refused or failed and 75 when one did not answer.",
        flags: &FOLLOW_FLAGS,
        positionals: 1,
        examples: &["azproxy follow 'https://drive.azlin.io/l/abcdefghijkl#pk=9f2c...' --proxy pages"],
    },
    Command {
        name: "deploy",
        summary: "put a folder, a .sdt file or a public link of a page on the servers and say who sees it (signed)",
        usage: "deploy [FOLDER | FILE.sdt | LINK] [--percent N] [--site HOST] [--framework NAME] [--output DIR] [--network NAME | --proxy NAME | --root DIR] [--version N] [--old N] [--allow PATH] [--allow-found] [--optimize LIST] [--valid-days N] [--php-runtime DIR] [--secret-ok PLACE] [--public-code CODE] [--setup FILE [--generate-password [--password-file PATH]]] [--acme --accept-terms [--email ADDRESS] [--staging] [--new-account]] [--limit NAME=VALUE] | deploy FOLDER (--key-env NAME | --key-file FILE | --key-stdin) [--site HOST] [--framework NAME] [--output DIR] [--preview | --ask] [--minutes N] [--commit ID] [--at ADDRESS] [--json]",
        details: "deploy puts one version of a site on the servers and says who sees it. FOLDER is packaged first, with the checks of azproxy help package; FILE.sdt is read back on this computer before anything is sent. The file goes over ssh (the host key is checked first) to every server of the network (--network, else the network this site was deployed to, else default), to the one server of --proxy, or to the proxy of this computer with --root. Each server checks the file against the key that signed the first one, and that the version is not older than the live one (refuse-older). A file that names several hosts goes to every server once for each host; --site picks one of them. The first time give the folder; azproxy remembers the site and the network for it, so the next time azproxy deploy FOLDER is enough.\n\nA FOLDER without azproxy.json gets one: azproxy reads from its files which framework makes the pages (azproxy template list names the ones it serves), takes the folder of the finished pages, and writes the azproxy.json with the host of --site. Build the site first. The rules of _redirects and _headers in the finished pages go into the file as well, and each line that has no equal is named. --framework and --output say it when the files do not. After that the azproxy.json is the file of the site: change it as you like. One that was made of a template and still has its example address (website.example.org) gets the host of --site as well.\n\nLINK is the whole link of a public page, with the part after the #, as azproxy help follow shows it: https://drive.azlin.io/l/abcdefghijkl#pk=<64 hexadecimal digits>. Quote it in your shell. The proxy of --proxy NAME, every proxy of --network NAME (with --site HOST) or the proxy of this computer with --root DIR follows the link and takes each new file that the publisher of the link signed; the file comes from the link, and the proxy asks the link every poll-seconds.\n\nThen the control key signs a record that gives the new version its share. --percent N is a whole number from 0 to 100, with or without the %; without it the share is deploy.percent of azproxy.json, else 100. At 100 everybody gets the new version. Below 100, N of every 100 visitors get it and the rest keep the version that is live (or the old one of the share that is on). At 0 the version is on the servers and nobody sees it; azproxy site preview shows it to one browser.\n\nThe first version of a site is live for everybody at once. After it the site is in the mode staged: a new version is put on the servers, the version that is live keeps answering, and the share says who sees the new one. With \"first\": \"staged\" under deploy in azproxy.json the first version is kept too, and so is each next one until a version has been live: nobody sees the site until azproxy deploy --percent 100. A site in the mode auto (azproxy site mode) goes live with each file at once, so a share below 100 is refused with the command that switches the mode. A site of the kind wasix is taken by a proxy that has the app runner (azproxy install --runner): the runner answers the requests for the app, and the proxy answers the files that the site names in [[routes.static]] from its tree.\n\nWith no FOLDER and no file, azproxy deploy --percent N gives the share to the version that is on the servers already: the version of the share that is on, else the newest staged one. --version N names another: the number of a build that this computer made or any number the servers name (also a build of CI); --old N names the version that the rest of the visitors keep. azproxy deploy alone is --percent 100. Run in the folder that was deployed, it has all it needs: the site is the one of the folder and the servers are its network. The servers are asked only for what was not named.\n\nA visitor stays on one version. The first request picks a bucket from 0 to 9999 and sets it in a cookie for a day. A client that sends no cookie gets its bucket from a hash of the site, the version, the address of its connection and its User-Agent. It gets the same version every time, from every proxy of the network. Visitors behind one address with one browser share a bucket, so for them the share is uneven; a CDN in front makes it uneven for every visitor of one edge. When the share rises, nobody goes back to the old version.\n\nWhile a share is on, the answers of the site are private to one visitor in a cache (Vary: Cookie, Cache-Control: private).\n\nProxies switch one after the other. A proxy that has not read the record yet answers by the old rule: the time is the next look at the control link (poll-seconds), or the loop of ssh over the members of a network. A proxy that does not have the version yet keeps serving what it served until the version is there and verified. azproxy status says what each proxy does.\n\nEach server has its line, and one that fails does not stop the others. The exit status is 0 when every server gives its visitors what was asked for, 1 when one refused or failed, and 75 when one did not answer or its state is not known; run the same deploy again and a server that has the file takes it as it is. The file is kept in the folder of azproxy as the newest build of the site (builds/HOST.sdt); azproxy package FOLDER FILE.sdt makes the file that you publish at a link or keep.\n\n--setup FILE sets up an app before the first visitor, with its admin, when its package names a setup step (run.setup in azproxy.json; the templates of WordPress and Laravel have one): FILE is a JSON object such as { \"title\": \"My shop\", \"admin\": \"ada\", \"email\": \"ada@example.org\", \"language\": \"de_DE\" }. With \"database\": \"outside\" the setup waits for the database that you connect to the site. The password is no argument and no part of FILE: it is read from the standard input or from the variable AZPROXY_SETUP_PASSWORD, or --generate-password makes one. It travels sealed to the key of each server, and the servers forget it once the setup has run. Until then nobody reaches the site. The setup runs once, on one server; a site that is there already is left as it is.\n\n--acme asks Let's Encrypt for the certificate of the site once the file is on the servers, as azproxy help cert tells (one server of a network orders it and the others take it). The name of the site must already have an address of one of the servers: when it has none, the line names the addresses of the servers and the command that orders the certificate after the record is made. A site that has a certificate in place keeps it.",
        flags: &DEPLOY_FLAGS,
        positionals: 1,
        examples: &["azproxy deploy docs", "azproxy deploy my-blog --site blog.example.org", "azproxy deploy 'https://drive.azlin.io/l/abcdefghijkl#pk=9f2c...' --proxy pages", "azproxy deploy docs.sdt --percent 10", "azproxy deploy --percent 25", "azproxy deploy docs.sdt --proxy pages --site docs.example.org"],
    },
    Command {
        name: "accept",
        summary: "take one file into the proxy of this computer (what deploy runs on the server)",
        usage: "accept FILE [--staged] [--config FILE] [--root DIR] [--site HOST] [--limit NAME=VALUE]",
        details: "Run it as the user the proxy runs as. It makes the checks of deploy, decodes the version, and names it in state/current. Exit status: 0 when the file is live (or already was), 2 when it was refused, with the reason. It works on the site named with --site HOST, or on the only site there is.",
        flags: &ACCEPT_FLAGS,
        positionals: 1,
        examples: &["sudo -u azproxy azproxy accept /tmp/site.sdt"],
    },
    Command {
        name: "trust",
        summary: "set the owner key a proxy takes signed records from (run on the server)",
        usage: "trust (KEYFILE | --key-file FILE) [--config FILE] [--root DIR] [--replace]",
        details: "KEYFILE is the public control key of the owner (a text file that starts with azproxy-control-public 1). The proxy keeps it in control/owner.pub and takes records signed by it, and by nothing else. A proxy that has a key refuses another one unless you give --replace: changing the owner is done on purpose, at the server.",
        flags: &TRUST_FLAGS,
        positionals: 1,
        examples: &["sudo -u azproxy azproxy trust /tmp/owner-control.pub"],
    },
    Command {
        name: "apply",
        summary: "apply a bundle of signed records from the owner (run on the server)",
        usage: "apply FILE [--config FILE] [--root DIR]",
        details: "FILE is a bundle of records (azproxy-records 1), each with the signature of the owner's control key. Every record is checked: the signature, that it is made for this proxy, that its counter is above the last one applied, that its date is not more than a day ahead, and that it is not older than the setting record-days (30 days) or than the end it names itself (--valid-days when it was signed). A record that fails a check leaves the proxy as it was, and the others go on. A page record with state removed moves the folder of the site to sites/.removed/ (the folder is kept). A proxy record writes the settings that are read when the proxy starts again, over the settings file and under --limit. Exit status: 0 when every record was applied or was applied before, 2 when one was refused.",
        flags: &APPLY_FLAGS,
        positionals: 1,
        examples: &["sudo -u azproxy azproxy apply /tmp/records.txt"],
    },
    Command {
        name: "control-key",
        summary: "print the public control key of this computer (made at the first run)",
        usage: "control-key",
        details: "The control key signs the records that change a running proxy: the removal of a site and the settings. It is a key of suite 3 (Ed25519 and ML-DSA-87 together). Its secret half is an entry of the keyring of this computer (service io.azlin.azproxy, item control-key) in a build that has the keyring feature, and the file control.key (mode 0600) in the folder of azproxy otherwise, or when the system has no keyring. It is never printed.\n\nThis prints the public half: a text of three lines. Give it to the proxy once, on the server, with azproxy trust. Redirect it to a file: azproxy control-key > owner-control.pub",
        flags: &[],
        positionals: 0,
        examples: &["azproxy control-key > owner-control.pub"],
    },
    Command {
        name: "site",
        summary: "what the proxies have for each site; take a site away, pause it, set its mode, approve a build, pin it in memory, or tell the browsers that keep it",
        usage: "site (list | show HOST | preview [HOST] ([--version N]... [--minutes M] | --revoke) | remove HOST | remove [HOST] --from-before | uploads HOST (--from-before [--runs-on SERVER] | --empty) [--without SERVER]... | mode HOST (staged | auto) | pause HOST | go-on HOST | approve HOST (FILE.sdt | off) | ask-again HOST PUBLISHER | setup HOST setup.json | password HOST ADMIN | pin HOST (on | off) | pinned | client HOST (on | reload | off | clean)) [--proxy NAME | --network NAME | --root DIR] [--out FILE] [--valid-days N] [--later] [--generate-password [--password-file PATH]] [--yes] [--json]",
        details: "site list says, for each proxy and each site, the live version, the versions kept and not live, the mode, the rollout, the preview links in force (how many, when the last ends), the size and when it changed, and then one line: all N proxies agree, or which one differs and how. site show HOST says the same for one site, with the root of each version. Without --proxy, --network or --root it asks every proxy installed from this computer, one after the other, over ssh; a proxy that cannot be asked is a line with the reason. With --root it reads the folder of a proxy that runs on this computer (run as the user the proxy runs as). With --json the whole answer is one object.\n\nA server that was moved to another network shows a site from the network before until the site is published in the new one; site list names these copies. When such a copy has files of visitors, or secrets that azproxy made for the app, a deploy asks once whether the new site takes them over, and without a terminal it stops and names both answers. site uploads HOST says it for a site that is on the servers already. The files are copied, never moved, and the other servers of the network before go on knowing the secrets. site remove HOST takes the site and these copies away; with --from-before only the copies go, and without HOST all of them. What the apps wrote stays on the server.\n\nsite preview HOST lets one browser see a version before it is live: it prints one link for each --version (default: the newest one that is not live yet). Without HOST it is the site that this folder was deployed as. A browser that opens its link sees that version of the site, whatever share the deploy gives, until the grant ends: from 1 minute to 7 days, 60 minutes unless --minutes says more. The link is https://HOST/?azp-preview=TOKEN. The proxy answers it with a redirect to the same address without the token, and a cookie that holds the token. Two --version flags make two links: one browser on the new version and one on the old.\n\nThe token is made here and printed once. The record holds only a hash of it, so the proxy and the file of records cannot tell it, and this program keeps no copy. A link that matches no grant, and a browser with the cookie of one that is over, get a page that says that the preview is not available, never the live site: a form that is filled in there would change it. A visitor cannot tell whether a link ever worked. The link is printed when every server that answers has loaded the version.\n\nThe app of a preview works on copies of its folders, and its mails go to nobody. A version that visitors of the site get as well, the live one or one with a share, has one app for all: what is done with its link is done on the live site, and its mails go out. A database outside the servers is the same one for the preview and the live site.\n\nEach run replaces every grant of the site. site preview HOST --revoke takes them all back: a browser that holds a cookie gets the page that says so, with the way to the site. A site has at most 8 grants.\n\nWhile a link works, the answers of the site are private to one visitor in a cache (Vary: Cookie, Cache-Control: private). The version must be on the proxy: it is kept, because a version that a preview names is not removed.\n\nsite remove, site mode, site approve, site pin and site client sign a record for the proxy named (for each proxy of a network, with --network) and send it. The proxy checks the signature against the owner key it was given (azproxy trust), that the record is for it, and that its counter is above the last one.\n\nsite approve HOST FILE.sdt lets this build on the site and no other: from then on every proxy refuses a file for HOST that is not this build, whatever way it comes, also by your own deploy: approve the file first. With --later, a newer build of the same publisher is taken too when it asks for nothing new: no other host, program, secret, storage, database, statement, outgoing host or server function. The publisher of the file becomes the publisher of the site. Approve first, then deploy the file. site approve HOST off ends it.\n\nsite ask-again HOST PUBLISHER lets nothing new of this publisher (64 hexadecimal digits) go live without an approval: what is live stays, and every later version waits, also on a site that follows a link. AzWorkspace sends it when a person is removed.\n\nsite setup HOST setup.json sets up an app that waits for it (azproxy help deploy, --setup). site password HOST ADMIN gives the admin with this login name a new password, from the standard input, from AZPROXY_SETUP_PASSWORD or made by --generate-password; whoever is signed in as this admin is signed out.\n\nsite pin HOST on keeps the index and eligible static bodies of HOST resident in memory within memory-mb minus surge-headroom-mb, refusing with pin-budget-exceeded when the pinned budget would be exceeded. site pin HOST off removes HOST from control/pinned.txt so its static bodies may be evicted when memory is needed. site pinned lists every pinned host and the live memory figures for each proxy.\n\nsite client HOST is for a site whose pages run in the browser (a PHP site with \"runs\": \"browser\", or a packed app): the browser keeps its files and asks the proxy which version is current. reload makes every tab that shows another version than the current one load its page again, once: use it after azproxy rollback when a version was broken. A page that was open before a deploy goes on with the files of its version until the next deploy, also with one that you took out of the site; reload and off end that. off takes the service worker and everything it kept out of each browser that comes by, also out of one that was away for months, and the site is what the server answers. on is the ordinary state. clean has every browser delete what it kept and load the site again, also one that was away for months, and loads each open page again, once: use it when somebody could run a script of his own on a page of the site and the hole is closed. It also removes a background script (service worker) that such a person left in the browsers, and whatever the pages of the site have stored there; cookies stay, so end the sign-ins of the site as well. Until then a tab in which such a script runs can hand it on to the pages that are opened from it, also after a deploy. Give clean to all servers of a network together (--network), and once more when one of them was not reached or a new one has joined: a visitor who comes from a server without it to one with it starts clean again. The other three words stay as they are.\n\nsite remove HOST says the site HOST is removed. The proxy moves the folder of the site to sites/.removed/HOST-TIME and stops serving the host within a second. It lists first what each server has of the site. The versions, the files of the app and the app's own keys stay on the server; the certificate with its private key and the passwords of databases and mail servers are deleted; the token of its DNS zone is deleted within seconds. It asks once before it does anything, and not at all with --yes.\n\nsite mode HOST staged keeps every new file that the proxy verifies and makes none of them live. Which visitors see which version is then said by azproxy deploy --percent. The first version of a site is held back the same way: a visitor sees a 503 with the words that no version is released, until a deploy gives one a share. site mode HOST auto is the mode a site has by default: a new verified file goes live at once. It is refused while a share of the visitors gets a new version: finish that with azproxy deploy --percent 100 or azproxy deploy --percent 0.\n\nWith --out the signed records are written to a file instead of being sent: give the file to the server by any means and run azproxy apply there.\n\nA record is valid for 30 days after it was signed (the setting record-days of the proxy); a proxy that finds an older one refuses it as record-expired, with its age and the setting that ended it: sign the record again. --valid-days N gives the records an end of their own, from 1 to 366 days from now. site pause HOST --network NAME answers every visitor with a short page and 503 on all servers of the network, for the app, its database and its jobs too, until site go-on HOST. A preview link shows the site meanwhile, and a deploy works. A server that was off hears of it from the others. A browser that keeps the site for use without a line shows its own copy until it asks again.",
        flags: &SITE_FLAGS,
        positionals: 3,
        examples: &["azproxy site list --network main", "azproxy site show pages.example.org", "azproxy site preview pages.example.org", "azproxy site preview pages.example.org --version 2 --version 1 --minutes 240", "azproxy site preview pages.example.org --revoke", "azproxy site remove old.example.org --proxy pages", "azproxy site uploads shop.example.org --from-before --network main", "azproxy site remove --from-before --proxy pages", "azproxy site mode pages.example.org staged --network main", "azproxy site pause pages.example.org --network main", "azproxy site pin pages.example.org on --network main", "azproxy site pinned --network main", "azproxy site client pages.example.org off --network main"],
    },
    Command {
        name: "preview",
        summary: "show a site on this computer before you deploy it",
        usage: "preview (FOLDER | FILE.sdt) [--port N] [--lan]",
        details: "Shows the site at http://127.0.0.1:8080 as a server gives it to visitors: with the same packager, redirects, headers and rules. FOLDER has an azproxy.json (azproxy template init writes one); FILE.sdt is what azproxy package wrote. When a file changes, the preview packs the folder again and the open page reloads by itself. A folder that cannot be packed at the moment changes nothing: the last good version stays, and the reason stands in the terminal and in the page.\n\nOnly this computer can open the preview. With --lan every device in your network can, over plain HTTP: a phone for example. The page then does not show the reason, because it can name folders of your computer.\n\nThe preview runs no app, no server function, no statement of a database and no sign-in. It names the ones that the site has, and such an address says so. A Content-Security-Policy that would stop the reload is opened for the one script that does it; the preview says so, and your servers send the policy as you wrote it. A policy in a <meta> tag of a page stays as it is: when the page does not reload by itself, reload it by hand.\n\nThe preview signs with a key that it forgets at the end, and keeps no file. Your own keys are not asked for. For a link that shows a version on your servers to one browser: azproxy site preview.",
        flags: &PREVIEW_FLAGS,
        positionals: 1,
        examples: &["azproxy preview my-site", "azproxy preview my-site.sdt --port 3000", "azproxy preview my-site --lan"],
    },
    Command {
        name: "rollback",
        summary: "put every visitor back on the version before (signed with the control key)",
        usage: "rollback [--site HOST] [--proxy NAME | --network NAME | --root DIR] [--out FILE] [--valid-days N]",
        details: "Everybody gets the old version again, and the new version stays on the servers and nobody sees it. While a share is on (azproxy deploy --percent 5) the old version is the one the rest of the visitors get; after the share reached 100 it is the kept version just below the live one. The servers keep the last 3 versions: when the one to go back to is gone, the sentence says so and the way is to deploy it again from its folder.\n\nIt is a deploy with --percent 0 (azproxy help deploy) with the versions found out from the servers, so it needs the site in the mode staged. To go forward again: azproxy deploy --percent 5.",
        flags: &ROLLBACK_FLAGS,
        positionals: 0,
        examples: &["azproxy rollback", "azproxy rollback --site pages.example.org --network main"],
    },
    Command {
        name: "set",
        summary: "change proxy settings, write a site secret file or say which server runs an app",
        usage: "set NAME=VALUE... (--proxy NAME | --network NAME | --root DIR) [--out FILE] [--valid-days N] [--no-restart] | set --site HOST --secret NAME (--proxy NAME | --network NAME | --root DIR) [--file PATH] | set --site HOST --runs-on SERVER --network NAME",
        details: "Signs a record with the settings for the proxy named (or every proxy of a network with --network) and sends it. The names are the ones of azproxy help limits. Every value is checked here the way the proxy checks it, and again on the server. The record holds the settings of the proxy whole: a setting that is not in it is at its built-in value, so give every one that you want to keep changed.\n\nWith --site HOST --secret NAME, reads the value of a secret from the standard input (or --file PATH) and writes it on the servers, where the proxy reads it and gives it to the app. It stays on the servers named: servers of a network hand each other only the secrets that azproxy made itself. Nothing of it stays on this computer.\n\nWith --site HOST --runs-on SERVER, says which server of the network runs an app that keeps files (uploads, plugins, a database in a file). One server runs such an app and the others pass its requests there. The servers choose it themselves when the app is new, or when one of them has its files; this command changes it. The files do not move: bring them to SERVER first. An app without files of its own runs on every server.\n\nThe proxy reads the settings when it starts. After they are applied the service is restarted (a second without an answer), unless you give --no-restart. The settings of the file /etc/azproxy/azproxy.conf and the flags of the service are under them; the --limit flags of a run at the server are over them.",
        flags: &SET_FLAGS,
        positionals: 64,
        examples: &["azproxy set poll-seconds=30 sites=4 --proxy pages", "azproxy set memory-mb=2048 surge-headroom-mb=256 --network main", "azproxy set --site wp.azlin.io --secret DB_PASSWORD --network main < password.txt", "azproxy set --site wp.azlin.io --runs-on vps2 --network main"],
    },
    Command {
        name: "relay",
        summary: "the database of a site: where it is, who may use it, its approved statements and its audit log",
        usage: "relay (bind | unbind | check | statements | approve | disable | audit | push-statements | settings [NAME=VALUE...]) --site HOST (--proxy NAME | --network NAME | --root DIR) [...] | relay add --site HOST --folder DIR --name NAME [--file PATH]",
        details: "The app of a site and the browsers of its visitors reach the database through the relay of the proxy, which alone knows the password. Write the password first: azproxy set --site HOST --secret NAME --network NAME < FILE. bind then says where the database is; it changes what is given and leaves the rest. The proxy takes a change within a second and starts the app again when its database is another one. check signs in from each server, because most databases take connections from the servers only, and lets the database read every approved statement without running it: it names the ones that cannot run there. A server that speaks MySQL and is another program (TiDB) gets a few statements in its own words, and check names them; TiDB writes in a read-only session too, so --access ro and statements of visitors need a user with SELECT alone there. unbind takes the database and its password away. A site that gets a database starts on it at once: the contents of its SQLite file are not moved over and come back with unbind, the jobs db-backup and db-snapshot do not save the database, and a preview writes to it.\n\nThe app sends the SQL it is written with. A browser sends the handle of an approved statement and its values, never SQL. relay add approves one in the folder of the site (a value goes to MySQL as text, as from PHP: write ? + 0 for a column of the type BIT, and CAST(? AS DECIMAL(65)) in a sum of very large numbers), push-statements sends the SQL to the servers, and the list goes into the package. statements lists the approved ones and says why one of them cannot run, disable refuses one from now on, approve lets it run again. audit shows, verifies or exports the log of what ran.\n\nThe certificate of the database is checked, by the authorities the server trusts or by the one of --ca.\n\nsettings shows the caps of the relay, or sets the ones that are named.",
        flags: &RELAY_FLAGS,
        positionals: 32,
        examples: &["azproxy relay bind --site wp.azlin.io --network main --engine mysql --url mysql://wp@db.example.org:3306/wp --access rw --secret DB_PASSWORD", "azproxy relay check --site wp.azlin.io --network main", "azproxy relay audit --site wp.azlin.io --proxy web1 --verify"],
    },
    Command {
        name: "access",
        summary: "who may visit a site: sign-in mode, invitations, sign everybody out",
        usage: "access (show | set | visitor | invite | passkeys | remove | rotate | sign-out | check) --site HOST (--proxy NAME | --network NAME | --root DIR) [--file PATH] [--adopt | --replace] [--member ID] [--days N]",
        details: "show prints the settings of the site as JSON, without the secrets. set takes settings in the same form: mode is anonymous, idp (an OpenID Connect provider), passkeys, team, keys (a native app holds a key) or users (the user table of the site's database). require lists the paths that only a signed-in visitor reaches; left out or empty, it is the whole site. The word nothing instead of a list leaves every path open and only offers the sign-in. After set, each server is asked what a visitor gets who has not signed in, and a path that is open although it asks for a sign-in ends the command with an error. visitor asks the same at any time. A version may close paths too (access in azproxy.json): they stay closed to everybody until the site has a sign-in of the mode that it names. A secret that is left out stays as it is.\n\ninvite prints an address: who opens it adds a passkey. passkeys lists who has one, with the name of the device and since when. remove takes every passkey of one person away and ends their sessions: a device is lost, or somebody has left. Take the person out of the team too. rotate makes a new key for the tokens, which is used an hour later; nobody is signed out. sign-out ends every session of the site at once. sign-out reaches a proxy that is off when it is back; do it also after a server has left, because that server knows the keys. check lets each proxy look at the user table, the provider and the mail server that the settings name.\n\nThe settings are signed with your control key and every proxy checks that. They go to the proxies of the network that have the site, and to every other proxy of this computer that has it, whichever network is named. One that is off when they are sent takes them from the others, over the port 80 that the proxies of a network ask each other on. set for a site that no proxy has yet puts the settings there before its first version. A deploy to a proxy without settings asks the others first: while one that may have some gives no answer, the site does not go out, and set with --replace settles who may see it. A site that had settings is closed, and not open, while they cannot be read.",
        flags: &ACCESS_FLAGS,
        positionals: 1,
        examples: &["azproxy access show --site shop.example.org --network main", "azproxy access set --site shop.example.org --network main < access.json", "azproxy access invite --site intern.example.org --member anna@example.org --proxy pages", "azproxy access remove --site intern.example.org --member anna --proxy pages"],
    },
    Command {
        name: "deploy-key",
        summary: "keys that let a CI job put versions on one site: create, list, stop",
        usage: "deploy-key (create NAME --may (preview | ask | live) | list [--by ID] | rotate NAME | revoke NAME | approve VERSION) --site HOST (--proxy NAME | --network NAME | --root DIR) [--days N] [--previews N] [--mb-day N] [--key-file FILE] [--yes] [--asks HEX] [--json]",
        details: "A deploy key is for a program that has no account on your servers, a CI job for one. It puts versions of one site on every server of the site, over HTTPS: azproxy deploy FOLDER --key-env NAME. create makes a key, signs the list of the site's keys with your control key and shows the key once. list shows the keys, when each was used last, from where and for which commit, and the versions that wait for you. revoke stops a key on every server; its previews close, and what is live stays. This computer never signs a key again that it stopped or replaced. Another computer of yours does not know that: stop the key there too, or take over the folder of this one again in AzWorkspace. Until then it may sign the key again when it reaches only a server that was off at the stop. approve lets a version live that waits.\n\nA version of a key never asks for more than the last version that you put on the site yourself: no new host, secret, database, file or program. So the site needs a first version from you (azproxy deploy FOLDER). A key with ask may send such a version; it waits, and approve shows what is new.\n\nWhoever has the key can change what the site shows. For a site with an app that is its program too, which reads the secrets and the database of the site. A preview is on the address of the site, so a site with an app, server functions or a sign-in takes previews from a key that may go live only.",
        flags: &DEPLOY_KEY_FLAGS,
        positionals: 2,
        examples: &["azproxy deploy-key create GitHub --may preview --site docs.example.org --network main", "azproxy deploy-key list --site docs.example.org --network main", "azproxy deploy-key approve 14 --site docs.example.org --network main", "azproxy deploy-key revoke GitHub --site docs.example.org --network main"],
    },
    Command {
        name: "line",
        summary: "switch the WebSocket of a site on and off",
        usage: "line (on | off | status) --site HOST (--proxy NAME | --network NAME | --root DIR)",
        details: "The pages of a site can have one WebSocket to their server, wss://HOST/_azl/line, for PHP that runs in the browser: approved statements of the database. A site has none until you say on. off ends every one that is open within a second and refuses new ones; a page comes back when it is loaded again after on. The pages, the app and POST /_azl/sql go on.",
        flags: &LINE_FLAGS,
        positionals: 1,
        examples: &["azproxy line on --site blog.example.org --network main", "azproxy line status --site blog.example.org --proxy web1"],
    },
    Command {
        name: "mail",
        summary: "the mail server through which the app of a site sends its mails",
        usage: "mail (set | test | status | off) --site HOST [--host NAME] [--port N] [--user NAME | --no-login] [--keep-password] [--from ADDRESS] [--per-hour N] [--previews (hold | send)] [--to ADDRESS] (--proxy NAME | --network NAME | --root DIR) [--json]",
        details: "The app of a site has no way to the network. It hands its mails to azproxy, on a port of the loopback that it finds in SMTP_HOST, SMTP_PORT, SMTP_USER and SMTP_PASSWORD, and azproxy hands them to your mail server with TLS. The app never sees your login. WordPress needs no plugin for it.\n\nEvery mail has the sender that you set. Another address that the app had there becomes the address for answers. A mail has at most 25 MB and 50 recipients, and a site has a limit for one hour on each server.\n\nA version that only a preview shows sends no mails: azproxy takes them, the app hears that all is well, and nobody gets them. status shows how many there were and the last address, without the text. With set --previews send they go out like the ones of the site. A version that visitors of the site get as well, the live one or one with a share, always sends its mails. While a preview goes live or back, its app starts again and hears that it is to try again in a minute.\n\nset holds from the next mail on, and the app goes on running. test sends one mail and shows what the mail server answered. status shows the settings without the password, and what became of the last mails with the domains of their recipients. A mail whose end the mail server did not answer is named unknown, and azproxy sends it no second time.",
        flags: &MAIL_FLAGS,
        positionals: 1,
        examples: &["azproxy mail set --site blog.example.org --host mail.example.org --user blog --from blog@example.org --network main < password.txt", "azproxy mail test --site blog.example.org --to me@example.org --network main", "azproxy mail status --site blog.example.org --network main"],
    },
    Command {
        name: "hosts",
        summary: "the hosts that the app of a site reaches, and the ones it was refused",
        usage: "hosts --site HOST (--proxy NAME | --network NAME | --root DIR) [--json]",
        details: "The app of a site has no way to the network. It reaches the hosts that stand in run.reach of its azproxy.json, over HTTPS and through azproxy, which it finds in HTTPS_PROXY. The name in the HTTPS has to be the one it asked for. You see these hosts and say yes to them when the version is deployed; another list is another version.\n\nazproxy looks the name up itself, and a name that leads to an address of a private network, to the server itself or to the metadata of a cloud is refused. A refused host is shown here at most once in an hour for each version.",
        flags: &HOSTS_FLAGS,
        positionals: 0,
        examples: &["azproxy hosts --site blog.example.org --network main"],
    },
    Command {
        name: "alert",
        summary: "what changed on the servers, and which server is silent",
        usage: "alert [show ID | prompt ID | seen ID | seen --all | state | check | approve SERVER [--state DIGEST] | expect SERVER --program PATH --file FILE | on | off] (--proxy NAME | --network NAME | --root DIR) [--json]",
        details: "The watch of a server looks at what a break-in changes: services, programs, ports, accounts, keys. It tells the other servers of the network at once, and they say when it falls silent.\n\nalert on makes the service of the watch on the servers, alert off takes it away. approve shows how a server is now against what you approved; with --state it signs that state with the control key. expect signs that a program gets the digest of FILE, so that an update is no alarm. prompt prints an alert as a task for an agent: nothing starts one by itself. check, on the server with --root, shows its kernel, updates and settings.\n\nalert on puts a file that only looks like a key beside the keys. Whoever opens it is told at once; a backup opens it too.\n\nThe watch runs as the user of the proxy: it sees no keys of other users and no process that lives for less than half a second. Whoever is root on a server can stop the watch or make it lie; the others notice when it is silent.\n\nAfter a break-in, believe the alerts of the other servers. Example: web1 is taken over at 02:14. What web1 said until then stands on web2 and stays there; what web1 says later may come from the attacker. The alerts of web2 are signed with the key of web2, so they still count.\n\nA server keeps the first 500 alerts of another one that nobody has looked at yet, and counts the later ones: \"and 312 more since 2026-12-28 02:14 UTC\".",
        flags: &ALERT_FLAGS,
        positionals: 2,
        examples: &["azproxy alert on --network main", "azproxy alert --network main", "azproxy alert approve web1 --network main"],
    },
    Command {
        name: "http2",
        summary: "switch HTTP/2 on and off, for a server or for one site",
        usage: "http2 (on | off | status) [HOST] (--proxy NAME | --network NAME | --root DIR)",
        details: "HTTP/2 is on. off without HOST is for every site of the servers, off HOST for this site. A second later new connections are offered HTTP/1.1 alone, and nothing restarts; a connection that is open goes on as it began. A site is on when neither it nor its server is off. A server that joins the network later begins with on. azproxy status names the sites that are off.",
        flags: &HTTP2_FLAGS,
        positionals: 2,
        examples: &["azproxy http2 off --network main", "azproxy http2 off blog.example.org --network main", "azproxy http2 status --proxy web1"],
    },
    Command {
        name: "refresh",
        summary: "makes every page of a site again, for a change made straight in its database",
        usage: "refresh --site HOST (--proxy NAME | --network NAME | --root DIR)",
        details: "What an app of the network writes to its database is in its pages at once, and this command is not needed for it. It is for a change by another way: a console of the database, a program elsewhere, a file that was put into the folder of the site. A second later every page and every answer of the database that is kept is old: each page is made again, and the visitors get the one of before until then.",
        flags: &REFRESH_FLAGS,
        positionals: 0,
        examples: &["azproxy refresh --site wp.azlin.io --network main"],
    },
    Command {
        name: "numbers",
        summary: "how many visitors and requests a site had, by the hour or the day",
        usage: "numbers --site HOST [--days N] [--json | --csv WHAT] (--proxy NAME | --network NAME | --root DIR)",
        details: "Each server counts and keeps sums: visitors, pages, requests, bytes, answers by class, the time an answer took, the pages opened most and the sites visitors came from. Hours are kept for 90 days, days for five years. The times are UTC. An hour in which no server ran is shown as not counted.\n\nVisitors are an estimate, right to about 2 percent. A visitor is one address with one browser on one day. The key they are counted with changes every day, so who comes back the next day counts again: over several days the number is the sum of the days. The servers of a network hand each other their numbers every five minutes, and share the key: who is on two of them is one visitor. Programs that say they are none of a person's browsers are counted apart, as robots. No address, no browser name and no single request is written down. A page or a site is named when visitors from at least three different networks opened it or came from it that day, and its count goes on when three more came; a part of a path that looks made for one person is *. Bytes are whole MiB. Not counted: the paths under /_azl/, the redirect to https, and what is refused because the server is full.",
        flags: &NUMBERS_FLAGS,
        positionals: 0,
        examples: &["azproxy numbers --site pages.example.org --network main", "azproxy numbers --site pages.example.org --proxy web1 --days 365 --csv rows"],
    },
    Command {
        name: "changes",
        summary: "what was changed on the servers, by whom and when",
        usage: "changes [--site HOST] [--limit N] [--json | --csv] (--proxy NAME | --network NAME | --root DIR)",
        details: "Each server writes a line for every change: a version that goes live or waits, the share of the visitors that gets it, its way back, an approval, who may visit a site, the server that runs its app, the mode of a site, its previews, a page that is taken away, the settings of the server, the database of a site, its approved statements, and a secret by its name. Who is the control key or the publisher key that signed the change, or the login that ran the command on the server. A line carries the hash of the one before it: a line that was changed or taken out is reported, and the command ends with status 2. The log keeps the newest 16 MiB, about 30000 changes. The times are UTC.",
        flags: &CHANGES_FLAGS,
        positionals: 0,
        examples: &["azproxy changes --network main", "azproxy changes --site pages.example.org --network main --csv"],
    },
    Command {
        name: "control-link",
        summary: "tie a proxy to the public link where the owner publishes records",
        usage: "control-link (LINK | --remove) (--proxy NAME | --root DIR)",
        details: "The owner publishes a bundle of signed records at a public link, the same kind of link a page has: https://drive.azlin.io/l/abcdefghijkl. The proxy asks it every poll-seconds with the tag of the last bundle it took (the answer 304 costs one small request), checks every record, and applies the ones that are new. The link needs no #pk: the key a record is taken from is the owner key the proxy was given (azproxy trust, or install). Anyone who can write at the link can only offer records that the control key of the owner must have signed.\n\nA record that was applied before is no error: a bundle that is made again holds the records of before. New settings are read when the proxy starts. A bundle that changes them ends the running proxy with status 75, and the service manager starts it again (5 seconds). A link that is gone or does not answer changes nothing that was applied. azproxy status says how the last look went.\n\nThe bundle is a file of at most 256 KiB. Make it with --out of azproxy site remove and azproxy set: a file that is there already gets the new records added (the oldest go when it is full), so that a proxy that was offline takes what it missed. The records at a public link are not sealed: the settings in them can be read by anyone who has the link.",
        flags: &CONTROL_LINK_FLAGS,
        positionals: 1,
        examples: &["azproxy control-link https://drive.azlin.io/l/abcdefghijkl --proxy pages"],
    },
    Command {
        name: "connect",
        summary: "tie a proxy to a place on a drive (tests, and drive links)",
        usage: "connect PLACE-FILE (--proxy NAME | --root DIR) [--site HOST] [--publisher HEX | --no-pin]",
        details: "The place file is text:\n\n  azproxy-place 1\n  link /home/me/.config/azdrive/drive.json\n  object pages/site.sdt\n  follow latest\n\n`link` is the drive link file of AzDrive and azdrive (a `folder /path` stands in for a drive that is a folder on the server). `follow latest` is the one rule this version has: the proxy takes the newest file at `object` that it can verify. A line `publisher HEX` makes the proxy refuse a file signed by any other key.\n\nThe link and its credentials are read on this computer and sent over ssh with the place; nothing secret is in an argument list. Credentials that end (a 12-hour key) end the proxy's reading too: connect again to renew them.\n\nThe record of the proxy on this computer keeps which drive the object is in (a `drive` line: `bucket ENDPOINT NAME`, or `folder HOST PATH` for a folder), so a program that puts the file there, such as `/deploy` of AzDrive, uses that drive and no other.\n\nThe proxy looks at once and says what it found: a version is live, the place has no file yet, or the file was refused and why.",
        flags: &CONNECT_FLAGS,
        positionals: 1,
        examples: &["azproxy connect my-place.txt --proxy pages"],
    },
    Command {
        name: "template",
        summary: "list the templates, or write the folder of one to start a site from",
        usage: "template list\nazproxy template init NAME [DIR] [--site HOST] [--download] [--language LANGUAGE] [--database small|outside]\nazproxy template schema",
        details: "template list prints one line for each template: its name, its kind (static, php or app) and what it is. template init NAME [DIR] writes the files of the template into DIR (default: NAME): an azproxy.json, and the sample files that the kind needs. A file that is in DIR already stays as it is, and the answer names it. The answer lists the files it wrote and ends with a Next: line that says what to type next. With --download the folder of a WordPress site is whole: azproxy deploy DIR --setup DIR/setup.json --generate-password puts it on the servers and sets it up. template schema prints the JSON Schema of azproxy.json: save it and name it with \"$schema\" at the top of the file, and an editor completes the keys and says what each one means.\n\nThe templates are inside the program. The ones of the kind static describe a folder that a build tool wrote, with the folder to package and the rules for its files; azproxy deploy takes the right one for a project by itself. az-app is a page that runs in the browser with its own state. php, wordpress and laravel describe an app that the app runner of a proxy starts; azproxy package makes the file of such a template, and a proxy needs the app runner to serve it.",
        flags: &TEMPLATE_FLAGS,
        positionals: 3,
        examples: &["azproxy template list", "azproxy template init static docs", "azproxy template init wordpress shop --site shop.example.org --language de_DE_formal --download", "azproxy template schema"],
    },
    Command {
        name: "workflow",
        summary: "write the workflow with which azci builds a project and deploys its pages",
        usage: "workflow write [FOLDER] [--site HOST] [--framework NAME] [--output DIR]",
        details: "Writes .github/workflows/pages.yml at the top of the git repository that FOLDER (default: the folder you are in) lies in. azproxy reads from the files of the project which framework makes the pages, which program installs its packages (the lock file, requirements.txt or Gemfile), and which version of Node, Python or Ruby it states. The workflow installs, builds and hands over the folder of the finished pages, for each push to the branch that the repository is on. Nothing of the project is run here.\n\nA project without azproxy.json gets one, with the host of --site and the folder that the build will fill; the rules of _redirects and _headers go into it, and each line that has no equal is named. azci takes the azproxy.json of the commit that it built, so commit both files.\n\nA workflow that is there already stays as it is. A project whose program azci does not have is refused, and nothing is written.",
        flags: &WORKFLOW_FLAGS,
        positionals: 2,
        examples: &["azproxy workflow write --site docs.example.org", "azproxy workflow write ./website --site docs.example.org --framework docusaurus"],
    },
    Command {
        name: "package",
        summary: "make a .sdt file from a folder or an old PHP site",
        usage: "package FOLDER FILE.sdt [--site HOST] [--framework NAME] [--output DIR] [--version N] [--allow PATH] [--allow-found] [--optimize LIST] [--files] [--valid-days N] [--php-runtime DIR] [--secret-ok PLACE] [--public-code CODE] [--limit NAME=VALUE]\nazproxy package REPO [FILE.sdt] --site HOST [--overlay DIR] [--allow PATH] [--files] [--secret-ok PLACE] [--lenient] [--dry-run] [--no-history] [--fix-history]\nazproxy package OLD.sdt NEW.sdt --site HOST [--version N] [--limit NAME=VALUE]",
        details: "Reads azproxy.json in FOLDER, checks the folder against it, and writes one .sdt file: a zip that holds what azproxy.json says, its signature and the files of the site, with a gzip copy and a br copy next to each file that gets at least 5 percent smaller. azproxy.json names the site: its hosts, its kind, its routes, its headers and its cache rules. azproxy template init writes one to start from. A folder that has only the sdt.toml of an earlier version gets an azproxy.json that says the same, once; sdt.toml stays and is not read any more.\n\nThe file is signed with your owner key and written under a temporary name. It is read back with the reader that a proxy uses, every file and every copy is compared with its digest, and then the file gets its name. The first time it makes your key and the id of the host; both stay the same for every later build, so a proxy that pinned the publisher takes each new version.\n\nThe version is one more than the highest build of the host that this computer made, 1 for a new site; --version N gives a number above it. Every package adds a line to the list of builds of the host (the file builds/HOST.txt in the folder of azproxy), which deploy and preview read.\n\nThe package is smaller than the folder, and the folder stays as it is. A JPEG, PNG or WebP picture gets an AVIF form and a WebP form when they are at least 10 percent smaller and nobody sees a difference; a browser gets the best form it can show at the address of the picture. Styles, scripts and SVG pictures lose their comments and spaces, and the place where a photo was taken is taken out of it. The answer says what a visitor is sent before and after, and for each step how many files got smaller, were small already, were left as they are (and why), were not understood or failed. What was made is kept, so the next package is quick. \"optimize\": false in azproxy.json turns it off, \"optimize\": { \"pictures\": false } one part, and --optimize LIST writes it there: --optimize none, --optimize texts,copies.\n\nA PHP site with \"php\": { \"runs\": \"browser\" } gets the PHP runtime for browsers and the code that its pages use. Every visitor can read that code. So only the scripts that the pages reach and the libraries they load go out; data files, files that may hold a password, files with settings in their name and files that open a database stay on the server, and a page that needs one is made there. The warnings name them. A script of a page with a password that the scan knows for sure stops the command. The first time, and each time that another file goes out, the command stops with the names of all files that every visitor will be able to read, and with what the approved statements show: read them, then give --public-code. WordPress, Drupal, Joomla and phpBB run on the server: their pages read all settings of the site from the database, the passwords too.\n\nA file that looks like a secret (.env, *.pem, id_*, .git/) is refused until package.allow of azproxy.json or --allow names it; --allow-found writes all that were listed into package.allow. A .pem with certificates or public keys alone passes, and so does the code of a library that only names the marker of a key. Every refusal is one sentence that names the file and the way out. A warning is a line that starts with azproxy: warning:, and the file is made.\n\nThe answer says what was made and which key signed it: a link to the page ends with #pk= and that key. Your key is an entry of the keyring of this computer (service io.azlin.azproxy, item owner-key) in a build that has the keyring feature, and the file owner.key in the folder of azproxy otherwise, or when the system has no keyring. A file of an earlier version moves into the keyring in two commands, a minute or more apart: the first puts the key there, a later one compares it and removes the file. A line on the error output says each step.\n\nA file that an earlier azproxy made (sealed to a proxy) becomes the zip form with azproxy package OLD.sdt NEW.sdt --site HOST. It opens with your owner key, keeps its site id and its publisher, takes the hosts from --site, and gets a version above the old one and above every build of the host that this computer made.\n\nA folder without azproxy.json that holds finished pages, or a project that made them, gets one as with azproxy deploy: azproxy package FOLDER FILE.sdt --site HOST, with --framework and --output when its files do not say them. --site also gives an address to an azproxy.json that still has the example of its template.\n\nA PHP site without azproxy.json (WordPress, Drupal, Joomla, phpBB, Laravel, Symfony, another composer app, or PHP files without a framework) is taken apart. azproxy package REPO --site HOST detects it and writes REPO/.azproxy/: report.txt, azproxy.json (you may edit it, and then it is kept; without a change of yours each run writes it anew, and one of yours that lacks the router or opens a folder with rules is refused; what this run detected is in azproxy.generated.json), relay/ (the SQL statements of the code as a manifest of handles, the SQL by id for the relay, which is never packaged, migration.md with every SQL site, mode.toml) and build/ (the app, azrun.ini, a router for the .htaccess rewrites, and azproxy.json). The files of the repository are read, never run and never changed. Files that no page needs are in no build, in whatever folder they lie: .env files, copies (*.bak, *.old, *~, wp-config.php.old), dumps (*.sql), backups, how a person signs in elsewhere (.npmrc, auth.json) and what a version control keeps; --allow /PATH takes one in that the site needs. With FILE.sdt, the build is packaged as a folder with azproxy.json is.\n\nThe build runs on PHP 8.3. Code for PHP 4, 5 and 7 is changed on the way into build/ where PHP 8 no longer reads it ($s{0}, $row[name], (real), =& new, f(&$x), implode with its arguments the other way round, constructors with the name of the class, __autoload, a chain of ? and : without brackets), and the functions that PHP took away come with the build (mysql_*, ereg*, split, each, create_function, money_format and others). Every other file is the same, byte for byte. What answers in another way in PHP 8 and is not changed is listed with file and line in .azproxy/php-review.md.\n\nThe repository is scanned for secrets first: the working tree and every commit of the git history (private keys, tokens of Stripe, AWS, GitHub, GitLab, Slack, Google and others by their prefixes, passwords written into .env, config files, define() and README files, .env files). A finding names the place and the kind, never the value. The history is read by blob: each distinct file version once, with the commits that added it and the branches and tags that still hold it. A secret that looks live refuses the build, and the report gives the commands to clean it up, for the findings at hand: rotate it first (a rewrite does not take back a secret that was pushed), move the value to the secret file of the site on the proxy and read it with getenv, rewrite the history of every branch and tag in a mirror clone (git filter-repo when it is installed, else git filter-branch), then the push, which is yours to run. The values for the rewrite go into a file of mode 0600 in the folder of azproxy on this computer and are never printed. --fix-history writes the commands into .azproxy/fix-history.sh for review; azproxy runs none of them. A secret that is public by design is marked with --secret-ok. A browser key in a JavaScript file is a warning.\n\nOther refusals name the file and the way out: an include of a file that is not there (give it with --overlay), a .htaccess rule that is not translated, composer packages that do not allow PHP 8.3, a missing vendor folder.",
        flags: &PACKAGE_FLAGS,
        positionals: 2,
        examples: &["azproxy package ./site site.sdt", "azproxy package ./site site.sdt --version 12", "azproxy package old.sdt new.sdt --site pages.example.org", "azproxy package ./old-php-site --site old.example.org --dry-run", "azproxy package ./old-php-site old.sdt --site old.example.org --overlay ./private"],
    },
    Command {
        name: "cert",
        summary: "get a certificate for HTTPS: Let's Encrypt (renews itself) or one you have",
        usage: "cert HOST --acme (--network NAME | --proxy NAME | --root DIR) [--name NAME] [--accept-terms] [--staging] [--email ADDRESS] [--renew] [--new-account] [--wait SECONDS] [--dns-hook COMMAND | --dns-01 cloudflare --token -] | cert (--proxy NAME | --network NAME | --root DIR) [--site HOST] --cert FILE [--key FILE] [--limit NAME=VALUE]",
        details: "Asks a certificate authority (Let's Encrypt) for the certificate of HOST: azproxy cert HOST --acme --network main. The servers renew it by themselves.\n\nWhat happens. This computer makes one account key for the network (a file of mode 0600 in the folder of azproxy) and puts it, with the settings, on every server over ssh: on the standard input, never as an argument, into a folder that only the service user reads (mode 0600). First it asks every server whether it can answer the authority: HTTPS on, the redirect listener on port 80 (the authority asks only there), port 80 taken by azproxy and by no other program. A server that cannot is named with the command that fixes it, and the check leaves every file as it is. Then one server of the network orders the certificate: the one that a hash of the names of the servers and of HOST picks, the same on every run. This computer reads the certificate from that server over ssh and puts it on the others, so that a network of any size has one order and one key. A proxy that is on its own orders for itself. The authority proves the host by asking http://HOST/.well-known/acme-challenge/TOKEN on port 80: every server of the network answers it, whichever of them the authority reaches, and no answer is stored.\n\nWhen it orders. A certificate is asked for when there is none, with --renew, and when the one in place is not the one that is asked for: another name, proof, authority or token than before, a file that no authority gave, or a last try that failed. The same command again asks for nothing. A request stays on the server until the certificate is in place: a try that fails, a weekly limit or a restart does not end it. The command ends with a status that is not 0 as long as a server does not have the certificate that was asked for.\n\nThe authority has terms of service: the command shows their address and needs --accept-terms. A contact address (--email) is optional, is never read from a file, and without it the authority has none.\n\nRenewal. A server renews when a third of the lifetime of its certificate is left (Let's Encrypt gives 90 days now, 64 days from 10 February 2027 and 45 days from 16 February 2028), or in the window that the authority names when it offers renewal information (ARI, RFC 9773). The setting renew-days names a number of days instead (0 is the rule above, the default). The server that orders asks at its place in the window, spread over days by a hash of its name. A server that takes the certificate asks the authority itself only a week before the end of the one it holds, when no newer one came; run the command again to bring a renewed certificate to the others. A try that fails is tried again after 1, 2, 4, 8 and 16 hours, then every day. azproxy status shows the days left, the next try and the words of the authority on the line cert note: WARNING when a renewal failed, URGENT when it failed and a sixth of the lifetime or less is left. The old certificate keeps serving as long as it is good.\n\nLimits. Let's Encrypt (https://letsencrypt.org/docs/rate-limits/) gives five certificates for the same names in seven days. One server orders for the network, so the size of the network does not reach the limit; a server that asks for itself (after the hold ran out, or a week before the end) is counted as any other, and its status says waiting for the CA's weekly limit when it has to wait, and asks again by itself when the authority says it may. The order does not name the certificate it replaces, so a renewal counts as an order.\n\nThe account key is on every server of the network. A server that is taken out of the network without azproxy remove NAME still holds it: make a new account for the others with azproxy cert HOST --acme --new-account.\n\n--staging uses the staging service of Let's Encrypt and says so: its certificates are for trying.\n\nSeveral names. --name NAME puts one more name in the certificate: another host, or a wildcard. With the proof over HTTP each of them must be a site of the server. The certificate goes to every site of the server that it names, that has none of its own that serves, now and with every renewal.\n\nThe proof over DNS, for a wildcard name and for a server whose port 80 the authority cannot reach. With --dns-01 cloudflare --token - < FILE the servers write a text record through the API of Cloudflare: they add _acme-challenge.HOST with the comment azlin, wait --dns-wait seconds, and delete the record after the proof; no other record of the zone is touched. The token goes over ssh to sites/HOST/acme-dns.txt of every server (mode 0600), so that they renew by themselves: make one that can edit the DNS of this zone and nothing else. The command first reads what the servers have for HOST: run again without these flags, from this computer or another one, it keeps the proof, the names and the token that are there. A name that only some of the servers have is not taken over by itself: the command stops and says which server has it, and --name confirms it. --dns-hook COMMAND is a program of yours for any other DNS host; for a server it runs on this computer and the certificate is a file there.\n\nazproxy acme off HOST takes the site off ACME and deletes the token on the servers; the certificate in place serves until it ends. A site that has no certificate yet answers with a self-signed pair of the server (the status says self-signed), and the first certificate takes its place without a restart.\n\nThe connection to the directory of the authority is the one connection of azproxy that may use a classical key exchange (the authority takes no hybrid group); it is logged each time. Everything else is hybrid or refused.\n\nA certificate that you have (--cert FILE, --key FILE): Reads the certificate chain and the private key (PEM text). Checks on this computer that the pair would serve. Sends it over ssh, checks it again on the server with the server's clock, and puts it in place.\n\nThe proxy takes it at its next look (every poll-seconds), without a restart. Open connections go on with the old certificate. The next handshake uses the new one.\n\nChecked: the key is the key of the certificate (it signs, and the public key of the certificate checks the signature). The certificate has not run out and has begun. It names at least one host. The chain and the key are inside the caps (chain-bytes, chain-certs, key-bytes).\n\nNot checked: that the chain leads to a root that browsers trust. A chain from the origin authority of a CDN leads to a root that only that CDN knows. A visitor checks the chain of a public authority.\n\nThe certificate must name the host of its site. A certificate is only served for a host that it names, and the proxy never shows the certificate of one site to a visitor of another. A pair that names another host is refused and the files of the site stay as they are. On a site that is kept by ACME a certificate of yours serves until the authority's next one takes its place, and one that is its own issuer is refused: azproxy acme off HOST comes first.\n\nA pair that does not load is never written. A pair that stops loading later (it ran out) leaves the old one serving, and the reason is a line in `azproxy status`. Run this command again before a certificate runs out. `azproxy status` says the days left. renew-days is the number of days where it starts to say so.\n\nThe TLS is the pure-Rust provider rustls-rustcrypto-azul (the one azdrive uses), TLS 1.3 only. Its README says it is not audited, and its ML-KEM code is not audited either. ring, the other provider in this code base, has classical groups only and is not part of this program. Until the secrets store takes them over, the key and the certificate are one file of mode 0600 in the folder of the site: sites/HOST/tls/bundle.pem.",
        flags: &CERT_FLAGS,
        positionals: 1,
        examples: &["azproxy cert pages.example.org --acme --network main --accept-terms", "azproxy cert pages.example.org --acme --proxy pages --staging --accept-terms", "azproxy cert example.org --acme --name '*.example.org' --network main --accept-terms --dns-01 cloudflare --token - < zone.token", "azproxy cert --proxy pages --cert fullchain.pem --key privkey.pem"],
    },
    Command {
        name: "acme",
        summary: "take a site off ACME, or give a network a new account at the certificate authority",
        usage: "acme (off HOST | new-account | go-on | done | accounts | take-account ACCOUNT) (--network NAME | --proxy NAME | --root DIR) [--json]",
        details: "acme new-account makes a new account key for the network, gives it to each of its servers and ends the old account at the authority: whoever still has the old key can order nothing with it. This happens by itself each time a server leaves the network (azproxy network move, azproxy network remove, azproxy remove), because the server that goes knows the key, and when the network is deleted. When a server or the authority does not answer, the server is out all the same and the rest is written down: azproxy status names it, each later command about the network tries it again, and acme go-on tries it now. The key goes from this computer to each server, never from one server to another, and only to a server that has the newest server list. When another computer of yours made the account, azproxy status says what to type there; acme done --network NAME takes that line away when it is done. acme accounts and acme take-account are what this computer runs on a server (--root): the new key comes on the standard input.\n\nacme off HOST deletes what the servers keep to renew the certificate of HOST: the settings, the server that orders, the token of the zone, the state of the last tries. The certificate in place stays and serves until it ends; the answer names its days. The account key stays, for the other sites. To be renewed again: azproxy cert HOST --acme.",
        flags: &ACME_FLAGS,
        positionals: 2,
        examples: &["azproxy acme off pages.example.org --network main", "azproxy acme new-account --network main", "azproxy acme go-on"],
    },
    Command {
        name: "serve",
        summary: "run the proxy: answer requests and follow the place (what the service runs)",
        usage: "serve [--config FILE] [--root DIR] [--bind ADDRESS] [--port N] [--limit NAME=VALUE]",
        details: "Answers GET, HEAD and OPTIONS for the files of the newest verified version of each site. It decodes each version once and runs no code of a site itself: the requests for the app of a site of the kind wasix, with any method, go to the app runner (azrun) over a unix socket, and its answer goes back. The old version keeps answering until the new one is verified. Every poll-seconds it looks at the place of each site again. It re-reads the place file and the key each time, so connect needs no restart.\n\nOne proxy serves many sites, each by its host. Every site has its own folder, /var/lib/azproxy/sites/HOST/ (the place, the versions and the certificate). The key of the proxy, bridge.key, stays in /var/lib/azproxy/ and is shared by all sites. A request is answered by the site its Host names. A host that is no site gets 421. A site has its own thread: a link that is down or a file that is refused for one site leaves the others as they were. The settings sites and memory-mb cap the number of sites and the memory their page indexes and the page bodies that are kept ready may take together. A browser that lists br or gzip gets that copy of a file, a Range of one span is a 206, and a matching If-None-Match is a 304. The settings connections and per-address cap the connections that are open at the same moment and those of one address, busy-requests the ones that an app, a disk or a body keeps waiting, and write-seconds the time of one response. A folder in sites/ that appears is started within a second, and one that goes is stopped. A proxy of the first version keeps its files in the folder itself; they are moved into sites/HOST/ at the start, where HOST is the first name of its certificate.\n\nThe plain listener (--bind, --port) is on this computer's own address only. When the settings say HTTPS (install --https-bind), the proxy also answers HTTPS on the public address. On the redirect port it sends every request to the same address on HTTPS.\n\nA file that is refused (not for this key, not signed by the publisher, an older version, another site, damaged) is a line in `azproxy status`. It is never a crash.\n\nHTTPS is TLS 1.3 only. The proxy reads the first message of the browser. A browser that lists a post-quantum hybrid group gets one (P-384 with ML-KEM-1024, or X25519 with ML-KEM-768), even if it lists a classical group first. Any other browser gets a classical group. With the setting tls-require-post-quantum that browser gets no answer. `azproxy status` counts the handshakes of each kind.\n\nThe provider (rustls-rustcrypto-azul) is not audited, and its ML-KEM code is not audited either. ring, the other provider in this code base, has classical groups only and is not used.",
        flags: &SERVE_FLAGS,
        positionals: 0,
        examples: &["azproxy serve --root ./state --port 8080 --bind 127.0.0.1"],
    },
    Command {
        name: "sync",
        summary: "look at the place once and say what was found",
        usage: "sync [--config FILE] [--root DIR] [--site HOST] [--limit NAME=VALUE]",
        details: "One look, as serve makes it, then the result as a line. Run it as the user the proxy runs as. Exit status: 0 when a version is live or the place has no file yet, 2 when the file was refused, 75 when the place could not be reached.",
        flags: &SYNC_FLAGS,
        positionals: 0,
        examples: &["sudo -u azproxy azproxy sync"],
    },
    Command {
        name: "status",
        summary: "one line for each server: does it answer, and which version of each site it serves",
        usage: "status [NAME] [--network NAME] [--site HOST] [--long] [--json] | status (--root DIR | --config FILE) [--site HOST]",
        details: "On the computer you installed servers from, status asks each server over ssh (one after the other, a server that does not answer is a line that says so) and prints one line for each: its name, its address, whether it is ok, and the live version of each site, then one sentence about how they stand, then what to type next. With a name, or --network, it asks only those. The exit status is 75 when a server did not answer. --site HOST keeps one site. With --json the whole answer is one object, the same as azproxy site list --json.\n\nWith --long it prints the whole status of the proxy on each server, as the server prints it: where it listens, how many sites it has and the memory they may take, and for every site what it follows, whether a version is live, its certificate and the note of the last look. If the server of a link says why it refused (a plan limit, a link that is not for you yet), those words are printed, shortened. They are only shown: the proxy acts on the status code. It prints no key and no credential.\n\nOn a server, where nothing was installed from (or with --root or --config, for the proxy that runs on this computer), status prints that long text for the proxy there.",
        flags: &STATUS_FLAGS,
        positionals: 1,
        examples: &["azproxy status", "azproxy status --long web1", "azproxy status --network main --json"],
    },
    Command {
        name: "check",
        summary: "whether a site stands on every server of its network; a blocked line names the command that sets it right",
        usage: "check --site HOST [--network NAME]",
        details: "check asks every server of the network of the site over ssh, looks up the name of the site here, and prints one line for each finding: what the name points at (each address must be one of a server of the network), whether each server holds the site and which version is live there, whether they all serve the same version, the certificate on each server, the publisher each server pinned the site to (all must be the same), and whether the last version this computer built is live. A line starts with ok or blocked; a blocked line ends with the command or the record that sets it right. The last line is the verdict: ok, or the blockers by name. Nothing is changed. The exit status is 0 when nothing is blocked and 1 when something is.",
        flags: &SITE_CHECK_FLAGS,
        positionals: 0,
        examples: &["azproxy check --site pages.example.org"],
    },
    Command {
        name: "dns",
        summary: "plan or sync DNS A/AAAA records at Cloudflare for the servers of a network",
        usage: "dns (plan | sync) [--network NAME | --site HOST] --to NAME --token - [--replace] [--json]",
        details: "dns plan is a dry run that compares the A and AAAA records wanted for the servers of a network (TTL 300, proxied: false) against Cloudflare, reporting which records are already correct, which need adding, which stale azproxy records would be removed, and which existing non-azproxy records stand in the way.\n\ndns sync writes the records at Cloudflare, skips records already configured cleanly, and warns while leaving non-azproxy records untouched unless --replace is given. With --replace, replaced or removed old IPs are printed for easy rollback.",
        flags: &DNS_FLAGS,
        positionals: 1,
        examples: &[
            "azproxy dns plan --network main --to pages.example.org --token - < cf.token",
            "azproxy dns sync --network main --to pages.example.org --token - < cf.token",
            "azproxy dns sync --site pages.example.org --to pages.example.org --token - --replace < cf.token",
        ],
    },
    Command { name: "list", summary: "the proxies installed from this computer", usage: "list [--json]", details: "One line for each proxy: its name, its login, its address, what it follows and the networks it is in. With --json one object, {\"machines\": [...]}, with a row for each proxy.", flags: &LIST_FLAGS, positionals: 0, examples: &["azproxy list", "azproxy list --json"] },
    Command {
        name: "keep",
        summary: "on a server: list or save the files of the websites that nobody can make again",
        usage: "keep [--root DIR] [--runner-home DIR] [--site HOST | --to DIR]",
        details: "azproxy remove and azproxy site remove run it on the server. It prints one line, KEEP= with a JSON object: for each website its version, the folders of its app, its keys and its passwords by name. With --to DIR all of that but the passwords and the certificates is saved below DIR, and the line is KEPT= with the folder. Nothing is deleted.",
        flags: &KEEP_FLAGS,
        positionals: 0,
        examples: &["azproxy keep --runner-home /var/lib/azrun"],
    },
    Command {
        name: "remove",
        summary: "take azproxy away from a server, and keep the files of its websites there",
        usage: "remove NAME [--forget] [--yes] [--token -] [--json]",
        details: "Looks at the server, lists all that goes and all that is kept, and asks. Then the services stop, and azproxy, the app runner, their users, settings and folders are deleted there. Uploads, databases in a file, the websites, the apps' own keys and the visitors go into one folder on the server first, /var/backups/azproxy, for root alone; PUT-BACK.txt in it says how to put a website back. When that cannot be saved, the services start again and nothing is deleted.\n\nFor good go the keys of the server, the certificates, the passwords of databases and mail servers, the visitor numbers and the logs. The list names them.\n\nThe command can be said again: it goes on where it was cut off, and it takes azproxy from a server that is no longer in your list.\n\nA proxy that is a member of a network leaves it first, and the servers that stay get the proxy list without it; a network with a DNS name gets the line with the records the name has to have now, and with --token - those records are written at the DNS host. With --forget the server is not asked: for a machine that is gone.",
        flags: &REMOVE_FLAGS,
        positionals: 1,
        examples: &["azproxy remove pages", "azproxy remove old-box --forget --yes"],
    },
    Command {
        name: "update",
        summary: "bring your servers to the newest release, and back by itself when a site stops answering",
        usage: "update [NAME... | --network NAME] [--check | --rollback] [--json]",
        details: "Brings all your servers, the named ones or those of a network to the newest signed release: azproxy, and where apps run the app runner with its engine and its PHP. It says first from which version to which. One server goes alone, and 20 seconds later each of its sites is asked again; then the others follow. A service that stops, or a site that answered before and is silent now, brings the program of before back on every server of the run. Settings, keys and sites stay as they are.\n\n--check says what each server runs and changes nothing. --rollback starts the programs again that ran before the last update.",
        flags: &UPDATE_FLAGS,
        positionals: 40,
        examples: &["azproxy update --check", "azproxy update", "azproxy update web1 --rollback"],
    },
    Command {
        name: "discover",
        summary: "ask the local network which machines answer (they run azproxy announce)",
        usage: "discover [--seconds N] [--json]",
        details: "Sends one question to the local network (a multicast group and the broadcast address, UDP port 47317) and prints the machines that answer within the time: their name, address, ssh port and version. Only answers from addresses of a local network are read. Nothing is stored. To install on one: azproxy install USER@NAME --lan.",
        flags: &DISCOVER_FLAGS,
        positionals: 0,
        examples: &["azproxy discover", "azproxy discover --seconds 10 --json"],
    },
    Command {
        name: "announce",
        summary: "answer the questions of discover on the local network, for debugging",
        usage: "announce [--name NAME] [--ssh-port N] [--port N] [--seconds N]",
        details: "Run it on the machine that should be found. It listens on UDP port 47317 and answers each question with the name of the machine, its ssh port, its proxy port and the version. It answers only questions from addresses of a local network, at most 20 in a second, and stops after --seconds (an hour unless told; Ctrl-C stops it earlier). A second one on the same computer is refused.",
        flags: &ANNOUNCE_FLAGS,
        positionals: 0,
        examples: &["azproxy announce --name studio", "azproxy announce --seconds 600"],
    },
    Command {
        name: "mcp",
        summary: "the tools of azproxy for an AI agent, over stdin and stdout (Model Context Protocol)",
        usage: "mcp [--root DIR] [--tools]",
        details: "An agent program starts it and sends it messages, one JSON object a line. The tools list the sites, show the state of the servers and the versions of a site, put a folder on the servers as a staged version, give a version a share of the visitors, and send everybody back to the version before. Each tool runs the verb a person would type, with the keys of this computer. A tool that changes something says what it would do and changes nothing until the call has confirm: true. No tool prints a key, a token or a preview link, confirms the host key of a server, installs or removes.\n\nFor Claude Code: claude mcp add azproxy -- azproxy mcp",
        flags: &MCP_FLAGS,
        positionals: 0,
        examples: &["azproxy mcp --tools"],
    },
    Command { name: "keygen", summary: "make the keys of the proxy that are missing, and print their public halves", usage: "keygen [--new-link-key] [--root DIR]", details: "Prints BRIDGE_PUBLIC=<hexadecimal digits>, the public key that names the proxy in its records (3,330 digits, the public key of suite 3), LINK_ID=<96 hexadecimal digits>, by which the other servers of a network know it, and AZ-STATE=changed or unchanged. A key that an earlier version made is printed under suite 3 and needs no new key. The secret halves stay in bridge.key and link.key (mode 0600) and are never printed. install runs this; you rarely do.", flags: &KEYGEN_FLAGS, positionals: 0, examples: &[] },
    Command { name: "print-unit", summary: "print the systemd unit of the service", usage: "print-unit [--root DIR] [--instance NAME] [--mode system|user]", details: "The unit install writes: its own user, no new privileges, a read-only disk except the state folder, the one capability to bind a low port. With --instance it is the unit of that instance: its own service, user, state folder and settings file. With --mode user it is the unit of a service of the user: the program and the settings in the home of the user (%h), no new privileges and a filter of the system calls.", flags: &PRINT_UNIT_FLAGS, positionals: 0, examples: &[] },
    Command {
        name: "acme-check",
        summary: "look at a server for cert --acme and only read (cert runs it)",
        usage: "acme-check [--config FILE] [--root DIR] --site HOST --key-file FILE --settings-file FILE",
        details: "Reads the account key and the settings that cert --acme sends, checks both, and prints AZ-ACME-THUMBPRINT (the thumbprint of the key, public), AZ-ACME-HTTPS (on or off), AZ-ACME-REDIRECT (the port of the redirect listener, or none) AZ-ACME-DIRECTORY (the host of the authority) and AZ-ACME-ORDER (whether these settings ask for a certificate that the site does not have: no, again or changed). Nothing is written and the authority is not asked.",
        flags: &ACME_CHECK_FLAGS,
        positionals: 0,
        examples: &[],
    },
    Command { name: "cert-check", summary: "check a certificate and key that arrive on the standard input", usage: "cert-check [--site HOST] [--limit NAME=VALUE]", details: "Reads PEM text (the chain and the key) from the standard input, checks that the pair would serve, and prints AZ-CERT-SHA256, AZ-CERT-NAMES, AZ-CERT-NOT-AFTER, AZ-CERT-DAYS and AZ-CERT-SELF (whether it is its own issuer). Nothing is written. cert runs it on the server before it puts the pair in place.", flags: &CHECK_FLAGS, positionals: 0, examples: &[] },
    Command { name: "probe", summary: "ask a server for a path and print the HTTP status", usage: "probe --port N [--host ADDRESS] [--path PATH] [--site HOST] [--seconds N] [--tls]", details: "Prints AZ-HTTP=<status>. With --tls it prints AZ-TLS=trusted, shown or none: whether the HTTPS listener shows a certificate for the site, and whether browsers trust it. Exit status 75 when nothing answers. install and update use it to check the service.", flags: &PROBE_FLAGS, positionals: 0, examples: &["azproxy probe --port 8080"] },
    Command { name: "help", summary: "this text, or the text of one command", usage: "help [COMMAND | limits]", details: "`azproxy help limits` prints every cap and how to change it.", flags: &[], positionals: 1, examples: &[] },
    Command { name: "version", summary: "print the version", usage: "version", details: "Prints `azproxy VERSION`.", flags: &[], positionals: 0, examples: &[] },
];

/// The command of a name.
#[must_use]
pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// What this version does at its edges, as the last block of `azproxy help all`.
pub static IN_THIS_VERSION: &str = "In this version:\n  an answer is the file, the br or gzip copy that the browser lists, or one range of the file\n  the servers renew a certificate over HTTP and over DNS (Cloudflare); one from --dns-hook is renewed when the command runs again\n  the certificate and the key of a site are files of mode 0600 in its folder of the state folder\n  a site has one manifest page of about 4,000 files at most\n  a proxy follows the newest file of its place (the rule follow latest)\n  a drive link works until its credentials end: connect again to renew it\n  the servers run Linux";

/// The seven verbs of the first screen, in the order it lists them. Every other verb is in `azproxy help all`.
pub static MAIN_VERBS: [&str; 7] = ["install", "deploy", "status", "remove", "template", "package", "preview"];

/// The width of the command column of the first screen.
pub const FIRST_RUN_WIDTH: usize = 62;

/// The first run, one command for each line of the first screen: the command and what it does.
pub static FIRST_RUN: [(&str, &str); 4] = [
    ("azproxy install USER@HOST", "put the program on the server over ssh and start it"),
    ("azproxy template init static my-site", "write the folder of a template to start the site from"),
    ("azproxy deploy my-site --site HOST --acme --accept-terms", "put the site on the server so that visitors see it, and ask Let's Encrypt for the certificate (the server renews it)"),
    ("azproxy status", "show for each server whether it answers and which version of each site it serves"),
];

/// A verb that another verb covers: the verb, and the sentence its help prints after the summary. Each sentence starts with the
/// command to type.
pub static INSTEAD: [(&str, &str); 13] = [
    ("follow", "azproxy deploy LINK --proxy NAME does the same: deploy takes a public link as it takes a folder or a .sdt file, and follow stays as another word for it"),
    ("network", "azproxy network shows every network with its servers, azproxy install puts a new server in one, azproxy network move SERVER NAME puts it in another one, azproxy status --network NAME shows their state, azproxy deploy --network NAME puts a site on all of them"),
    ("list", "azproxy status shows the same proxies with their state and the live version of each site"),
    ("update", "azproxy install, run again on a server that has the program, brings that server to the program of this computer; update does it for every server of the list"),
    ("site", "azproxy status --site HOST shows what each server has of one site"),
    ("accept", "azproxy deploy puts a file on the servers and runs this on each one over ssh"),
    ("trust", "azproxy install gives the server the public control key of this computer; this verb takes a key that came another way"),
    ("apply", "azproxy deploy, site preview, rollback and set sign records and send them over ssh, and the server applies them with this verb"),
    ("control-key", "azproxy install puts this key on the server; this verb prints it for a server that was set up by hand"),
    ("keygen", "azproxy install makes the key of the proxy on the server"),
    ("print-unit", "azproxy install writes this unit on the server and starts the service"),
    ("serve", "azproxy install starts it as a service; this verb is what the service runs"),
    ("acme-check", "azproxy cert --acme runs this check first and prints what it found"),
];

/// The head of both screens.
fn head() -> String {
    format!("azproxy {}: serves the newest verified .sdt file of a drive as static pages\n\n", env!("CARGO_PKG_VERSION"))
}

/// One verb on one line.
fn verb_line(command: &Command) -> String {
    format!("  {:<12} {}\n", command.name, command.summary)
}

/// The text of `azproxy help`, and of `azproxy` alone: the first run and the seven verbs.
#[must_use]
pub fn overview() -> String {
    let mut text = head();
    text.push_str("The first run, in this order:\n");
    for (command, does) in &FIRST_RUN {
        text.push_str(&format!("  {command:<FIRST_RUN_WIDTH$} {does}\n"));
    }
    text.push_str(&format!("\n{}", main_verbs()));
    text
}

/// The seven verbs, and where the others are.
#[must_use]
pub fn main_verbs() -> String {
    let mut text = "The seven verbs:\n".to_string();
    for name in MAIN_VERBS {
        if let Some(command) = find(name) {
            text.push_str(&verb_line(command));
        }
    }
    text.push_str("\nazproxy help all lists every verb. azproxy help VERB tells one verb. azproxy help limits tells the caps.\n");
    text
}

/// The text of `azproxy help all`: every verb, the other words, where the sites live and what this version does.
#[must_use]
pub fn all() -> String {
    let mut text = head();
    text.push_str("Usage: azproxy VERB [OPTIONS]\n\nEvery verb:\n");
    for command in &COMMANDS {
        text.push_str(&verb_line(command));
    }
    text.push_str("\nOther words: ls is list, rm is remove, upgrade is update, and --server and --node are --proxy.\n");
    text.push_str("\nKey exchange:\n  ssh to a server offers the post-quantum exchanges mlkem768x25519-sha256, then\n  sntrup761x25519-sha512. --allow-classical-kex, on any verb, adds the classical\n  exchanges of this ssh after them for a server that offers only those, and says\n  so in one line.\n");
    text.push_str("\nSites:\n  One proxy serves many sites, each by its host. A site has its own folder:\n  /var/lib/azproxy/sites/HOST/ (place, versions, certificate). The key of the\n  proxy, bridge.key, stays in /var/lib/azproxy/ for all sites.\n\n");
    text.push_str(IN_THIS_VERSION);
    text.push_str("\n\nazproxy help shows the first run. azproxy help VERB tells one verb. azproxy help limits tells the caps.\n");
    text
}

/// Other words for a command: the word, and the command it stands for. The other word works and says in one line which one to type.
pub static ALIASES: [(&str, &str); 3] = [("ls", "list"), ("rm", "remove"), ("upgrade", "update")];

/// The command another word stands for.
#[must_use]
pub fn alias_of(word: &str) -> Option<&'static Command> {
    ALIASES.iter().find(|(alias, _)| *alias == word).and_then(|(_, command)| find(command))
}

/// The text of `azproxy help COMMAND`.
#[must_use]
pub fn command_help(command: &Command) -> String {
    let mut text = format!("azproxy {}\n\n{}\n", command.usage, command.summary);
    if let Some((_, instead)) = INSTEAD.iter().find(|(name, _)| *name == command.name) {
        text.push_str(&format!("\nSee also: {instead}\n"));
    }
    text.push_str(&format!("\n{}\n", command.details));
    if !command.flags.is_empty() {
        text.push_str("\nOptions:\n");
        for flag in command.flags {
            let left = flag.value.map_or_else(|| format!("--{}", flag.name), |value| format!("--{} {value}", flag.name));
            text.push_str(&format!("  {left:<30} {}\n", flag.help));
        }
    }
    if !command.examples.is_empty() {
        text.push_str("\nExamples:\n");
        for example in command.examples {
            text.push_str(&format!("  {example}\n"));
        }
    }
    text
}

/// The text of `azproxy help limits`: every cap, its value now, its range, and how to change it.
#[must_use]
pub fn limits_help() -> String {
    format!("Caps. A number over its cap is refused with a sentence that names the setting, and the program goes on. Change one for a run with --limit NAME=VALUE (serve and sync).\n\n  name                         now   range               what it caps\n{}\nThe container caps take digits, or digits with k, m or g.\n\nThe service unit lets the proxy open {} files (LimitNOFILE), and each connection holds one: the default of {} connections at the same moment leaves room for the files of the sites. A connection over the cap gets a 503 that names the setting. One address may use every connection by default (per-address is {}, the most it can be), because offices and mobile carriers share one address; a lower value caps each address.\n", Limits::default().describe(), crate::limits::UNIT_OPEN_FILES, Limits::default().connections, Limits::default().per_address)
}

#[cfg(test)]
#[path = "help_test.rs"]
mod tests;
