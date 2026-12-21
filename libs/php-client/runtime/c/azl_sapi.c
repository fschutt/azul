// The server interface of PHP for a browser: js/php.js starts PHP once (azl_start), mounts the site, keeps a copy of the memory, and
// gives one request to azl_run(). It then puts the copy back, so no request leaves anything behind.
#include "azl.h"

#include <errno.h>
#include <time.h>
#include <unistd.h>
#include <wasi/api.h>

#include "php.h"
#include "SAPI.h"
#include "ext/standard/head.h"
#include "php_main.h"
#include "php_variables.h"
#include "rfc1867.h"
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
void emscripten_thread_sleep(double ms) {
	double begin = azl_wait_begin();
	azl_host_sleep(ms);
	azl_wait_end(begin);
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

int getentropy(void *to, size_t n) {
	azl_host_random(to, n);
	return 0;
}

// Fibers need a second stack of the machine, which a page does not have: `new Fiber` fails with PHP's own error.
#include <ucontext.h>
int getcontext(ucontext_t *context) {
	errno = ENOSYS;
	return -1;
}
int setcontext(const ucontext_t *context) { return -1; }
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
	if (SG(sapi_headers).mimetype) {
		smart_str_appends(&text, "Content-Type: ");
		smart_str_appends(&text, SG(sapi_headers).mimetype);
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
#ifdef AZL_OPCACHE
	extern zend_extension azl_opcache_extension;
	zend_register_extension(&azl_opcache_extension, NULL);
#endif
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
	SG(request_info).path_translated = (char *)request_value("SCRIPT_FILENAME", NULL);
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

// Compiles files (one path in each line) without running them, so that the copy of the memory holds them ready: the number compiled.
__attribute__((export_name("azl_compile"))) int azl_compile(const char *paths, size_t n) {
	static const char vars[] = "REQUEST_METHOD\0GET";
	int done = 0;
	if (begin(vars, sizeof vars, "", 0)) return -1;
	const char *end = paths + n;
	while (paths < end) {
		const char *line = memchr(paths, '\n', end - paths);
		size_t len = (line ? line : end) - paths;
		if (len) {
			zval function, path, result;
			ZVAL_STRING(&function, "opcache_compile_file");
			ZVAL_STRINGL(&path, paths, len);
			ZVAL_FALSE(&result);
			zend_try {
				if (call_user_function(NULL, NULL, &function, &result, 1, &path) == SUCCESS && Z_TYPE(result) == IS_TRUE) done++;
			} zend_end_try();
			zval_ptr_dtor(&function);
			zval_ptr_dtor(&path);
			if (EG(exception)) zend_clear_exception();
		}
		paths += len + 1;
	}
	SG(headers_sent) = 1;
	SG(request_info).no_headers = 1;
	php_request_shutdown(NULL);
	return done;
}

int main(void) { return 0; }
