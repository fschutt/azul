// Connections of PHP in the browser. mysqlnd, fsockopen(), stream_socket_client() and mail() all end in azl_host_open(): one
// function of the page that takes a kind, a name and a port and gives a stream, or refuses. No socket of the system is behind it.
#include "azl.h"

#include "php.h"
#include "ext/json/php_json.h"
#include "ext/standard/file.h"
#include "main/php_network.h"
#include "main/php_streams.h"
#include "zend_smart_str.h"

#define MAX_SEND (64 * 1024)

// PHP code sees these numbers and compares them with the ones of Linux; this libc counts otherwise.
#define LINUX_EINVAL 22
#define LINUX_EPIPE 32
#define LINUX_ECONNREFUSED 111

typedef struct {
	int kind;
	int stream;  // the page's number, -1 when there is none
	bool blocking, timed_out;
	struct timeval timeout;  // tv_sec -1: none
	char *peeked;            // one read ahead, for STREAM_PEEK and the check whether the other side is there
	size_t peeked_n;
} line;

static double in_ms(const struct timeval *t) { return !t || t->tv_sec < 0 ? -1 : t->tv_sec * 1000.0 + t->tv_usec / 1000.0; }

static int page_recv(line *l, char *to, size_t n, double timeout) {
	double begin = azl_wait_begin();
	int got = azl_host_recv(l->stream, to, n > INT_MAX ? INT_MAX : n, timeout);
	azl_wait_end(begin);
	return got;
}

static bool page_send(const line *l, const char *from, size_t n) {
	while (n) {
		size_t part = n > MAX_SEND ? MAX_SEND : n;
		if (azl_host_send(l->stream, from, part) < 0) return false;
		from += part;
		n -= part;
	}
	return true;
}

static ssize_t line_write(php_stream *stream, const char *from, size_t n) {
	line *l = stream->abstract;
	if (l->stream < 0) return -1;
	if (!page_send(l, from, n)) {
		if (!(stream->flags & PHP_STREAM_FLAG_SUPPRESS_ERRORS)) {
			php_error_docref(NULL, E_NOTICE, "Send of " ZEND_LONG_FMT " bytes failed with errno=%d Broken pipe", (zend_long)n, LINUX_EPIPE);
		}
		return -1;
	}
	php_stream_notify_progress_increment(PHP_STREAM_CONTEXT(stream), n, 0);
	return n;
}

static ssize_t line_read(php_stream *stream, char *to, size_t n) {
	line *l = stream->abstract;
	if (l->stream < 0) return -1;
	if (!n) return 0;
	if (l->peeked_n) {
		size_t part = n < l->peeked_n ? n : l->peeked_n;
		memcpy(to, l->peeked, part);
		l->peeked_n -= part;
		memmove(l->peeked, l->peeked + part, l->peeked_n);
		return part;
	}
	bool more = stream->has_buffered_data;
	l->timed_out = false;
	int got = page_recv(l, to, n, l->blocking && !more ? in_ms(&l->timeout) : 0);
	if (got > 0) {
		php_stream_notify_progress_increment(PHP_STREAM_CONTEXT(stream), got, 0);
		return got;
	}
	if (got == AZL_RECV_TIMEOUT) {
		if (!l->blocking || more) return 0;
		l->timed_out = true;
		return -1;
	}
	stream->eof = 1;
	return got == AZL_RECV_END ? 0 : -1;
}

static int line_close(php_stream *stream, int close_handle) {
	line *l = stream->abstract;
	if (l->stream >= 0 && close_handle) azl_host_close(l->stream);
	if (l->peeked) pefree(l->peeked, php_stream_is_persistent(stream));
	pefree(l, php_stream_is_persistent(stream));
	return 0;
}

static int line_flush(php_stream *stream) { return 0; }

// One read ahead. Bytes in the peek buffer, 0 at the end, or what azl_host_recv() says.
static int peek(php_stream *stream, line *l, double timeout) {
	if (l->peeked_n) return l->peeked_n;
	if (!l->peeked) l->peeked = pemalloc(MAX_SEND, php_stream_is_persistent(stream));
	int got = page_recv(l, l->peeked, MAX_SEND, timeout);
	if (got > 0) l->peeked_n = got;
	return got;
}

static zend_string *reason(void) {
	char text[512];
	size_t n = azl_host_why(text, sizeof text);
	return zend_string_init(text, n > sizeof text ? sizeof text : n, 0);
}

