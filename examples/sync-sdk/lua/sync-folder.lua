local azul = require('azul')

local ok, err = pcall(function()
    local client = azul.SyncClient.connect('storage.azlin.io', 'demo-0000-0000')
    local space = client:open_space('notes')
    local folder = space:add_sync_folder('/home/user/Notes', 'notes', azul.SyncMode.TwoWay)
    local status = folder:status()
    print('waiting: ' .. tonumber(status:get_pending()) .. ', conflicts: ' ..
        tonumber(status:get_conflicts()))
    local report = folder:sync_now()
    print('sent ' .. tonumber(report:get_files_up()) .. ' files')
    local phone = space:add_sync_folder('/home/user/Phone', 'notes', azul.SyncMode.TwoWay)
    local phone_report = phone:sync_now()
    print('received ' .. tonumber(phone_report:get_files_down()) .. ' files, ' ..
        tonumber(phone_report:get_bytes_down()) .. ' bytes')
end)
if not ok then
    io.stderr:write('sync error: ' .. tostring(err) .. '\n')
end
