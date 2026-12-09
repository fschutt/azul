require "azlinfs"

begin
  client = Azlinfs::SyncClient.connect("storage.azlin.io", "demo-0000-0000")
  space = client.open_space("notes")
  folder = space.add_sync_folder("/home/user/Notes", "notes", Azlinfs::SyncMode::TwoWay)
  status = folder.status()
  puts "waiting: #{status.pending}, conflicts: #{status.conflicts}"
  report = folder.sync_now()
  puts "sent #{report.files_up} files"
  phone = space.add_sync_folder("/home/user/Phone", "notes", Azlinfs::SyncMode::TwoWay)
  phone_report = phone.sync_now()
  puts "received #{phone_report.files_down} files, #{phone_report.bytes_down} bytes"
rescue err : Azlinfs::ResultError(Azlinfs::SyncError)
  STDERR.puts "sync error: #{err.message}"
end
