# WIP for the landing of SDK-8 and E163, never landed: the CI sequence of autofix_check, the tests of azul_doc_tests, the srcgate, the storage-sdk tests and the three clippy steps.
set -u
step() { echo "=== STEP $1: exit $2"; }
echo "ref: $(git rev-parse --abbrev-ref HEAD) ($(git rev-parse HEAD))"
D=target/release/azul-doc
$D autofix > target/af1.log 2>&1; step "autofix" $?
$D autofix explain > target/af2.log 2>&1; step "autofix explain" $?
$D patch safe target/autofix/patches > target/af3.log 2>&1; step "patch safe" $?
$D patch target/autofix/patches > target/af4.log 2>&1; step "patch" $?
$D normalize > target/af5.log 2>&1; step "normalize" $?
git diff --quiet; step "no change of api.json after autofix (git diff --quiet)" $?
git diff --stat | tail -3
$D codegen all > target/codegen.log 2>&1; step "codegen all" $?
cargo test -r --locked -p azul-doc --bins --no-fail-fast > target/azul-doc-tests.log 2>&1; step "azul-doc tests (all, as CI)" $?
grep -E "^test result|FAILED|panicked|^error" target/azul-doc-tests.log | head -30 | cut -c1-250
cargo test --locked -p azul-srcgate --no-fail-fast > target/srcgate.log 2>&1; step "srcgate" $?
grep -E "^test result|FAILED|panicked|^error" target/srcgate.log | head -12 | cut -c1-250
cargo test --locked -p azul-storage-sdk > target/sdk-tests.log 2>&1; step "azul-storage-sdk tests (engine)" $?
grep -E "^test result|FAILED|panicked|^error" target/sdk-tests.log | head -12 | cut -c1-250
cargo test --locked -p azul-storage-sdk --no-default-features > target/sdk-tests-stub.log 2>&1; step "azul-storage-sdk tests (stub)" $?
grep -E "^test result|FAILED|panicked|^error" target/sdk-tests-stub.log | head -12 | cut -c1-250
F=azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/e2e-json,azul-layout/updater
cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings > target/clippy-default.log 2>&1; step clippy-default $?
tail -3 target/clippy-default.log | cut -c1-200
cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features $F -- -D warnings > target/clippy-features.log 2>&1; step clippy-features $?
tail -3 target/clippy-features.log | cut -c1-200
cargo clippy -p azul-core --all-targets --features tls-testing -- -D warnings > target/clippy-tls.log 2>&1; step clippy-core-tls-testing $?
tail -3 target/clippy-tls.log | cut -c1-200
cargo clippy --locked -p azul-storage-sdk --all-targets -- -D warnings > target/clippy-sdk.log 2>&1; step "clippy azul-storage-sdk" $?
tail -3 target/clippy-sdk.log | cut -c1-200
cargo check --locked -p azul-dll --features dist > target/dll-check.log 2>&1; step "cargo check azul-dll --features dist" $?
echo "=== end"
