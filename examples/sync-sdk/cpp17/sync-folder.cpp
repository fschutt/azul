#include "azlinfs17.hpp"
#include <iostream>

using namespace azlinfs;
using namespace std::string_view_literals;

int main() {
    auto client_r = SyncClient::connect("storage.azlin.io"sv, "demo-0000-0000"sv);
    if (!client_r) { std::cerr << "sync error\n"; return 1; }
    auto client = std::move(client_r).unwrap();
    auto space_r = client.open_space("notes"sv);
    if (!space_r) { std::cerr << "sync error\n"; return 1; }
    auto space = std::move(space_r).unwrap();
    auto folder_r = space.add_sync_folder("/home/user/Notes"sv, "notes"sv, SyncMode::TwoWay);
    if (!folder_r) { std::cerr << "sync error\n"; return 1; }
    auto folder = std::move(folder_r).unwrap();
    auto status = folder.status();
    std::cout << "waiting: " << status.get_pending() << ", conflicts: " << status.get_conflicts() << "\n";
    auto report_r = folder.sync_now();
    if (!report_r) { std::cerr << "sync error\n"; return 1; }
    auto report = std::move(report_r).unwrap();
    std::cout << "sent " << report.get_files_up() << " files" << "\n";
    auto phone_r = space.add_sync_folder("/home/user/Phone"sv, "notes"sv, SyncMode::TwoWay);
    if (!phone_r) { std::cerr << "sync error\n"; return 1; }
    auto phone = std::move(phone_r).unwrap();
    auto phone_report_r = phone.sync_now();
    if (!phone_report_r) { std::cerr << "sync error\n"; return 1; }
    auto phone_report = std::move(phone_report_r).unwrap();
    std::cout << "received " << phone_report.get_files_down() << " files, " << phone_report.get_bytes_down() << " bytes" << "\n";
    return 0;
}
