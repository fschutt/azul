#include "azlin_sync03.hpp"
#include <iostream>

using namespace azlin_sync;

int main() {
    SyncClient client = SyncClient::connect(
        String("storage.azlin.io"),
        String("demo-0000-0000")).unwrap();
    StorageSpace space =
        client.open_space(String("notes")).unwrap();
    SyncFolder folder = space.add_sync_folder(
        String("/home/user/Notes"),
        String("notes"),
        SyncMode::TwoWay).unwrap();
    SyncStatus status = folder.status();
    std::cout << "waiting: " << status.get_pending()
        << ", conflicts: " << status.get_conflicts()
        << "\n";
    StorageSyncReport report =
        folder.sync_now().unwrap();
    std::cout << "sent " << report.get_files_up()
        << " files\n";
    SyncFolder phone = space.add_sync_folder(
        String("/home/user/Phone"),
        String("notes"),
        SyncMode::TwoWay).unwrap();
    StorageSyncReport phone_report =
        phone.sync_now().unwrap();
    std::cout << "received "
        << phone_report.get_files_down() << " files, "
        << phone_report.get_bytes_down() << " bytes\n";
}
