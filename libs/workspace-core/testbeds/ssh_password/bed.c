/* The bed of ssh_password_live_test.rs: a real sshd that runs as an ordinary user and still has a login with a password.
 *
 * Built twice from this file. With -DMODULE it is a PAM module: it asks for the password in the file $AZ_BED/password, and when $AZ_BED/expired
 * is there it wants a new one, with the questions of pam_unix. Without it, it is loaded into sshd (LD_PRELOAD) and points sshd at the PAM folder of the bed and,
 * where sshd would run /usr/bin/passwd for an expired password, at $AZ_BED/passwd. Nothing of the machine is read or changed. */
#define _GNU_SOURCE
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static const char *in_bed(char *to, size_t size, const char *name) {
    /* sshd clears the environment of its children: the folder is compiled in */
    snprintf(to, size, "%s/%s", AZ_BED, name);
    return to;
}

#ifndef MODULE
extern int pam_start_confdir(const char *, const char *, const void *, const char *, void **);

int pam_start(const char *service, const char *user, const void *conv, void **pamh) {
    char dir[4096];
    (void)service;
    return pam_start_confdir("bed", user, conv, in_bed(dir, sizeof dir, "pam.d"), pamh);
}

int execl(const char *path, const char *arg, ...) {
    char passwd[4096];
    char *argv[16];
    int n = 0;
    va_list rest;
    va_start(rest, arg);
    for (const char *a = arg; a && n < 15; a = va_arg(rest, const char *)) argv[n++] = (char *)a;
    argv[n] = NULL;
    va_end(rest);
    if (strstr(path, "/passwd")) path = in_bed(passwd, sizeof passwd, "passwd");
    return execv(path, argv);
}
#else
struct pam_message { int style; const char *text; };
struct pam_response { char *text; int code; };
struct pam_conv { int (*ask)(int, const struct pam_message **, struct pam_response **, void *); void *data; };
extern int pam_get_item(const void *, int, const void **);
enum { SUCCESS = 0, AUTH_ERR = 7, NEW_AUTHTOK_REQD = 12, AUTHTOK_ERR = 20, CONV = 5, ECHO_OFF = 1, PRELIM = 0x4000 };

static int ask(void *pamh, const char *question, char *answer, size_t size) {
    const struct pam_conv *conv = NULL;
    struct pam_message message = { ECHO_OFF, question };
    const struct pam_message *messages = &message;
    struct pam_response *response = NULL;
    if (pam_get_item(pamh, CONV, (const void **)&conv) != SUCCESS || !conv) return AUTH_ERR;
    if (conv->ask(1, &messages, &response, conv->data) != SUCCESS || !response || !response->text) return AUTH_ERR;
    snprintf(answer, size, "%s", response->text);
    return SUCCESS;
}

static int is_password(const char *typed) {
    char path[4096], kept[256] = "";
    FILE *file = fopen(in_bed(path, sizeof path, "password"), "r");
    if (!file) return 0;
    if (!fgets(kept, sizeof kept, file)) kept[0] = 0;
    fclose(file);
    kept[strcspn(kept, "\n")] = 0;
    return kept[0] && !strcmp(kept, typed);
}

int pam_sm_authenticate(void *pamh, int flags, int argc, const char **argv) {
    char typed[256];
    (void)flags; (void)argc; (void)argv;
    return ask(pamh, "Password: ", typed, sizeof typed) == SUCCESS && is_password(typed) ? SUCCESS : AUTH_ERR;
}

int pam_sm_acct_mgmt(void *pamh, int flags, int argc, const char **argv) {
    char path[4096];
    (void)pamh; (void)flags; (void)argc; (void)argv;
    return access(in_bed(path, sizeof path, "expired"), F_OK) == 0 ? NEW_AUTHTOK_REQD : SUCCESS;
}

int pam_sm_chauthtok(void *pamh, int flags, int argc, const char **argv) {
    char old[256], new[256], again[256], path[4096];
    (void)argc; (void)argv;
    if (flags & PRELIM) return SUCCESS;
    if (ask(pamh, "Current password: ", old, sizeof old) != SUCCESS || !is_password(old)) return AUTHTOK_ERR;
    if (ask(pamh, "New password: ", new, sizeof new) != SUCCESS || ask(pamh, "Retype new password: ", again, sizeof again) != SUCCESS) return AUTHTOK_ERR;
    if (strcmp(new, again) || !strcmp(new, old)) return AUTHTOK_ERR;
    FILE *file = fopen(in_bed(path, sizeof path, "password"), "w");
    if (!file) return AUTHTOK_ERR;
    fprintf(file, "%s\n", new);
    fclose(file);
    unlink(in_bed(path, sizeof path, "expired"));
    return SUCCESS;
}

int pam_sm_setcred(void *pamh, int flags, int argc, const char **argv) { (void)pamh; (void)flags; (void)argc; (void)argv; return SUCCESS; }
int pam_sm_open_session(void *pamh, int flags, int argc, const char **argv) { (void)pamh; (void)flags; (void)argc; (void)argv; return SUCCESS; }
int pam_sm_close_session(void *pamh, int flags, int argc, const char **argv) { (void)pamh; (void)flags; (void)argc; (void)argv; return SUCCESS; }
#endif
