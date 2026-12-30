// The server interface of PHP for a browser: js/php.js starts PHP once (azl_start), mounts the site, keeps a copy of the memory, and
// gives one request to azl_run(). It then puts the copy back, so no request leaves anything behind.
#include "azl.h"

#include <errno.h>
#include <netdb.h>
#include <sys/socket.h>
#include <sys/statfs.h>
#include <time.h>
#include <unistd.h>
#include <wasi/api.h>

#include "php.h"
#include "SAPI.h"
#include "ext/standard/head.h"
#include "php_main.h"
#include "php_variables.h"
#include "rfc1867.h"
#include "zend_exceptions.h"
#include "zend_extensions.h"
#include "zend_ini.h"
#include "zend_smart_str.h"

#define TICKS 10000

int azl_ticks = TICKS;
static double deadline, waited;  // on the clock of azl_host_tick() without what was waited

static struct {
	const char *vars, *end;  // NAME\0VALUE\0..., names with a colon are for this file
	const char *body;
	size_t body_n, body_at;
	char *cookies;
} request;

// ---- time -----------------------------------------------------------------------------------------------------------------------

static double own_time(void) { return azl_host_tick() - waited; }

double azl_wait_begin(void) { return azl_host_tick(); }
void azl_wait_end(double begin) { waited += azl_host_tick() - begin; }

// The patched timers of Zend/zend_execute_API.c. As on Linux the limit counts the time that PHP itself needs.
void azl_set_deadline(zend_long seconds) { deadline = seconds > 0 && seconds < 1000000 ? own_time() + seconds * 1000.0 : 0; }

void azl_tick(void) {
	azl_ticks = TICKS;
	double now = own_time();
	if (deadline > 0 && now > deadline) {
		deadline = 0;
		zend_atomic_bool_store_ex(&EG(timed_out), true);
		zend_atomic_bool_store_ex(&EG(vm_interrupt), true);
	}
}

// sleep(), usleep() and nanosleep() of musl end here.
int __clock_nanosleep(clockid_t clock, int flags, const struct timespec *want, struct timespec *left) {
	if (!want || want->tv_sec < 0 || want->tv_nsec < 0 || want->tv_nsec > 999999999) return EINVAL;
	double ms = want->tv_sec * 1000.0 + want->tv_nsec / 1e6;
	if (flags & TIMER_ABSTIME) ms -= azl_host_now(clock != CLOCK_REALTIME);
	if (ms <= 0) return 0;
	double begin = azl_wait_begin();
	azl_host_sleep(ms);
	azl_wait_end(begin);
	return 0;
}
int clock_nanosleep(clockid_t clock, int flags, const struct timespec *want, struct timespec *left) {
	return __clock_nanosleep(clock, flags, want, left);
}

// ---- the rest of the system, under the WASI names that musl calls ----------------------------------------------------------------

__wasi_errno_t __wasi_clock_time_get(__wasi_clockid_t id, __wasi_timestamp_t precision, __wasi_timestamp_t *time) {
	*time = (__wasi_timestamp_t)((id == __WASI_CLOCKID_REALTIME ? azl_host_now(0) : azl_host_now(1)) * 1e6);
	return 0;
}
__wasi_errno_t __wasi_clock_res_get(__wasi_clockid_t id, __wasi_timestamp_t *res) {
	*res = 1000;
	return 0;
}
__wasi_errno_t __wasi_random_get(uint8_t *to, __wasi_size_t n) {
	azl_host_random(to, n);
	return 0;
}
__wasi_errno_t __wasi_environ_sizes_get(__wasi_size_t *count, __wasi_size_t *size) {
	*count = *size = 0;
	return 0;
}
__wasi_errno_t __wasi_environ_get(uint8_t **list, uint8_t *text) { return 0; }
_Noreturn void __wasi_proc_exit(__wasi_exitcode_t code) { __builtin_trap(); }
void emscripten_notify_memory_growth(size_t memory) {}

