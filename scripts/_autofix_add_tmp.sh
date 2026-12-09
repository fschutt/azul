set -e
cargo build --locked -r -p azul-doc 2>&1 | tail -3
D=target/release/azul-doc
$D autofix add \
  SyncClient.open_space SyncClient.create_space SyncClient.list_spaces SyncClient.invite SyncClient.info SyncClient.lockdown SyncClient.lockdown_cancel \
  StorageDrive.scoped StorageDrive.with_retries StorageDrive.space \
  StorageSpace.name StorageSpace.put_file StorageSpace.put_file_with StorageSpace.put StorageSpace.get StorageSpace.get_file StorageSpace.read_range StorageSpace.head StorageSpace.list StorageSpace.list_page StorageSpace.delete StorageSpace.delete_folder StorageSpace.copy StorageSpace.rename StorageSpace.create_folder StorageSpace.versions StorageSpace.restore_version StorageSpace.restore_as_of StorageSpace.create_link StorageSpace.links StorageSpace.revoke_link StorageSpace.open_log StorageSpace.grant StorageSpace.revoke StorageSpace.add_sync_folder StorageSpace.add_sync_folder_with StorageSpace.estimate \
  SyncFolder.status SyncFolder.sync_now SyncFolder.sync_now_with SyncFolder.estimate SyncFolder.start SyncFolder.stop SyncFolder.pause SyncFolder.resume SyncFolder.cancel SyncFolder.problems SyncFolder.conflicts SyncFolder.files SyncFolder.resolve SyncFolder.answer_mass_delete SyncFolder.answer_burst SyncFolder.pin SyncFolder.free_up SyncFolder.fetch SyncFolder.verify \
  StorageCancel.create StorageCancel.cancel StorageCancel.is_cancelled \
  StorageLog.append \
  StorageSyncEventResult.downcast StorageDriveCallback.create 2>&1 | tail -30
$D autofix apply target/autofix/patches 2>&1 | tail -8
# The free functions of the DLL need their class in api.json first.
mv target/autofix/patches target/autofix/patches-round1
$D autofix add SyncClient.connect --fn azul_dll::unified::storage::connect 2>&1 | tail -3
$D autofix add SyncClient.join --fn azul_dll::unified::storage::join 2>&1 | tail -3
$D autofix add StorageDrive.local --fn azul_dll::unified::storage::local 2>&1 | tail -3
$D autofix add StorageDrive.s3 --fn azul_dll::unified::storage::s3 2>&1 | tail -3
$D autofix add StorageDrive.custom --fn azul_dll::unified::storage::custom 2>&1 | tail -3
$D autofix add SyncFolder.set_on_event --fn azul_dll::unified::storage::set_on_event 2>&1 | tail -3
$D autofix apply target/autofix/patches 2>&1 | tail -8
git diff --stat -- api.json
# What CI does, until nothing changes.
for round in 1 2 3; do
  echo "=== round $round"
  mv target/autofix/patches target/autofix/patches-before-round-$round 2>/dev/null || true
  $D autofix > target/autofix-round-$round.log 2>&1 || true
  echo '--- head of the round log'; head -30 target/autofix-round-$round.log | cut -c1-300
  echo '--- error lines'; grep -n -i 'error\|panicked\|failed' target/autofix-round-$round.log | head -20 | cut -c1-300
  tail -5 target/autofix-round-$round.log
  $D autofix explain 2>&1 | tail -60
  $D patch safe target/autofix/patches 2>&1 | tail -5
  $D patch target/autofix/patches 2>&1 | tail -5
  $D normalize 2>&1 | tail -5
  git diff --stat -- api.json
done
