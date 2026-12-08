require "azlinfs"

begin
  client = Azlinfs::SyncClient.connect("storage.azlin.io", "demo-0000-0000")
  space = client.open_space("notes")
  folder = space.add_sync_folder("/home/user/Notes", "notes", Azlinfs::SyncMode::TwoWay)
  status = folder.status()
  puts "waiting: #{status.pending}, conflicts: #{status.conflicts}"
  run = folder.sync()
  puts "sent #{run.sent} files"
  phone = space.add_sync_folder("/home/user/Phone", "notes", Azlinfs::SyncMode::TwoWay)
  phone_run = phone.sync()
  puts "received #{phone_run.received} files, conflicts: #{phone_run.conflicts}"
rescue err : Azlinfs::ResultError(Azlinfs::SyncError)
  STDERR.puts "sync error: #{err.message}"
end
