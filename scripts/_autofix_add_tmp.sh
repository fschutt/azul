set -e
cargo build --locked -r -p azul-doc 2>&1 | tail -3
D=target/release/azul-doc
$D autofix add \
  SyncClient.open_space SyncClient.create_space SyncClient.list_spaces SyncClient.invite SyncClient.info SyncClient.lockdown SyncClient.lockdown_cancel \
  StorageDrive.scoped StorageDrive.with_retries StorageDrive.space \
  StorageSpace.name StorageSpace.put_file StorageSpace.put_file_with StorageSpace.put StorageSpace.get StorageSpace.get_file StorageSpace.read_range StorageSpace.head StorageSpace.list StorageSpace.list_page StorageSpace.delete StorageSpace.delete_folder StorageSpace.copy StorageSpace.rename StorageSpace.create_folder StorageSpace.versions StorageSpace.restore_version StorageSpace.restore_as_of StorageSpace.create_link StorageSpace.links StorageSpace.revoke_link StorageSpace.open_log StorageSpace.grant StorageSpace.revoke StorageSpace.add_sync_folder StorageSpace.add_sync_folder_with StorageSpace.estimate \
  SyncFolder.status SyncFolder.sync_now SyncFolder.sync_now_with SyncFolder.estimate SyncFolder.start SyncFolder.stop SyncFolder.pause SyncFolder.resume SyncFolder.cancel SyncFolder.problems SyncFolder.conflicts SyncFolder.files SyncFolder.resolve SyncFolder.answer_mass_delete SyncFolder.answer_burst SyncFolder.pin SyncFolder.free_up SyncFolder.fetch SyncFolder.verify \
  StorageCancel.create StorageCancel.cancel StorageCancel.is_cancelled \
  StorageLog.append 2>&1 | tail -60
$D autofix add SyncClient.connect --fn azul_dll::unified::storage::connect 2>&1 | tail -5
$D autofix add SyncClient.join --fn azul_dll::unified::storage::join 2>&1 | tail -5
$D autofix add StorageDrive.local --fn azul_dll::unified::storage::local 2>&1 | tail -5
$D autofix add StorageDrive.s3 --fn azul_dll::unified::storage::s3 2>&1 | tail -5
ls target/autofix/patches | head -50
$D autofix apply target/autofix/patches 2>&1 | tail -30
git diff --stat -- api.json
