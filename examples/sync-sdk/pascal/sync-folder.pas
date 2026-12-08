program Example;

{$mode delphi}
{$POINTERMATH ON}

uses
  SysUtils, Azlinfs;

var
  ClientR: TAzResultSyncClientSyncError;
  Client: TAzSyncClient;
  SpaceR: TAzResultStorageSpaceSyncError;
  Space: TAzStorageSpace;
  FolderR: TAzResultSyncFolderSyncError;
  Folder: TAzSyncFolder;
  Status: TAzSyncStatus;
  RunR: TAzResultSyncRunSyncError;
  Run: TAzSyncRun;
  PhoneR: TAzResultSyncFolderSyncError;
  Phone: TAzSyncFolder;
  PhoneRunR: TAzResultSyncRunSyncError;
  PhoneRun: TAzSyncRun;
begin
  try
    ClientR := AzSyncClient_connect(azul_string_from('storage.azlin.io'), azul_string_from('demo-0000-0000'));
    if not AzTryGetOk(ClientR, Client) then raise Exception.Create('connect failed');
    SpaceR := AzSyncClient_openSpace(@Client, azul_string_from('notes'));
    if not AzTryGetOk(SpaceR, Space) then raise Exception.Create('open_space failed');
    FolderR := AzStorageSpace_addSyncFolder(@Space, azul_string_from('/home/user/Notes'), azul_string_from('notes'), azTwoWay);
    if not AzTryGetOk(FolderR, Folder) then raise Exception.Create('add_sync_folder failed');
    Status := AzSyncFolder_status(@Folder);
    WriteLn('waiting: ', Status.pending, ', conflicts: ', Status.conflicts);
    RunR := AzSyncFolder_sync(@Folder);
    if not AzTryGetOk(RunR, Run) then raise Exception.Create('sync failed');
    WriteLn('sent ', Run.sent, ' files');
    PhoneR := AzStorageSpace_addSyncFolder(@Space, azul_string_from('/home/user/Phone'), azul_string_from('notes'), azTwoWay);
    if not AzTryGetOk(PhoneR, Phone) then raise Exception.Create('add_sync_folder failed');
    PhoneRunR := AzSyncFolder_sync(@Phone);
    if not AzTryGetOk(PhoneRunR, PhoneRun) then raise Exception.Create('sync failed');
    WriteLn('received ', PhoneRun.received, ' files, conflicts: ', PhoneRun.conflicts);
    AzResultSyncRunSyncError_delete(@PhoneRunR);
    AzResultSyncFolderSyncError_delete(@PhoneR);
    AzResultSyncRunSyncError_delete(@RunR);
    AzResultSyncFolderSyncError_delete(@FolderR);
    AzResultStorageSpaceSyncError_delete(@SpaceR);
    AzResultSyncClientSyncError_delete(@ClientR);
  except
    on E: Exception do
      WriteLn(ErrOutput, 'sync error: ', E.Message);
  end;
end.
