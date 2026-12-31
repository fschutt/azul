//! AzCtl's DOM ids, each carrying the app's `__azctl_` prefix (the apps' prefix ruling, like the
//! widgets' `__azul_`): no clash with a widget's or another app's names. The E2E script
//! (`apps/azctl/e2e/azctl_gui_e2e.py`) addresses the window through them.

/// The prefix of every id.
pub const PREFIX: &str = "__azctl_";

/// `__azctl_<stem>`.
#[must_use]
pub fn id(stem: &str) -> String {
    format!("{PREFIX}{stem}")
}

/// A sidebar row: `__azctl_nav-<page name>`.
#[must_use]
pub fn nav(page: &str) -> String {
    id(&format!("nav-{page}"))
}

// ---- the window's parts ----
pub const SIDEBAR: &str = "sidebar";
/// The environment switch in the sidebar's head.
pub const ENV_SIDEBAR: &str = "env-sidebar";
pub const PAGE: &str = "page";
pub const PAGE_TITLE: &str = "page-title";
pub const FETCHED: &str = "fetched";
pub const REFRESH: &str = "refresh";
pub const ERROR: &str = "error";
/// An error banner's Details toggle, its button (Start, Open Setup), and azctl's message under
/// Details (each id stem followed by the banner's key).
pub const ERROR_DETAILS: &str = "error-details";
pub const ERROR_FIX: &str = "error-fix";
pub const ERROR_TEXT: &str = "error-text";
/// The Overview's environment card when it has no data yet.
pub const OVERVIEW_ENV: &str = "overview-env";
pub const FINDINGS: &str = "findings";
pub const OUTCOME: &str = "outcome";
pub const OUTCOME_DISMISS: &str = "outcome-dismiss";
pub const PROGRESS: &str = "progress";
pub const CANCEL: &str = "cancel";
pub const EMPTY: &str = "empty";

// ---- Prices ----
pub const PRICES_TAB: &str = "prices-tab";
pub const PRICES_LADDER: &str = "prices-ladder";
pub const PRICES_CAPACITY: &str = "prices-capacity";
pub const PRICES_DRAFTS: &str = "prices-drafts";
pub const PRICES_PLAN: &str = "prices-plan";
pub const PRICES_SEED: &str = "prices-seed";
pub const PRICES_FROM: &str = "prices-from";
pub const PRICES_APPLY: &str = "prices-apply";
pub const PRICES_FLOOR_FILL: &str = "prices-floor-fill";
pub const PRICES_FLOOR_MARGIN: &str = "prices-floor-margin";
pub const PRICES_COST: &str = "prices-cost";
pub const PRICES_UNDERCUT: &str = "prices-undercut";
pub const PRICES_ENDINGS: &str = "prices-endings";
pub const PRICES_CUSTOMERS: &str = "prices-customers";
pub const PRICES_YEARLY: &str = "prices-yearly";
pub const PRICES_FILL: &str = "prices-fill";
pub const PRICES_MIX: &str = "prices-mix";
pub const PRICES_COMPUTE: &str = "prices-compute";
pub const PRICES_DRAFT_NAME: &str = "prices-draft-name";
pub const PRICES_SAVE: &str = "prices-save";
pub const PRICES_RESULT: &str = "prices-result";
pub const PRICES_CHARTS: &str = "prices-charts";
pub const PRICES_WORST: &str = "prices-worst";
pub const PRICES_SCENARIO: &str = "prices-scenario";
pub const PRICES_CHANGES: &str = "prices-changes";
pub const PRICES_CHANGE_FROM: &str = "prices-change-from";
pub const PRICES_CHANGE_TO: &str = "prices-change-to";
pub const PRICES_CHANGE_EFFECTIVE: &str = "prices-change-effective";
pub const PRICES_SCHEDULE: &str = "prices-schedule";

