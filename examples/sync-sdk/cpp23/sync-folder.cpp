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
    auto run = folder->sync().toStdExpected();
    if (!run) { std::cerr << "sync error\n"; return 1; }
    std::cout << "sent " << run->get_sent() << " files" << "\n";
    auto phone = space->add_sync_folder("/home/user/Phone"sv, "notes"sv, SyncMode::TwoWay).toStdExpected();
    if (!phone) { std::cerr << "sync error\n"; return 1; }
    auto phone_run = phone->sync().toStdExpected();
    if (!phone_run) { std::cerr << "sync error\n"; return 1; }
    std::cout << "received " << phone_run->get_received() << " files, conflicts: " << phone_run->get_conflicts() << "\n";
    return 0;
}
