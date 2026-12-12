open Azlin_sync

let () =
  let client =
    SyncClient.connect "storage.azlin.io"
      "demo-0000-0000"
    |> Result.get_ok
  in
  let space =
    SyncClient.open_space client "notes"
    |> Result.get_ok
  in
  let folder =
    StorageSpace.add_sync_folder space
      "/home/user/Notes" "notes" SyncMode.TwoWay
    |> Result.get_ok
  in
  let status = SyncFolder.status folder in
  Printf.printf "waiting: %d, conflicts: %d\n"
    (Unsigned.UInt64.to_int
      (SyncStatus.get_pending status))
    (Unsigned.UInt64.to_int
      (SyncStatus.get_conflicts status));
  let report =
    SyncFolder.sync_now folder |> Result.get_ok
  in
  Printf.printf "sent %d files\n"
    (Unsigned.UInt64.to_int
      (StorageSyncReport.get_files_up report));
  let phone =
    StorageSpace.add_sync_folder space
      "/home/user/Phone" "notes" SyncMode.TwoWay
    |> Result.get_ok
  in
  let phone_report =
    SyncFolder.sync_now phone |> Result.get_ok
  in
  Printf.printf "received %d files, %d bytes\n"
    (Unsigned.UInt64.to_int
      (StorageSyncReport.get_files_down phone_report))
    (Unsigned.UInt64.to_int
      (StorageSyncReport.get_bytes_down phone_report))
