program example
  use azlinfs
  implicit none

  type(AzResultSyncClientSyncError), target :: client_r
  type(AzSyncClient) :: client
  type(AzResultStorageSpaceSyncError), target :: space_r
  type(AzStorageSpace) :: space
  type(AzResultSyncFolderSyncError), target :: folder_r
  type(AzSyncFolder) :: folder
  type(AzSyncStatus) :: status
  type(AzResultStorageSyncReportSyncError), target :: report_r
  type(AzStorageSyncReport) :: report
  type(AzResultSyncFolderSyncError), target :: phone_r
  type(AzSyncFolder) :: phone
  type(AzResultStorageSyncReportSyncError), target :: phone_report_r
  type(AzStorageSyncReport) :: phone_report

  client_r = sync_client_connect('storage.azlin.io', 'demo-0000-0000')
  if (.not. azul_try_get_ok(client_r, client)) error stop 'connect failed'
  space_r = sync_client_open_space(client, 'notes')
  if (.not. azul_try_get_ok(space_r, space)) error stop 'open_space failed'
  folder_r = storage_space_add_sync_folder(space, '/home/user/Notes', 'notes', SyncMode_TwoWay)
  if (.not. azul_try_get_ok(folder_r, folder)) error stop 'add_sync_folder failed'
  status = sync_folder_status(folder)
  print '(A,I0,A,I0)', &
    'waiting: ', &
    status%pending, &
    ', conflicts: ', &
    status%conflicts
  report_r = sync_folder_sync_now(folder)
  if (.not. azul_try_get_ok(report_r, report)) error stop 'sync_now failed'
  print '(A,I0,A)', &
    'sent ', &
    report%files_up, &
    ' files'
  phone_r = storage_space_add_sync_folder(space, '/home/user/Phone', 'notes', SyncMode_TwoWay)
  if (.not. azul_try_get_ok(phone_r, phone)) error stop 'add_sync_folder failed'
  phone_report_r = sync_folder_sync_now(phone)
  if (.not. azul_try_get_ok(phone_report_r, phone_report)) error stop 'sync_now failed'
  print '(A,I0,A,I0,A)', &
    'received ', &
    phone_report%files_down, &
    ' files, ', &
    phone_report%bytes_down, &
    ' bytes'
end program example