// ---- Finance ----
pub const FINANCE_TAB: &str = "finance-tab";
pub const FIN_YEAR: &str = "fin-year";
pub const FIN_DEADLINES: &str = "fin-deadlines";
pub const FIN_COUNTRIES: &str = "fin-countries";
pub const FIN_THRESHOLDS: &str = "fin-thresholds";
pub const FIN_FOREIGN: &str = "fin-foreign";
pub const FIN_MONTH: &str = "fin-month";
pub const FIN_QUARTER: &str = "fin-quarter";
pub const FIN_REFERENCE: &str = "fin-reference";
pub const FIN_APPLY: &str = "fin-apply";
pub const FIN_USTVA: &str = "fin-ustva";
pub const FIN_OSS: &str = "fin-oss";
pub const FIN_CSV: &str = "fin-csv";
pub const FIN_DATEV: &str = "fin-datev";
pub const FIN_FILED_USTVA: &str = "fin-filed-ustva";
pub const FIN_FILED_OSS: &str = "fin-filed-oss";
pub const FIN_POST: &str = "fin-post";
pub const FIN_EVIDENCE: &str = "fin-evidence";
pub const FIN_JOURNAL: &str = "fin-journal";
pub const FIN_PROJECT: &str = "fin-project";
pub const FIN_MOR: &str = "fin-mor";
pub const FIN_COSTS: &str = "fin-costs";
pub const FIN_MODEL: &str = "fin-model";
pub const FIN_CALC: &str = "fin-calc";
pub const FIN_MONTH_COSTS: &str = "fin-month-costs";
pub const FIN_ASSETS: &str = "fin-assets";
pub const FIN_BOOKS_YEAR: &str = "fin-books-year";
pub const FIN_BOOKS_SHOW: &str = "fin-books-show";
pub const FIN_EXPORT: &str = "fin-export";
pub const FIN_EBILANZ: &str = "fin-ebilanz";
pub const FIN_DEPOSIT: &str = "fin-deposit";
pub const FIN_CLOSE: &str = "fin-close";
pub const FIN_FILES: &str = "fin-files";
pub const FIN_YEAREND: &str = "fin-yearend";
pub const FIN_LEDGER: &str = "fin-ledger";
pub const FIN_ANNUAL: &str = "fin-annual";
pub const FIN_USTVA_XML: &str = "fin-ustva-xml";
pub const FIN_ZM: &str = "fin-zm";
pub const FIN_ABROAD: &str = "fin-abroad";
pub const FIN_CODE: &str = "fin-code";
pub const FIN_CODE_SHOW: &str = "fin-code-show";
pub const CALC_CUSTOMERS: &str = "calc-customers";
pub const CALC_CASH: &str = "calc-cash";
pub const CALC_PAID: &str = "calc-paid";
pub const PROJ_MONTHS: &str = "proj-months";
pub const PROJ_NEW: &str = "proj-new";
pub const PROJ_GROWTH: &str = "proj-growth";
pub const PROJ_CHURN: &str = "proj-churn";
pub const PROJ_YEARLY: &str = "proj-yearly";
pub const PROJ_FILL: &str = "proj-fill";

// ---- the confirm (azul's MessageBox; its buttons are addressed by their labels) ----
pub const CONFIRM: &str = "confirm";

// ---- the question before a running change is stopped, and before the window is closed ----
pub const STOP: &str = "stop";
pub const QUIT: &str = "quit";

// ---- the recovery key's step after `secrets init` ----
pub const RECOVERY: &str = "recovery";
pub const RECOVERY_KEY: &str = "recovery-key";
pub const RECOVERY_COPY: &str = "recovery-copy";
pub const RECOVERY_COPIED: &str = "recovery-copied";
pub const RECOVERY_SAVE: &str = "recovery-save";
pub const RECOVERY_STORED: &str = "recovery-stored";
pub const RECOVERY_CLOSE: &str = "recovery-close";

// ---- Overview ----
pub const BLOCKS: &str = "blocks";
pub const OPEN_PAGES: &str = "open-pages";

