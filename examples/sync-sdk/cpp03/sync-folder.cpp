#include "azlinfs03.hpp"
#include <iostream>

using namespace azlinfs;

int main() {
    ResultSyncClientSyncError client_r = SyncClient::connect(String("storage.azlin.io"), String("demo-0000-0000"));
    if (client_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    SyncClient client = client_r.unwrap();
    ResultStorageSpaceSyncError space_r = client.open_space(String("notes"));
    if (space_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    StorageSpace space = space_r.unwrap();
    ResultSyncFolderSyncError folder_r = space.add_sync_folder(String("/home/user/Notes"), String("notes"), SyncMode::TwoWay);
    if (folder_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    SyncFolder folder = folder_r.unwrap();
    SyncStatus status = folder.status();
    std::cout << "waiting: " << status.get_pending() << ", conflicts: " << status.get_conflicts() << "\n";
    ResultStorageSyncReportSyncError report_r = folder.sync_now();
    if (report_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    StorageSyncReport report = report_r.unwrap();
    std::cout << "sent " << report.get_files_up() << " files" << "\n";
    ResultSyncFolderSyncError phone_r = space.add_sync_folder(String("/home/user/Phone"), String("notes"), SyncMode::TwoWay);
    if (phone_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    SyncFolder phone = phone_r.unwrap();
    ResultStorageSyncReportSyncError phone_report_r = phone.sync_now();
    if (phone_report_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    StorageSyncReport phone_report = phone_report_r.unwrap();
    std::cout << "received " << phone_report.get_files_down() << " files, " << phone_report.get_bytes_down() << " bytes" << "\n";
    return 0;
}
