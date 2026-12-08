#include "azlinfs14.hpp"
#include <iostream>

using namespace azlinfs;

int main() {
    auto client_r = SyncClient::connect(String("storage.azlin.io"), String("demo-0000-0000"));
    if (!client_r) { std::cerr << "sync error\n"; return 1; }
    auto client = std::move(client_r).unwrap();
    auto space_r = client.open_space(String("notes"));
    if (!space_r) { std::cerr << "sync error\n"; return 1; }
    auto space = std::move(space_r).unwrap();
    auto folder_r = space.add_sync_folder(String("/home/user/Notes"), String("notes"), SyncMode::TwoWay);
    if (!folder_r) { std::cerr << "sync error\n"; return 1; }
    auto folder = std::move(folder_r).unwrap();
    auto status = folder.status();
    std::cout << "waiting: " << status.get_pending() << ", conflicts: " << status.get_conflicts() << "\n";
    auto run_r = folder.sync();
    if (!run_r) { std::cerr << "sync error\n"; return 1; }
    auto run = std::move(run_r).unwrap();
    std::cout << "sent " << run.get_sent() << " files" << "\n";
    auto phone_r = space.add_sync_folder(String("/home/user/Phone"), String("notes"), SyncMode::TwoWay);
    if (!phone_r) { std::cerr << "sync error\n"; return 1; }
    auto phone = std::move(phone_r).unwrap();
    auto phone_run_r = phone.sync();
    if (!phone_run_r) { std::cerr << "sync error\n"; return 1; }
    auto phone_run = std::move(phone_run_r).unwrap();
    std::cout << "received " << phone_run.get_received() << " files, conflicts: " << phone_run.get_conflicts() << "\n";
    return 0;
}
