'use strict';

const azlinfs = require('azlinfs');

try {
    const client = azlinfs.SyncClient.connect('storage.azlin.io', 'demo-0000-0000');
    const space = client.openSpace('notes');
    const folder = space.addSyncFolder('/home/user/Notes', 'notes', azlinfs.SyncMode.TwoWay);
    const status = folder.status();
    console.log(`waiting: ${status.pending}, conflicts: ${status.conflicts}`);
    const report = folder.sync();
    console.log(`sent ${report.sent} files`);
    const phone = space.addSyncFolder('/home/user/Phone', 'notes', azlinfs.SyncMode.TwoWay);
    const phone_report = phone.sync();
    console.log(`received ${phone_report.received} files, conflicts: ${phone_report.conflicts}`);
} catch (err) {
    console.error('sync error:', err.message);
}