// The patched php_random_bytes().
void azl_random(void *to, size_t n) { azl_host_random(to, n); }
int getentropy(void *to, size_t n) {
	azl_host_random(to, n);
	return 0;
}

// Sockets and names of the system: none. What PHP opens goes through azl_stream.c.
int __syscall_socket(int a, int b, int c, int d, int e, int f) { return -EAFNOSUPPORT; }
int __syscall_connect(int fd, const struct sockaddr *a, socklen_t n, int d, int e, int f) { return -EBADF; }
int __syscall_bind(int fd, const struct sockaddr *a, socklen_t n, int d, int e, int f) { return -EBADF; }
int __syscall_listen(int fd, int n, int c, int d, int e, int f) { return -EBADF; }
int __syscall_accept4(int fd, struct sockaddr *a, socklen_t *n, int d, int e, int f) { return -EBADF; }
int __syscall_getpeername(int fd, struct sockaddr *a, socklen_t *n, int d, int e, int f) { return -ENOTSOCK; }
int __syscall_getsockname(int fd, struct sockaddr *a, socklen_t *n, int d, int e, int f) { return -ENOTSOCK; }
int __syscall_getsockopt(int fd, int level, int name, void *v, socklen_t *n, int f) { return -ENOTSOCK; }
int __syscall_setsockopt(int fd, int level, int name, const void *v, socklen_t n, int f) { return -ENOTSOCK; }
int __syscall_shutdown(int fd, int how, int c, int d, int e, int f) { return -ENOTSOCK; }
int __syscall_recvfrom(int fd, void *to, size_t n, int flags, struct sockaddr *a, socklen_t *an) { return -ENOTSOCK; }
int __syscall_sendto(int fd, const void *from, size_t n, int flags, const struct sockaddr *a, socklen_t an) { return -ENOTSOCK; }
int __syscall_statfs64(const char *path, size_t n, struct statfs *to) { return -ENOSYS; }
int getaddrinfo(const char *host, const char *service, const struct addrinfo *hints, struct addrinfo **found) { return EAI_FAIL; }
int getnameinfo(const struct sockaddr *a, socklen_t an, char *host, socklen_t hn, char *service, socklen_t sn, int flags) { return EAI_FAIL; }
struct protoent *getprotobyname(const char *name) { return NULL; }
struct protoent *getprotobynumber(int number) { return NULL; }
int initgroups(const char *user, gid_t group) { return -1; }

// Fibers would call these; `new Fiber` throws before (patched Zend/zend_fibers.c).
#include <ucontext.h>
int getcontext(ucontext_t *context) { return -1; }
int swapcontext(ucontext_t *from, const ucontext_t *to) { return -1; }
void makecontext(ucontext_t *context, void (*start)(void), int argc, ...) {}

// ---- SAPI -------------------------------------------------------------------------------------------------------------------------

static const char *request_value(const char *name, size_t *n) {
	for (const char *at = request.vars; at && at < request.end;) {
		const char *value = at + strlen(at) + 1;
		size_t len = strlen(value);
		if (strcmp(at, name) == 0) {
			if (n) *n = len;
			return value;
		}
		at = value + len + 1;
	}
	return NULL;
}

static size_t sapi_write(const char *text, size_t n) {
	azl_host_out(text, n);
	return n;
}

static void sapi_flush_nothing(void *context) {
	if (!SG(headers_sent)) sapi_send_headers();
}

static int sapi_headers(sapi_headers_struct *headers) {
	smart_str text = {0};
	zend_llist_position at;
	for (sapi_header_struct *h = zend_llist_get_first_ex(&headers->headers, &at); h; h = zend_llist_get_next_ex(&headers->headers, &at)) {
		smart_str_appendl(&text, h->header, h->header_len);
		smart_str_appendc(&text, '\n');
	}
	azl_host_head(SG(sapi_headers).http_response_code, text.s ? ZSTR_VAL(text.s) : "", text.s ? ZSTR_LEN(text.s) : 0);
	smart_str_free(&text);
	return SAPI_HEADER_SENT_SUCCESSFULLY;
}