// ---- Capacity & orders ----
pub const CAPACITY: &str = "capacity";
pub const SUGGESTIONS: &str = "suggestions";
pub const ORDER_TYPE: &str = "order-type";
pub const ORDER_COUNT: &str = "order-count";
pub const ORDER_LOCATIONS: &str = "order-locations";
pub const ORDER_UPLINK: &str = "order-uplink";
pub const ORDER_PLAN: &str = "order-plan";
pub const PROV_SERVER: &str = "prov-server";
pub const PROV_BLOCK: &str = "prov-block";
pub const PROV_SLOT: &str = "prov-slot";
pub const PROV_CLOUD: &str = "prov-cloud";
pub const PROV_LOCATION: &str = "prov-location";
pub const PROV_IP: &str = "prov-ip";
pub const PROV_BOOT_DISK: &str = "prov-boot-disk";
pub const PROV_DATA_DISKS: &str = "prov-data-disks";
pub const PROV_META_DISK: &str = "prov-meta-disk";
pub const PROV_HOST_KEY: &str = "prov-host-key";
pub const PROV_PLAN: &str = "prov-plan";
pub const OVF_ENDPOINT: &str = "ovf-endpoint";
pub const OVF_BUCKET: &str = "ovf-bucket";
pub const OVF_NAME: &str = "ovf-name";
pub const OVF_LAYOUT: &str = "ovf-layout";
pub const OVF_PLAN: &str = "ovf-plan";
pub const PROVIDERS: &str = "providers";

// ---- Logs ----
pub const LOGS_TABLE: &str = "logs-table";
pub const LOGS_SINCE: &str = "logs-since";
pub const LOGS_LEVEL: &str = "logs-level";
pub const LOGS_NODE: &str = "logs-node";
pub const FOLLOW: &str = "follow";
pub const TRACE_ID: &str = "trace-id";
pub const TRACE_RUN: &str = "trace-run";
pub const TRACE: &str = "trace";
pub const RING: &str = "ring";

// ---- Disks ----
pub const DISKS_TABLE: &str = "disks-table";
pub const DISK_STATUS: &str = "disk-status";
pub const DISK_EVACUATE: &str = "disk-evacuate";
pub const DISK_REBALANCE: &str = "disk-rebalance";
pub const NODE_DISKS: &str = "node-disks";

// ---- Network, Self-test ----
pub const NET_RUN: &str = "net-run";
pub const NET_PING: &str = "net-ping";
pub const NET: &str = "net";
pub const SPEED_RUN: &str = "speed-run";
pub const SPEED_SIZE: &str = "speed-size";
pub const SPEED_COUNT: &str = "speed-count";
pub const SPEED_NODES: &str = "speed-nodes";
pub const SPEED: &str = "speed";
pub const SELFTEST_RUN: &str = "selftest-run";
pub const SELFTEST_SIZE: &str = "selftest-size";
pub const SELFTEST_NODES: &str = "selftest-nodes";
pub const SELFTEST: &str = "selftest";

// ---- Keys & secrets ----
pub const SECRETS: &str = "secrets";
pub const ROTATE_MASTER: &str = "rotate-master";
pub const GENERATIONS: &str = "generations";
pub const NODE_TRUST: &str = "node-trust";
pub const ADMIN_TOKENS: &str = "admin-tokens";
/// A node's Rotate button: `admin-rotate-<node>`.
pub const ADMIN_ROTATE: &str = "admin-rotate";
pub const ADMIN_ROTATE_ALL: &str = "admin-rotate-all";
/// A block's Re-key button: `block-rekey-<block>`.
pub const BLOCK_REKEY: &str = "block-rekey";
/// A node's New database token button: `token-give-<node>`.
pub const TOKEN_GIVE: &str = "token-give";
pub const ANCHOR_ALL: &str = "anchor-all";
pub const ISSUER_YEAR: &str = "issuer-year";
pub const ISSUER_PLAN: &str = "issuer-plan";
pub const REPO_FILES: &str = "repo-files";

