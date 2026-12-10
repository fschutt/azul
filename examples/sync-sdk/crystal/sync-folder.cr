require "azul"

begin
  client = Azul::SyncClient.connect("storage.azlin.io", "demo-0000-0000")
  space = client.open_space("notes")
  folder = space.add_sync_folder("/home/user/Notes", "notes", Azul::SyncMode::TwoWay)
  status = folder.status()
  puts "waiting: #{status.pending}, conflicts: #{status.conflicts}"
  report = folder.sync_now()
  puts "sent #{report.files_up} files"
  phone = space.add_sync_folder("/home/user/Phone", "notes", Azul::SyncMode::TwoWay)
  phone_report = phone.sync_now()
  puts "received #{phone_report.files_down} files, #{phone_report.bytes_down} bytes"
rescue err : Azul::ResultError(Azul::SyncError)
  STDERR.puts "sync error: #{err.message}"
end
