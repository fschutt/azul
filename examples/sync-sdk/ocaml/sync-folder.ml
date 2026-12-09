let ( let* ) = Result.bind

let run () =
  let* client = Azlinfs.SyncClient.connect "storage.azlin.io" "demo-0000-0000" in
  let* space = Azlinfs.SyncClient.open_space client "notes" in
  let* folder = Azlinfs.StorageSpace.add_sync_folder space "/home/user/Notes" "notes" Azlinfs.SyncMode.TwoWay in
  let status = Azlinfs.SyncFolder.status folder in
  Printf.printf "waiting: %d, conflicts: %d\n" (Azlinfs.SyncStatus.get_pending status) (Azlinfs.SyncStatus.get_conflicts status);
  let* report = Azlinfs.SyncFolder.sync_now folder in
  Printf.printf "sent %d files\n" (Azlinfs.StorageSyncReport.get_files_up report);
  let* phone = Azlinfs.StorageSpace.add_sync_folder space "/home/user/Phone" "notes" Azlinfs.SyncMode.TwoWay in
  let* phone_report = Azlinfs.SyncFolder.sync_now phone in
  Printf.printf "received %d files, %d bytes\n" (Azlinfs.StorageSyncReport.get_files_down phone_report) (Azlinfs.StorageSyncReport.get_bytes_down phone_report);
  Ok ()

let () =
  match run () with
  | Ok () -> ()
  | Error err ->
    prerr_endline ("sync error: " ^ Azlinfs.SyncError.get_message err)
