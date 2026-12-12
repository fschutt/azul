#include "azlin_sync20.hpp"
#include <iostream>

using namespace azlin_sync;

int main() {
    auto client = SyncClient::connect(
        "storage.azlin.io", "demo-0000-0000").unwrap();
    auto space = client.open_space("notes").unwrap();
    auto folder = space.add_sync_folder(
        "/home/user/Notes",
        "notes",
        SyncMode::TwoWay).unwrap();
    auto status = folder.status();
    std::cout << "waiting: " << status.get_pending()
        << ", conflicts: " << status.get_conflicts()
        << "\n";
    auto report = folder.sync_now().unwrap();
    std::cout << "sent " << report.get_files_up()
        << " files\n";
    auto phone = space.add_sync_folder(
        "/home/user/Phone",
        "notes",
        SyncMode::TwoWay).unwrap();
    auto phone_report = phone.sync_now().unwrap();
    std::cout << "received "
        << phone_report.get_files_down() << " files, "
        << phone_report.get_bytes_down() << " bytes\n";
}
