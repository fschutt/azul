'use strict';

const azlinfs = require('azlinfs');

try {
    const client = azlinfs.SyncClient.connect('storage.azlin.io', 'demo-0000-0000');
    const space = client.openSpace('notes');
    const folder = space.addSyncFolder('/home/user/Notes', 'notes', azlinfs.SyncMode.TwoWay);
    const status = folder.status();
    console.log(`waiting: ${status.pending}, conflicts: ${status.conflicts}`);
    const report = folder.syncNow();
    console.log(`sent ${report.filesUp} files`);
    const phone = space.addSyncFolder('/home/user/Phone', 'notes', azlinfs.SyncMode.TwoWay);
    const phone_report = phone.syncNow();
    console.log(`received ${phone_report.filesDown} files, ${phone_report.bytesDown} bytes`);
} catch (err) {
    console.error('sync error:', err.message);
}
