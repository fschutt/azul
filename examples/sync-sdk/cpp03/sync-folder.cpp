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
    ResultSyncRunSyncError report_r = folder.sync();
    if (report_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    SyncRun report = report_r.unwrap();
    std::cout << "sent " << report.get_sent() << " files" << "\n";
    ResultSyncFolderSyncError phone_r = space.add_sync_folder(String("/home/user/Phone"), String("notes"), SyncMode::TwoWay);
    if (phone_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    SyncFolder phone = phone_r.unwrap();
    ResultSyncRunSyncError phone_report_r = phone.sync();
    if (phone_report_r.isErr()) { std::cerr << "sync error\n"; return 1; }
    SyncRun phone_report = phone_report_r.unwrap();
    std::cout << "received " << phone_report.get_received() << " files, conflicts: " << phone_report.get_conflicts() << "\n";
    return 0;
}