// "HOST:PORT", "[v6]:PORT", for the database also "HOST" or the path of a socket.
static int line_connect(line *l, php_stream_xport_param *x) {
	const char *name = x->inputs.name;
	size_t n = x->inputs.namelen, host = n;
	zend_long port = 0;
	while (host && name[host - 1] != ':') host--;
	if (host && n - host <= 5 && host < n) {
		for (size_t i = host; i < n; i++) port = name[i] >= '0' && name[i] <= '9' ? port * 10 + name[i] - '0' : 65536;
		host--;
	} else {
		host = n;
	}
	if (l->kind == AZL_KIND_MYSQL && (port == 0 || port > 65535 || (n && *name == '/'))) {
		port = 3306;
		if (!n || *name == '/') {
			name = "localhost";
			host = n = strlen(name);
		}
	}
	if (port < 1 || port > 65535 || !host || host > 255) {
		if (x->want_errortext) x->outputs.error_text = strpprintf(0, "Failed to parse address \"%.*s\"", (int)n, name);
		x->outputs.error_code = LINUX_EINVAL;
		return -1;
	}
	if (host > 2 && *name == '[' && name[host - 1] == ']') {
		name++;
		host -= 2;
	}
	double begin = azl_wait_begin();
	l->stream = azl_host_open(l->kind, name, host, port, in_ms(x->inputs.timeout));
	azl_wait_end(begin);
	if (l->stream >= 0) return 0;
	x->outputs.error_code = LINUX_ECONNREFUSED;
	if (x->want_errortext) x->outputs.error_text = reason();
	return -1;
}

static int line_option(php_stream *stream, int option, int value, void *param) {
	line *l = stream->abstract;
	switch (option) {
		case PHP_STREAM_OPTION_CHECK_LIVENESS: {
			if (l->stream < 0) return PHP_STREAM_OPTION_RETURN_ERR;
			int got = peek(stream, l, value == -1 ? in_ms(&l->timeout) : value * 1000.0);
			return got > 0 || got == AZL_RECV_TIMEOUT ? PHP_STREAM_OPTION_RETURN_OK : PHP_STREAM_OPTION_RETURN_ERR;
		}
		case PHP_STREAM_OPTION_BLOCKING: {
			int before = l->blocking;
			l->blocking = value;
			return before;
		}
		case PHP_STREAM_OPTION_READ_TIMEOUT:
			l->timeout = *(struct timeval *)param;
			l->timed_out = false;
			return PHP_STREAM_OPTION_RETURN_OK;
		case PHP_STREAM_OPTION_META_DATA_API:
			add_assoc_bool((zval *)param, "timed_out", l->timed_out);
			add_assoc_bool((zval *)param, "blocked", l->blocking);
			add_assoc_bool((zval *)param, "eof", stream->eof);
			return PHP_STREAM_OPTION_RETURN_OK;
		case PHP_STREAM_OPTION_XPORT_API: break;
		default: return PHP_STREAM_OPTION_RETURN_NOTIMPL;
	}
	php_stream_xport_param *x = param;
	switch (x->op) {
		case STREAM_XPORT_OP_CONNECT:
		case STREAM_XPORT_OP_CONNECT_ASYNC: x->outputs.returncode = line_connect(l, x); break;
		case STREAM_XPORT_OP_SEND:
			x->outputs.returncode = l->stream >= 0 && !x->inputs.addr && page_send(l, x->inputs.buf, x->inputs.buflen) ? (int)x->inputs.buflen : -1;
			break;
		case STREAM_XPORT_OP_RECV: {
			if (x->want_textaddr) x->outputs.textaddr = ZSTR_EMPTY_ALLOC();
			int got = l->stream < 0 ? -1 : peek(stream, l, l->blocking ? in_ms(&l->timeout) : 0);
			if (got > 0) {
				size_t part = x->inputs.buflen < l->peeked_n ? x->inputs.buflen : l->peeked_n;
				memcpy(x->inputs.buf, l->peeked, part);
				if (l->kind == AZL_KIND_UDP && !(x->inputs.flags & STREAM_PEEK)) {
					l->peeked_n = 0;  // the rest of a datagram is lost, as everywhere
				} else if (!(x->inputs.flags & STREAM_PEEK)) {
					l->peeked_n -= part;
					memmove(l->peeked, l->peeked + part, l->peeked_n);
				}
				got = part;
			}
			x->outputs.returncode = got < 0 ? -1 : got;
			break;
		}
		case STREAM_XPORT_OP_SHUTDOWN:
			// Half a connection cannot be closed: the page's stream has no such call. Reading goes on after a closed writing side.
			x->outputs.returncode = l->stream < 0 ? -1 : 0;
			break;
		default:  // names of both ends, and everything a server does
			x->outputs.returncode = -1;
			if (x->want_errortext) x->outputs.error_text = zend_string_init(ZEND_STRL("Not available in the browser"), 0);
	}
	return PHP_STREAM_OPTION_RETURN_OK;
}