// ---- Customers ----
pub const CUSTOMERS_TAB: &str = "customers-tab";
pub const REPORTS_ALL: &str = "reports-all";
pub const REPORTS: &str = "reports";
pub const REPORT: &str = "report";
pub const DECISION: &str = "decision";
pub const DECIDE_BLOCK: &str = "decide-block";
pub const DECIDE_PLAN: &str = "decide-plan";
pub const ADD_URL: &str = "add-url";
pub const ADD_REASON: &str = "add-reason";
pub const ADD_CATEGORY: &str = "add-category";
pub const ADD_EMAIL: &str = "add-email";
pub const ADD_SUBMIT: &str = "add-submit";
pub const INCIDENTS: &str = "incidents";
pub const DRIVE_ID: &str = "drive-id";
pub const DRIVE_SHOW: &str = "drive-show";
pub const DRIVE: &str = "drive";
pub const REVOKE_MEMBER: &str = "revoke-member";
pub const REVOKE_PLAN: &str = "revoke-plan";
pub const LINKS: &str = "links";
pub const PAYMENTS_ALL: &str = "payments-all";
pub const PAYMENTS: &str = "payments";
pub const PAYMENT: &str = "payment";
pub const PAYMENT_NOTE: &str = "payment-note";
pub const ACCEPT_PLAN: &str = "accept-plan";
pub const STOP_MANDATE_PLAN: &str = "stop-mandate-plan";
// ---- Customers, cash by post (CONTRACT cash v1) ----
pub const CASH_CODE: &str = "cash-code";
pub const CASH_CHECK: &str = "cash-check";
pub const CASH: &str = "cash";
pub const CASH_RECEIVED: &str = "cash-received";
pub const CASH_SHORT: &str = "cash-short";
pub const CASH_ACTIVATE: &str = "cash-activate-plan";
pub const CASH_REASON: &str = "cash-reason";
pub const CASH_REJECT: &str = "cash-reject-plan";
// ---- Customers, a drive's ban (CONTRACT ban v1) ----
pub const BAN_REASON: &str = "ban-reason";
pub const BAN_GRACE: &str = "ban-grace";
pub const BAN_PLAN: &str = "ban-plan";
pub const UNBAN_PLAN: &str = "unban-plan";
pub const DELETE_SHARE: &str = "delete-share";
pub const DELETE_KEYS: &str = "delete-keys";
pub const DELETE_REASON: &str = "delete-reason";
pub const DELETE_PLAN: &str = "delete-plan";
pub const AUTHORITY_ALL: &str = "authority-all";
pub const AUTHORITY: &str = "authority";
pub const AUTHORITY_REQUEST: &str = "authority-request";
pub const RESPOND_DECISION: &str = "respond-decision";
pub const RESPOND_PROVIDED: &str = "respond-provided";
pub const RESPOND_NOTES: &str = "respond-notes";
pub const RESPOND_PLAN: &str = "respond-plan";
pub const AUTH_AUTHORITY: &str = "auth-authority";
pub const AUTH_LEGAL_BASIS: &str = "auth-legal-basis";
pub const AUTH_SCOPE: &str = "auth-scope";
pub const AUTH_DEADLINE: &str = "auth-deadline";
pub const AUTH_NOTES: &str = "auth-notes";
pub const AUTH_GAG: &str = "auth-gag";
pub const AUTH_SUBMIT: &str = "auth-submit";

// ---- Releases ----
pub const ROLLOUT: &str = "rollout";
pub const RELEASE_VERSION: &str = "release-version";
pub const RELEASE_BLOCK: &str = "release-block";
pub const ROLLOUT_PLAN: &str = "rollout-plan";
pub const HALT_REASON: &str = "halt-reason";
pub const HALT_PLAN: &str = "halt-plan";
pub const RESUME_PLAN: &str = "resume-plan";
pub const ROLLBACK_VERSION: &str = "rollback-version";
pub const ROLLBACK_PLAN: &str = "rollback-plan";

// ---- the local environment: the status light in the sidebar ----
pub const LOCAL_LIGHT: &str = "local-light";
pub const LOCAL_START: &str = "local-start";
pub const LOCAL_STOP: &str = "local-stop";
/// The light's Restart (a half-running environment).
pub const LOCAL_RESTART: &str = "local-restart";

