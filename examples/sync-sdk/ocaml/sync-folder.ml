let ( let* ) = Result.bind

let run () =
  let* client = Azul.SyncClient.connect "storage.azlin.io" "demo-0000-0000" in
  let* space = Azul.SyncClient.open_space client "notes" in
  let* folder =
    Azul.StorageSpace.add_sync_folder space "/home/user/Notes" "notes" Azul.SyncMode.TwoWay
  in
  let status = Azul.SyncFolder.status folder in
  Printf.printf "waiting: %d, conflicts: %d\n"
    (Unsigned.UInt64.to_int (Azul.SyncStatus.get_pending status))
    (Unsigned.UInt64.to_int (Azul.SyncStatus.get_conflicts status));
  let* report = Azul.SyncFolder.sync_now folder in
  Printf.printf "sent %d files\n"
    (Unsigned.UInt64.to_int (Azul.StorageSyncReport.get_files_up report));
  let* phone =
    Azul.StorageSpace.add_sync_folder space "/home/user/Phone" "notes" Azul.SyncMode.TwoWay
  in
  let* phone_report = Azul.SyncFolder.sync_now phone in
  Printf.printf "received %d files, %d bytes\n"
    (Unsigned.UInt64.to_int (Azul.StorageSyncReport.get_files_down phone_report))
    (Unsigned.UInt64.to_int (Azul.StorageSyncReport.get_bytes_down phone_report));
  Ok ()

let () =
  match run () with
  | Ok () -> ()
  | Error err -> prerr_endline ("sync error: " ^ Azul.SyncError.get_message err)
