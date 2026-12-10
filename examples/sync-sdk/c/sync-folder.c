#include "azul.h"
#include <inttypes.h>
#include <stdio.h>

static void put_string(FILE* out, const AzString* s) {
    AzU8Vec text = AzString_toCStr(s);
    fputs((const char*)text.ptr, out);
    AzU8Vec_delete(&text);
}

static int fail(const AzString* message) {
    fputs("sync error: ", stderr);
    put_string(stderr, message);
    fputc('\n', stderr);
    return 1;
}

#define TRY(Result, res, var) AZ_LET_OK(Result, &res, var, return fail(&res.Err.payload.message))

int main(void) {
    AzResultSyncClientSyncError client_r = AzSyncClient_connect(
        AZ_STR("storage.azlin.io"), AZ_STR("demo-0000-0000")
    );
    const AzSyncClient* client;
    TRY(AzResultSyncClientSyncError, client_r, client);
    AzResultStorageSpaceSyncError space_r = AzSyncClient_openSpace(client, AZ_STR("notes"));
    const AzStorageSpace* space;
    TRY(AzResultStorageSpaceSyncError, space_r, space);
    AzResultSyncFolderSyncError folder_r = AzStorageSpace_addSyncFolder(
        space, AZ_STR("/home/user/Notes"), AZ_STR("notes"), AzSyncMode_TwoWay
    );
    const AzSyncFolder* folder;
    TRY(AzResultSyncFolderSyncError, folder_r, folder);
    AzSyncStatus status = AzSyncFolder_status(folder);
    printf("waiting: %" PRIu64 ", conflicts: %" PRIu64 "\n", status.pending, status.conflicts);
    AzResultStorageSyncReportSyncError report_r = AzSyncFolder_syncNow(folder);
    const AzStorageSyncReport* report;
    TRY(AzResultStorageSyncReportSyncError, report_r, report);
    printf("sent %" PRIu64 " files\n", report->files_up);
    AzResultSyncFolderSyncError phone_r = AzStorageSpace_addSyncFolder(
        space, AZ_STR("/home/user/Phone"), AZ_STR("notes"), AzSyncMode_TwoWay
    );
    const AzSyncFolder* phone;
    TRY(AzResultSyncFolderSyncError, phone_r, phone);
    AzResultStorageSyncReportSyncError phone_report_r = AzSyncFolder_syncNow(phone);
    const AzStorageSyncReport* phone_report;
    TRY(AzResultStorageSyncReportSyncError, phone_report_r, phone_report);
    printf(
        "received %" PRIu64 " files, %" PRIu64 " bytes\n",
        phone_report->files_down,
        phone_report->bytes_down
    );
    AzResultStorageSyncReportSyncError_delete(&phone_report_r);
    AzResultSyncFolderSyncError_delete(&phone_r);
    AzResultStorageSyncReportSyncError_delete(&report_r);
    AzResultSyncFolderSyncError_delete(&folder_r);
    AzResultStorageSpaceSyncError_delete(&space_r);
    AzResultSyncClientSyncError_delete(&client_r);
    return 0;
}