static const php_stream_ops line_ops = {line_write, line_read, line_close, line_flush, "tcp_socket", NULL, NULL, NULL, line_option};
static const php_stream_ops datagram_ops = {line_write, line_read, line_close, line_flush, "udp_socket", NULL, NULL, NULL, line_option};

static php_stream *line_factory(const char *protocol, size_t protocol_n, const char *name, size_t name_n, const char *persistent_id, int options,
	int flags, struct timeval *timeout, php_stream_context *context STREAMS_DC) {
	int kind = *protocol == 'a' ? AZL_KIND_MYSQL : *protocol == 'u' ? AZL_KIND_UDP : AZL_KIND_TCP;
	line *l = pemalloc(sizeof *l, persistent_id ? 1 : 0);
	*l = (line){.kind = kind, .stream = -1, .blocking = true, .timeout = {.tv_sec = FG(default_socket_timeout)}};
	php_stream *stream = php_stream_alloc_rel(kind == AZL_KIND_UDP ? &datagram_ops : &line_ops, l, persistent_id, "r+");
	if (!stream) pefree(l, persistent_id ? 1 : 0);
	return stream;
}

// Called by the patched php_init_stream_wrappers(). "unix" and "udg" do not exist, ssl:// and tls:// come from openssl alone.
int azl_register_transports(void) {
	return php_stream_xport_register("tcp", line_factory) == SUCCESS && php_stream_xport_register("udp", line_factory) == SUCCESS &&
				   php_stream_xport_register("azl-mysql", line_factory) == SUCCESS
			   ? SUCCESS
			   : FAILURE;
}

// The patched php_mail(): one JSON message to the line, one answer. The server of the line decides who may get it and writes the
// mail; what PHP code gave as headers is only a wish.
int azl_mail(const char *to, const char *subject, const char *message, const char *headers) {
	static const char *const names[] = {"to", "subject", "body", "headers"};
	const char *const values[] = {to, subject, message, headers ? headers : ""};
	smart_str text = {0};
	smart_str_appendc(&text, '{');
	for (int i = 0; i < 4; i++) {
		if (i) smart_str_appendc(&text, ',');
		smart_str_appendc(&text, '"');
		smart_str_appends(&text, names[i]);
		smart_str_appends(&text, "\":");
		zval value;
		ZVAL_STRING(&value, values[i]);
		php_json_encode(&text, &value, PHP_JSON_INVALID_UTF8_SUBSTITUTE | PHP_JSON_UNESCAPED_SLASHES | PHP_JSON_UNESCAPED_UNICODE);
		zval_ptr_dtor(&value);
	}
	smart_str_appendc(&text, '}');
	smart_str_0(&text);

	line l = {.kind = AZL_KIND_MAIL, .stream = -1};
	double timeout = FG(default_socket_timeout) * 1000.0, begin = azl_wait_begin();
	l.stream = azl_host_open(l.kind, "", 0, 0, timeout);
	azl_wait_end(begin);
	zend_string *why = NULL;
	bool sent = false;
	if (l.stream < 0) {
		why = reason();
	} else {
		char answer[2048];
		int got = -1;
		// One message, not cut: the stream of a mail takes it whole.
		if (azl_host_send(l.stream, ZSTR_VAL(text.s), ZSTR_LEN(text.s)) >= 0) got = page_recv(&l, answer, sizeof answer, timeout);
		zval said;
		if (got > 0 && php_json_decode_ex(&said, answer, got, PHP_JSON_OBJECT_AS_ARRAY, 8) == SUCCESS && Z_TYPE(said) == IS_ARRAY) {
			zval *ok = zend_hash_str_find(Z_ARRVAL(said), ZEND_STRL("ok"));
			zval *text_of = zend_hash_str_find(Z_ARRVAL(said), ZEND_STRL("message"));
			sent = ok && Z_TYPE_P(ok) == IS_TRUE;
			if (!sent && text_of && Z_TYPE_P(text_of) == IS_STRING) why = zend_string_copy(Z_STR_P(text_of));
			zval_ptr_dtor(&said);
		}
		azl_host_close(l.stream);
	}
	smart_str_free(&text);
	if (!sent) php_error_docref(NULL, E_WARNING, "The mail was not sent: %s", why ? ZSTR_VAL(why) : "no answer");
	if (why) zend_string_release(why);
	return sent;
}
