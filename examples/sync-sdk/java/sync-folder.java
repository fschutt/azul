import com.azlinfs.*;

public class Example {
    public static void main(String[] args) {
        try (SyncClient client = SyncClient.connect("storage.azlin.io", "demo-0000-0000");
             StorageSpace space = client.openSpace("notes");
             SyncFolder folder = space.addSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay)) {
            SyncStatus status = folder.status();
            System.out.println("waiting: " + status.getPending() + ", conflicts: " + status.getConflicts());
            SyncRun report = folder.sync();
            System.out.println("sent " + report.getSent() + " files");
            SyncFolder phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay);
            SyncRun phone_report = phone.sync();
            System.out.println("received " + phone_report.getReceived() + " files, conflicts: " + phone_report.getConflicts());
        } catch (RuntimeException err) {
            System.err.println("sync error: " + err.getMessage());
        }
    }
}
