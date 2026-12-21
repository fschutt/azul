// What php.wasm asks of the page (js/php.js), and what its own files share. Every call that can wait says so: with JSPI the
// page suspends the whole call of PHP there, without it the page answers at once or ends the run (js/php.js, "waiting").
#ifndef AZL_H
#define AZL_H
#include <stddef.h>
#include <stdint.h>

#define AZL_IMPORT(name) __attribute__((import_module("azl"), import_name(#name)))

AZL_IMPORT(now) double azl_host_now(int clock);  // milliseconds; 0 since 1970, 1 since some moment
AZL_IMPORT(tick) double azl_host_tick(void);     // milliseconds of the page's own clock, for limits only; may end the run
AZL_IMPORT(random) void azl_host_random(void *to, size_t n);
AZL_IMPORT(out) void azl_host_out(const char *bytes, size_t n);  // the answer's body
AZL_IMPORT(head) void azl_host_head(int status, const char *lines, size_t n);
AZL_IMPORT(log) void azl_host_log(const char *text, size_t n);
AZL_IMPORT(pak) void azl_host_pak(int pak, uint32_t offset, void *to, size_t n);  // bytes of a mounted archive
AZL_IMPORT(file) void azl_host_file(const char *path, size_t path_n, const char *bytes, size_t n);  // a file PHP wrote

AZL_IMPORT(need) int azl_host_need(int what, const char *name, size_t n);  // waits
#define AZL_NEED_FILE 1       // the content of a file that the archive only names: the number of its pak, or -1
#define AZL_NEED_EXTENSION 2  // a side module: does not come back, the run starts again with it

AZL_IMPORT(open) int azl_host_open(int kind, const char *name, size_t n, int port, double timeout_ms);  // waits; -1 refused
#define AZL_KIND_MYSQL 0
#define AZL_KIND_TCP 1
#define AZL_KIND_UDP 2
#define AZL_KIND_MAIL 3
AZL_IMPORT(why) size_t azl_host_why(char *to, size_t n);  // the reason of the last refusal
AZL_IMPORT(recv) int azl_host_recv(int stream, void *to, size_t n, double timeout_ms);  // waits
#define AZL_RECV_END 0
#define AZL_RECV_BROKEN (-1)
#define AZL_RECV_TIMEOUT (-2)
AZL_IMPORT(send) int azl_host_send(int stream, const void *from, size_t n);
AZL_IMPORT(close) void azl_host_close(int stream);
AZL_IMPORT(sleep) void azl_host_sleep(double ms);  // waits

// azl_sapi.c: the time that PHP waits for the page does not count as its own.
double azl_wait_begin(void);
void azl_wait_end(double begin);
// azl_fs.c
int azl_fs_start(void);
// Shows every file under the writable folders to the page.
void azl_fs_show(void);
#endif
