# WIP for SDK-10, never landed: the cabi libazul of CI, the programs of every use case, the check in every language, then every test of azul-doc.
set -u
step() { echo "=== STEP $1: exit $2"; }
D=target/release/azul-doc
ls -R target/codegen | head -400 > target/codegen-tree.txt
cargo build --locked -p azul-dll --features build-dll > target/dll-cabi.log 2>&1; step "cargo build azul-dll build-dll" $?
tail -3 target/dll-cabi.log | cut -c1-200
sudo fallocate -l 12G /mnt/azul-swap && sudo chmod 600 /mnt/azul-swap && sudo mkswap /mnt/azul-swap && sudo swapon /mnt/azul-swap
cargo build --locked --profile pyext -p azul-dll --lib --features=python-extension --target-dir target/pyext > target/pyext-build.log 2>&1; step "cargo build pyext" $?
tail -3 target/pyext-build.log | cut -c1-200
mkdir -p sdk-pyext && cp target/pyext/pyext/libazul.so sdk-pyext/azul.so
$D sdk-snippets sdk-snippets > target/sdk-snippets-write.log 2>&1; step "azul-doc sdk-snippets" $?
tail -2 target/sdk-snippets-write.log | cut -c1-200
bash scripts/check_sdk_snippets.sh sdk-snippets target/codegen --work sdk-snippets-work --lib target/debug --pyext sdk-pyext --require python,node,ruby,lua,csharp,java,go,pascal,ocaml,kotlin,scala,haskell,c,cpp,fortran,d > target/sdk-snippets.log 2>&1; step "check_sdk_snippets" $?
grep -E "^\[sdk-snippets\]" target/sdk-snippets.log | cut -c1-400
PYTHONPATH=sdk-pyext python3 - > target/py-probe.txt 2>&1 <<'PY'
from azul import *
for n in ["StorageDrive","StorageDriveReply","StorageDriveRequest","StorageDrivePut","StorageObjectInfo","StorageListPage","SyncError","SyncErrorKind","StorageSpace","StorageDriveCallback","U8Vec","StorageBytes","SyncClient","SyncFolder"]:
    c = globals().get(n)
    print(n, [x for x in dir(c) if not x.startswith("__")] if c else None)
PY
JNA=$(ls sdk-snippets-work/jna-*.jar 2>/dev/null | head -1)
javap -cp sdk-snippets-work/java-classes:$JNA com.azul.StorageDrive com.azul.StorageDriveReply com.azul.StorageDriveRequest com.azul.StorageDriveCallbackType com.azul.StorageDriveCallback com.azul.StorageDrivePut com.azul.StorageObjectInfo com.azul.SyncError com.azul.StorageBytes > target/java-probe.txt 2>&1
bash scripts/_sdk10_probe.sh
cargo test -r --locked -p azul-doc --bins -- docgen::sync_sdk docgen::storage_pages > target/azul-doc-tests.log 2>&1; step "azul-doc tests (sync_sdk, storage_pages)" $?
SYNC_SDK_WRITE_EXAMPLES=1 cargo test -r --locked -p azul-doc --bins -- the_files_of_the_other_languages_are_what_the_printers_print > target/examples-write.log 2>&1; step "write the example files" $?
grep -E "^test result|FAILED|^error" target/azul-doc-tests.log | head -60 | cut -c1-250
grep -E "^(\S+/\S+: |.*programs$)|comments in examples|lines wider|nested too deep|line budget|setup noise|error handling that|wrapper noise|blanks" target/azul-doc-tests.log | head -250 | cut -c1-220
echo "=== end"