static size_t sapi_body(char *to, size_t n) {
	size_t left = request.body_n - request.body_at;
	if (n > left) n = left;
	memcpy(to, request.body + request.body_at, n);
	request.body_at += n;
	return n;
}

static char *sapi_cookies(void) { return request.cookies; }

static void sapi_variables(zval *track_vars) {
	php_import_environment_variables(track_vars);
	for (const char *at = request.vars; at && at < request.end;) {
		const char *value = at + strlen(at) + 1;
		size_t len = strlen(value), filtered;
		if (*at != ':') {
			char *copy = estrndup(value, len);
			if (sapi_module.input_filter(PARSE_SERVER, at, &copy, len, &filtered)) php_register_variable_safe(at, copy, filtered, track_vars);
			efree(copy);
		}
		at = value + len + 1;
	}
}

static void sapi_log(const char *text, int level) { azl_host_log(text, strlen(text)); }

static zend_result sapi_time(double *time) {
	*time = azl_host_now(0) / 1000;
	return SUCCESS;
}

static int sapi_begin(sapi_module_struct *module) { return php_module_startup(module, NULL); }

static sapi_module_struct module = {
	.name = "azl-browser",
	.pretty_name = "PHP in the browser",
	.startup = sapi_begin,
	.shutdown = php_module_shutdown_wrapper,
	.ub_write = sapi_write,
	.flush = sapi_flush_nothing,
	.sapi_error = php_error,
	.send_headers = sapi_headers,
	.read_post = sapi_body,
	.read_cookies = sapi_cookies,
	.register_server_variables = sapi_variables,
	.log_message = sapi_log,
	.get_request_time = sapi_time,
	.php_ini_ignore = 1,
};

// ---- what the page calls -------------------------------------------------------------------------------------------------------------

__attribute__((export_name("azl_alloc"))) void *azl_alloc(size_t n) { return malloc(n ? n : 1); }
__attribute__((export_name("azl_free"))) void azl_free(void *at) { free(at); }

// The opcode cache is linked in, not loaded: this is what zend_load_extension() does with it.
static zend_result (*own_extensions)(void);
static zend_result all_extensions(void) {
	extern zend_extension zend_extension_entry;
	if (own_extensions() == FAILURE) return FAILURE;
	zend_register_extension(&zend_extension_entry, NULL);
	return SUCCESS;
}

// Starts PHP with the lines of a php.ini, once for each instance.
__attribute__((export_name("azl_start"))) int azl_start(const char *ini, size_t n) {
	if (azl_fs_start()) return -1;
	char *entries = malloc(n + 3);
	if (!entries) return -1;
	memcpy(entries, ini, n);
	memset(entries + n, 0, 3);
	sapi_startup(&module);
	module.ini_entries = entries;
	module.additional_functions = NULL;
	own_extensions = php_register_internal_extensions_func;
	php_register_internal_extensions_func = all_extensions;
	return module.startup(&module) == SUCCESS ? 0 : -1;
}