// ---- the Local environment page ----
pub const LOCAL: &str = "local";
pub const LOCAL_MODE: &str = "local-mode";
pub const LOCAL_NODES: &str = "local-nodes";
pub const LOCAL_LAYOUT: &str = "local-layout";
/// The Start's choices (each its own button, `local-preset-<name>`).
pub const LOCAL_PRESETS: &str = "local-presets";
/// The storage view: the moves, each node's disks, Add disk / Add node / Evacuate.
pub const LOCAL_STORAGE: &str = "local-storage";
/// The moves' line and progress.
pub const LOCAL_MOVES: &str = "local-moves";
pub const LOCAL_ADD_NODE: &str = "local-add-node";
pub const LOCAL_DISK_SIZE: &str = "local-disk-size";
pub const LOCAL_PROCESSES: &str = "local-processes";
pub const LOCAL_LOGS: &str = "local-logs";
pub const LOCAL_KEYS: &str = "local-keys";
pub const LOCAL_ENDPOINTS: &str = "local-endpoints";
pub const LOCAL_DRIVES: &str = "local-drives";
pub const LOCAL_REVEAL: &str = "local-reveal";
pub const LOCAL_APPS: &str = "local-apps";
pub const LOCAL_PAGE_EVERYWHERE: &str = "local-page-everywhere";
pub const LOCAL_PAGE_DEFAULT: &str = "local-page-default";
pub const DRIVE_TIER: &str = "drive-tier";
pub const DRIVE_NAME: &str = "drive-name";
pub const DRIVE_CREATE: &str = "drive-create";
/// `drive-delete-<id>`.
pub const DRIVE_DELETE: &str = "drive-delete";
/// `copy-<what>`.
pub const COPY: &str = "copy";
pub const OPEN_AZDRIVE: &str = "open-azdrive";

// ---- Settings ----
pub const ENV: &str = "env";
pub const CONFIG: &str = "config";
pub const DEV_STATUS: &str = "dev-status";
/// The Help page's document.
pub const HELP: &str = "help";
/// The Language choice on the Settings page.
pub const LANGUAGE: &str = "language";
pub const KIT_SETTINGS: &str = "kit-settings";

// ---- the coverage views (iso/docs/REVIEW-AZCTL-2026-10.md "Coverage") ----
pub const PLACEMENT: &str = "placement";
pub const PLACEMENT_WARNING: &str = "placement-warning";
pub const AUDIT: &str = "audit";
pub const NODE_LOG: &str = "node-log";
pub const NODE_BOOTS: &str = "node-boots";
pub const NODE_LOG_FOLLOW: &str = "node-log-follow";
pub const NODE_LOG_SHOW: &str = "node-log-show";
pub const VOUCHERS: &str = "vouchers";
pub const BANS: &str = "bans";
pub const CASH_LIST: &str = "cash-list";
pub const DRIVE_CLAIMS: &str = "drive-claims";
pub const CERTS: &str = "certs";
pub const CERT_SCHEDULE: &str = "cert-schedule";
pub const NODE_TOKENS: &str = "node-tokens";
pub const FAILOVER: &str = "failover";
pub const FAILOVER_ENABLE: &str = "failover-enable";
pub const FAILOVER_DISABLE: &str = "failover-disable";
pub const KNOBS: &str = "knobs";
pub const BUCKETS: &str = "buckets";
/// Capacity / Buckets: Repair of an object from the off-site copy.
pub const OFFSITE_REPAIR: &str = "offsite-repair";
pub const COLD: &str = "cold";
pub const POOL: &str = "pool";
pub const HALFWAY: &str = "halfway";
pub const DISKS_FILTER: &str = "disks-filter";
pub const DISKS_VIEW: &str = "disks-view";
pub const DISK_BOXES: &str = "disk-boxes";
pub const SECRETS_REPO: &str = "secrets-repo";
pub const SECRETS_REPO_USE: &str = "secrets-repo-use";
pub const SECRETS_REPO_INIT: &str = "secrets-repo-init";
pub const SECRETS_REPO_GO: &str = "secrets-repo-go";
pub const LOCATE: &str = "locate";
pub const LOCATE_BUCKET: &str = "locate-bucket";
pub const LOCATE_KEY: &str = "locate-key";
pub const LOCATE_CHUNK: &str = "locate-chunk";
pub const LOCATE_RUN: &str = "locate-run";
pub const LOCATE_CHUNK_RUN: &str = "locate-chunk-run";
pub const IMAGES: &str = "images";
pub const IMAGE_RUN: &str = "image-run";
pub const IMAGE_DIR: &str = "image-dir";
pub const IMAGE_IMPORT: &str = "image-import";
pub const IMAGE_REPRODUCE: &str = "image-reproduce";
pub const IMAGE_SIGN: &str = "image-sign";
pub const IMAGE_UPLOAD: &str = "image-upload";
pub const IMAGE_APPROVAL: &str = "image-approval";
pub const IMAGE_PASSPHRASE: &str = "image-passphrase";
pub const IMAGE_GC: &str = "image-gc";
