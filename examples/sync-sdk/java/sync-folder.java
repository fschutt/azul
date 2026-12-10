import com.azul.*;

public class Example {
    public static void main(String[] args) {
        try (var client = SyncClient.connect("storage.azlin.io", "demo-0000-0000");
             var space = client.openSpace("notes");
             var folder = space.addSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay.value)) {
            var status = folder.status();
            System.out.println("waiting: " + status.getPending() + ", conflicts: " +
                status.getConflicts());
            var report = folder.syncNow();
            System.out.println("sent " + report.getFilesUp() + " files");
            var phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay.value);
            var phoneReport = phone.syncNow();
            System.out.println("received " + phoneReport.getFilesDown() + " files, " +
                phoneReport.getBytesDown() + " bytes");
        } catch (RuntimeException err) {
            System.err.println("sync error: " + err.getMessage());
        }
    }
}