static int begin(const char *vars, size_t vars_n, const char *body, size_t body_n) {
	size_t n;
	request.vars = vars;
	request.end = vars + vars_n;
	request.body = body;
	request.body_n = body_n;
	request.body_at = 0;
	if (vars_n && request.end[-1]) return -1;
	for (const char *at = vars; at < request.end;) {  // ":env" "NAME=VALUE", more than once
		const char *value = at + strlen(at) + 1, *equals;
		if (strcmp(at, ":env") == 0 && (equals = strchr(value, '='))) {
			char *name = strndup(value, equals - value);
			if (name) setenv(name, equals + 1, 1);
			free(name);
		}
		at = value + strlen(value) + 1;
	}
	const char *cookies = request_value("HTTP_COOKIE", &n);
	request.cookies = cookies ? estrndup(cookies, n) : NULL;
	const char *method = request_value("REQUEST_METHOD", NULL);
	SG(server_context) = &request;
	SG(sapi_headers).http_response_code = 200;
	SG(request_info).request_method = method ? method : "GET";
	SG(request_info).query_string = (char *)request_value("QUERY_STRING", NULL);
	SG(request_info).request_uri = (char *)request_value("REQUEST_URI", NULL);
	const char *script = request_value("SCRIPT_FILENAME", &n);
	SG(request_info).path_translated = script ? estrndup(script, n) : NULL;  // php_fopen_primary_script() may free it
	SG(request_info).content_type = request_value("CONTENT_TYPE", NULL);
	SG(request_info).content_length = body_n;
	SG(request_info).proto_num = 1001;
	php_handle_auth_data(request_value("HTTP_AUTHORIZATION", NULL));
	return php_request_startup() == SUCCESS ? 0 : -1;
}

// One request. The script is SCRIPT_FILENAME of the variables. The answer went out through azl_host_head and azl_host_out.
__attribute__((export_name("azl_run"))) int azl_run(const char *vars, size_t vars_n, const char *body, size_t body_n, int show_files) {
	zend_first_try {
		if (begin(vars, vars_n, body, body_n)) return -1;
	} zend_catch {
		return -1;
	} zend_end_try();
	int status = 0;
	zend_file_handle script;
	zend_stream_init_filename(&script, SG(request_info).path_translated ? SG(request_info).path_translated : "");
	script.primary_script = 1;
	zend_try {
		if (php_fopen_primary_script(&script) == FAILURE) {
			SG(sapi_headers).http_response_code = errno == EACCES ? 403 : 404;
			PUTS("No input file specified.\n");
		} else {
			php_execute_script(&script);
		}
		status = EG(exit_status);
	} zend_catch {
		status = 255;
	} zend_end_try();
	zend_destroy_file_handle(&script);
	php_request_shutdown(NULL);
	if (show_files) azl_fs_show();
	return status;
}

// Compiles one file as include does, and runs nothing of it: 1 when it is in the cache of compiled files. opcache_compile_file() is not the way: it
// writes into the cache that no class is there before its line has run. Then a file that begins with `require 'child.php'` and declares the class
// Parent below it ends with "Class not found", as a run without that cache does not.
static int compile_one(const char *path, size_t n) {
	static const char vars[] = "REQUEST_METHOD\0GET";
	int done = 0;
	// The classes of a file are in the tables of its request, and the next file may declare the same names: so each one has a request.
	zend_first_try {
		if (begin(vars, sizeof vars, "", 0)) return 0;
	} zend_catch {
		return 0;
	} zend_end_try();
	zend_string *name = zend_string_init(path, n, 0);
	zend_file_handle file;
	zend_stream_init_filename_ex(&file, name);
	zend_try {
		zend_op_array *code = zend_compile_file(&file, ZEND_INCLUDE);
		if (code) {
			destroy_op_array(code);
			efree(code);
			done = 1;
		}
	} zend_end_try();
	zend_destroy_file_handle(&file);
	zend_string_release(name);
	if (EG(exception)) zend_clear_exception();
	SG(headers_sent) = 1;
	SG(request_info).no_headers = 1;
	php_request_shutdown(NULL);
	return done;
}

// Compiles files (one path in each line) without running them, so that the copy of the memory holds them ready: the number compiled.
__attribute__((export_name("azl_compile"))) int azl_compile(const char *paths, size_t n) {
	int done = 0;
	const char *end = paths + n;
	while (paths < end) {
		const char *line = memchr(paths, '\n', end - paths);
		size_t len = (line ? line : end) - paths;
		if (len) done += compile_one(paths, len);
		paths += len + 1;
	}
	return done;
}
