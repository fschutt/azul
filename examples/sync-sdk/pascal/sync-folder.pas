program Example;

{$mode delphi}
{$POINTERMATH ON}

uses
  SysUtils, Azul;

var
  ClientR: TAzResultSyncClientSyncError;
  Client: TAzSyncClient;
  SpaceR: TAzResultStorageSpaceSyncError;
  Space: TAzStorageSpace;
  FolderR: TAzResultSyncFolderSyncError;
  Folder: TAzSyncFolder;
  Status: TAzSyncStatus;
  ReportR: TAzResultStorageSyncReportSyncError;
  Report: TAzStorageSyncReport;
  PhoneR: TAzResultSyncFolderSyncError;
  Phone: TAzSyncFolder;
  PhoneReportR: TAzResultStorageSyncReportSyncError;
  PhoneReport: TAzStorageSyncReport;
begin
  try
    ClientR := AzSyncClient_connect(
      azul_string_from('storage.azlin.io'), azul_string_from('demo-0000-0000')
    );
    if not AzTryGetOk(ClientR, Client) then raise Exception.Create('connect failed');
    SpaceR := AzSyncClient_openSpace(@Client, azul_string_from('notes'));
    if not AzTryGetOk(SpaceR, Space) then raise Exception.Create('open_space failed');
    FolderR := AzStorageSpace_addSyncFolder(
      @Space, azul_string_from('/home/user/Notes'), azul_string_from('notes'), TAzSyncMode_TwoWay
    );
    if not AzTryGetOk(FolderR, Folder) then raise Exception.Create('add_sync_folder failed');
    Status := AzSyncFolder_status(@Folder);
    WriteLn('waiting: ', Status.pending, ', conflicts: ', Status.conflicts);
    ReportR := AzSyncFolder_syncNow(@Folder);
    if not AzTryGetOk(ReportR, Report) then raise Exception.Create('sync_now failed');
    WriteLn('sent ', Report.files_up, ' files');
    PhoneR := AzStorageSpace_addSyncFolder(
      @Space, azul_string_from('/home/user/Phone'), azul_string_from('notes'), TAzSyncMode_TwoWay
    );
    if not AzTryGetOk(PhoneR, Phone) then raise Exception.Create('add_sync_folder failed');
    PhoneReportR := AzSyncFolder_syncNow(@Phone);
    if not AzTryGetOk(PhoneReportR, PhoneReport) then raise Exception.Create('sync_now failed');
    WriteLn('received ', PhoneReport.files_down, ' files, ', PhoneReport.bytes_down, ' bytes');
    AzResultStorageSyncReportSyncError_delete(@PhoneReportR);
    AzResultSyncFolderSyncError_delete(@PhoneR);
    AzResultStorageSyncReportSyncError_delete(@ReportR);
    AzResultSyncFolderSyncError_delete(@FolderR);
    AzResultStorageSpaceSyncError_delete(@SpaceR);
    AzResultSyncClientSyncError_delete(@ClientR);
  except
    on E: Exception do
      WriteLn(ErrOutput, 'sync error: ', E.Message);
  end;
end.
