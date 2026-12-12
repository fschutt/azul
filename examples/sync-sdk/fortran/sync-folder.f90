program example
  use azlin_sync
  implicit none

  type(AzResultSyncClientSyncError), target :: client_r
  type(sync_client_t) :: client
  type(AzResultStorageSpaceSyncError), target :: space_r
  type(storage_space_t) :: space
  type(AzResultSyncFolderSyncError), target :: folder_r
  type(sync_folder_t) :: folder
  type(sync_status_t) :: status
  type(AzResultStorageSyncReportSyncError), target &
    :: report_r
  type(storage_sync_report_t) :: report
  type(AzResultSyncFolderSyncError), target :: phone_r
  type(sync_folder_t) :: phone
  type(AzResultStorageSyncReportSyncError), target &
    :: phone_report_r
  type(storage_sync_report_t) :: phone_report

  client_r = sync_client_connect('storage.azlin.io', &
    'demo-0000-0000')
  if (.not. azul_try_get_ok(client_r, client%raw)) &
    error stop 'connect failed'
  space_r = client%open_space('notes')
  if (.not. azul_try_get_ok(space_r, space%raw)) &
    error stop 'open_space failed'
  folder_r = space%add_sync_folder('/home/user/Notes', &
    'notes', SyncMode_TwoWay)
  if (.not. azul_try_get_ok(folder_r, folder%raw)) &
    error stop 'add_sync_folder failed'
  status = folder%status()
  print '(A,I0,A,I0)', &
    'waiting: ', &
    status%get_pending(), &
    ', conflicts: ', &
    status%get_conflicts()
  report_r = folder%sync_now()
  if (.not. azul_try_get_ok(report_r, report%raw)) &
    error stop 'sync_now failed'
  print '(A,I0,A)', &
    'sent ', &
    report%get_files_up(), &
    ' files'
  phone_r = space%add_sync_folder('/home/user/Phone', &
    'notes', SyncMode_TwoWay)
  if (.not. azul_try_get_ok(phone_r, phone%raw)) &
    error stop 'add_sync_folder failed'
  phone_report_r = phone%sync_now()
  if (.not. azul_try_get_ok(phone_report_r, &
    phone_report%raw)) &
    error stop 'sync_now failed'
  print '(A,I0,A,I0,A)', &
    'received ', &
    phone_report%get_files_down(), &
    ' files, ', &
    phone_report%get_bytes_down(), &
    ' bytes'
end program example
