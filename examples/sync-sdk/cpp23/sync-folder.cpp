#include "azlinfs23.hpp"
#include <iostream>
#include <expected>

using namespace azlinfs;
using namespace std::string_view_literals;

int main() {
    auto client = SyncClient::connect("storage.azlin.io"sv, "demo-0000-0000"sv).toStdExpected();
    if (!client) { std::cerr << "sync error\n"; return 1; }
    auto space = client->open_space("notes"sv).toStdExpected();
    if (!space) { std::cerr << "sync error\n"; return 1; }
    auto folder = space->add_sync_folder("/home/user/Notes"sv, "notes"sv, SyncMode::TwoWay).toStdExpected();
    if (!folder) { std::cerr << "sync error\n"; return 1; }
    auto status = folder->status();
    std::cout << "waiting: " << status.get_pending() << ", conflicts: " << status.get_conflicts() << "\n";
    auto report = folder->sync_now().toStdExpected();
    if (!report) { std::cerr << "sync error\n"; return 1; }
    std::cout << "sent " << report->get_files_up() << " files" << "\n";
    auto phone = space->add_sync_folder("/home/user/Phone"sv, "notes"sv, SyncMode::TwoWay).toStdExpected();
    if (!phone) { std::cerr << "sync error\n"; return 1; }
    auto phone_report = phone->sync_now().toStdExpected();
    if (!phone_report) { std::cerr << "sync error\n"; return 1; }
    std::cout << "received " << phone_report->get_files_down() << " files, " << phone_report->get_bytes_down() << " bytes" << "\n";
    return 0;
}
