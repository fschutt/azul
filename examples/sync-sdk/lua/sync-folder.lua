local azlinfs = require('azlinfs')

local ok, err = pcall(function()
    local client = azlinfs.SyncClient.connect('storage.azlin.io', 'demo-0000-0000')
    local space = client:open_space('notes')
    local folder = space:add_sync_folder('/home/user/Notes', 'notes', azlinfs.SyncMode.TwoWay)
    local status = folder:status()
    print('waiting: ' .. tostring(status:get_pending()) .. ', conflicts: ' .. tostring(status:get_conflicts()))
    local report = folder:sync()
    print('sent ' .. tostring(report:get_sent()) .. ' files')
    local phone = space:add_sync_folder('/home/user/Phone', 'notes', azlinfs.SyncMode.TwoWay)
    local phone_report = phone:sync()
    print('received ' .. tostring(phone_report:get_received()) .. ' files, conflicts: ' .. tostring(phone_report:get_conflicts()))
end)
if not ok then
    io.stderr:write('sync error: ' .. tostring(err) .. '\n')
end
