// The file system of php.wasm: folders and files in the program's own memory, behind the system calls of musl. The page mounts
// an archive read only (its bytes stay outside, azl_host_pak copies what is read); a few folders can be written. All state is in
// the linear memory, so putting that memory back puts the file system back.
#define _GNU_SOURCE
#include "azl.h"

#include <dirent.h>
#include <emscripten/syscalls.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <wasi/api.h>

#define MAX_FDS 256
#define MAX_OPEN 256
#define DEFAULT_WRITABLE (64u << 20)

typedef struct node node;
struct node {
	node *parent, *child, *next, *chain;  // chain: the other names of a hash slot
	char *name;
	char *data;  // files in memory
	uint32_t hash, name_len;
	uint32_t size, cap;
	uint32_t offset;  // files of a pak
	int32_t pak;      // -1: in memory, -2: named by the archive, its bytes are not here yet
	uint32_t ino, opens;
	int64_t mtime;
	bool dir, writable, gone;
};

typedef struct {
	node *n;
	int64_t at;
	int flags, refs;
	node *entry;  // the next name of a folder that is being read
	int dots;
} open_file;

static node root = {.name = "", .dir = true, .ino = 1, .pak = -1};
static node **slots;
static uint32_t slot_count, node_count;
static uint32_t next_ino = 2;
static open_file files[MAX_OPEN];
static open_file *fds[MAX_FDS];
static node *cwd = &root;
static uint32_t used, limit = DEFAULT_WRITABLE;

static uint32_t hash_of(const node *parent, const char *name, size_t n) {
	uint32_t h = 2166136261u ^ parent->ino;
	for (size_t i = 0; i < n; i++) h = (h ^ (uint8_t)name[i]) * 16777619u;
	return h;
}

static bool grow_slots(void) {
	uint32_t count = slot_count ? slot_count * 2 : 1024;
	node **bigger = calloc(count, sizeof *bigger);
	if (!bigger) return false;
	for (uint32_t i = 0; i < slot_count; i++) {
		for (node *n = slots[i], *after; n; n = after) {
			after = n->chain;
			n->chain = bigger[n->hash & (count - 1)];
			bigger[n->hash & (count - 1)] = n;
		}
	}
	free(slots);
	slots = bigger;
	slot_count = count;
	return true;
}

static node *find(const node *parent, const char *name, size_t n) {
	if (!slot_count) return NULL;
	uint32_t h = hash_of(parent, name, n);
	for (node *it = slots[h & (slot_count - 1)]; it; it = it->chain) {
		if (it->hash == h && it->parent == parent && it->name_len == n && memcmp(it->name, name, n) == 0) return it;
	}
	return NULL;
}

static void link_node(node *n) {
	n->hash = hash_of(n->parent, n->name, n->name_len);
	node **slot = &slots[n->hash & (slot_count - 1)];
	n->chain = *slot;
	*slot = n;
	n->next = n->parent->child;
	n->parent->child = n;
}

static void unlink_node(node *n) {
	for (node **at = &slots[n->hash & (slot_count - 1)]; *at; at = &(*at)->chain) {
		if (*at == n) {
			*at = n->chain;
			break;
		}
	}
	for (int i = 0; i < MAX_OPEN; i++) {  // a folder that is being read goes on after the name
		if (files[i].refs && files[i].entry == n) files[i].entry = n->next;
	}
	for (node **at = &n->parent->child; *at; at = &(*at)->next) {
		if (*at == n) {
			*at = n->next;
			break;
		}
	}
}

static int64_t now_s(void) { return (int64_t)(azl_host_now(0) / 1000); }

static node *add(node *parent, const char *name, size_t len, bool dir) {
	if (node_count >= slot_count && !grow_slots()) return NULL;
	node *n = calloc(1, sizeof *n);
	char *copy = malloc(len + 1);
	if (!n || !copy) {
		free(n);
		free(copy);
		return NULL;
	}
	memcpy(copy, name, len);
	copy[len] = 0;
	n->parent = parent;
	n->name = copy;
	n->name_len = len;
	n->dir = dir;
	n->pak = -1;
	n->ino = next_ino++;
	n->writable = parent->writable;
	node_count++;
	link_node(n);
	return n;
}

static void drop(node *n) {
	if (!n->gone || n->opens || n == cwd) return;
	used -= n->cap;
	free(n->data);
	free(n->name);
	free(n);
	node_count--;
}

// Follows path from the folder at. With `last` the name behind the last slash is not looked up: *last and *last_len get it and the
// answer is its folder; a path that ends in ., .. or / alone has no such name (EINVAL).
static int walk(node *at, const char *path, const char **last, size_t *last_len, node **found) {
	if (!*path) return -ENOENT;
	if (strnlen(path, PATH_MAX) == PATH_MAX) return -ENAMETOOLONG;
	if (*path == '/') at = &root;
	if (last) *last = NULL;
	for (;;) {
		while (*path == '/') path++;
		if (!*path) break;
		const char *end = path;
		while (*end && *end != '/') end++;
		size_t n = end - path;
		const char *rest = end;
		while (*rest == '/') rest++;
		if (n > NAME_MAX) return -ENAMETOOLONG;
		if (!at->dir) return -ENOTDIR;
		bool dot = n == 1 && path[0] == '.', dots = n == 2 && path[0] == '.' && path[1] == '.';
		if (last && !*rest) {
			if (dot || dots) return -EINVAL;
			*last = path;
			*last_len = n;
			break;
		}
		if (dots) {
			if (at->parent) at = at->parent;
		} else if (!dot) {
			node *next = find(at, path, n);
			if (!next) return -ENOENT;
			if (*end && !next->dir) return -ENOTDIR;
			at = next;
		}
		path = rest;
	}
	if (last && !*last) return -EINVAL;
	*found = at;
	return 0;
}

static open_file *of(int fd) { return fd >= 0 && fd < MAX_FDS ? fds[fd] : NULL; }

static int base(int dirfd, const char *path, node **at) {
	if (!path) return -EFAULT;
	*at = cwd;
	if (*path == '/' || dirfd == AT_FDCWD) return 0;
	open_file *f = of(dirfd);
	if (!f) return -EBADF;
	*at = f->n;
	return f->n->dir ? 0 : -ENOTDIR;
}

static int look(int dirfd, const char *path, node **found) {
	node *at;
	int e = base(dirfd, path, &at);
	return e ? e : walk(at, path, NULL, NULL, found);
}

static int look_parent(int dirfd, const char *path, node **parent, const char **name, size_t *n) {
	node *at;
	int e = base(dirfd, path, &at);
	return e ? e : walk(at, path, name, n, parent);
}

static int resize(node *n, uint64_t size) {
	if (size > n->cap) {
		uint64_t cap = n->cap < 256 ? 256 : (uint64_t)n->cap * 2;
		if (cap < size) cap = size;
		if (cap - n->cap > (uint64_t)limit - used) cap = size;
		if (cap - n->cap > (uint64_t)limit - used) return -ENOSPC;
		char *bigger = realloc(n->data, cap);
		if (!bigger) return -ENOSPC;
		used += cap - n->cap;
		n->data = bigger;
		n->cap = cap;
	}
	if (size > n->size) memset(n->data + n->size, 0, size - n->size);
	n->size = size;
	n->mtime = now_s();
	return 0;
}

// The bytes of a file that the archive only names come when they are read for the first time.
static int fetch(node *n) {
	if (n->pak != -2) return 0;
	char path[PATH_MAX];
	size_t at = sizeof path;
	for (const node *it = n; it->parent; it = it->parent) {
		if (at < (size_t)it->name_len + 1) return -ENAMETOOLONG;
		at -= it->name_len;
		memcpy(path + at, it->name, it->name_len);
		path[--at] = '/';
	}
	double begin = azl_wait_begin();
	int pak = azl_host_need(path + at, sizeof path - at);
	azl_wait_end(begin);
	if (pak < 0) return -EIO;
	n->pak = pak;
	n->offset = 0;
	return 0;
}

static void fill(const node *n, struct stat *st) {
	memset(st, 0, sizeof *st);
	st->st_dev = 1;
	st->st_ino = n->ino;
	st->st_nlink = n->gone ? 0 : 1;
	st->st_mode = n->dir ? S_IFDIR | (n->writable ? 0755 : 0555) : S_IFREG | (n->writable ? 0644 : 0444);
	st->st_size = n->dir ? 4096 : n->size;
	st->st_blksize = 4096;
	st->st_blocks = (n->size + 511) / 512;
	st->st_atim.tv_sec = st->st_mtim.tv_sec = st->st_ctim.tv_sec = n->mtime;
}

// ---- system calls -------------------------------------------------------------------------------------------------------------

static int new_fd(open_file *f, int from) {
	for (int i = from < 0 ? 0 : from; i < MAX_FDS; i++) {
		if (!fds[i]) {
			fds[i] = f;
			f->refs++;
			return i;
		}
	}
	return -EMFILE;
}

int __syscall_openat(int dirfd, const char *path, int flags, ...) {
	node *parent, *n;
	const char *name;
	size_t len;
	int access = flags & O_ACCMODE;
	int e = look(dirfd, path, &n);
	if (e == -ENOENT && (flags & O_CREAT)) {
		e = look_parent(dirfd, path, &parent, &name, &len);
		if (e) return e == -EINVAL ? -EISDIR : e;
		if (name[len] == '/') return -EISDIR;
		if (!parent->writable) return -EROFS;
		n = add(parent, name, len, false);
		if (!n) return -ENOSPC;
		n->mtime = parent->mtime = now_s();
	} else if (e) {
		return e;
	} else {
		if ((flags & O_CREAT) && (flags & O_EXCL)) return -EEXIST;
		if (n->dir && access != O_RDONLY) return -EISDIR;
		if (!n->dir && (flags & O_DIRECTORY)) return -ENOTDIR;
		if (access != O_RDONLY && !n->writable) return -EROFS;
		if (!n->dir && (flags & O_TRUNC) && access != O_RDONLY && (e = resize(n, 0))) return e;
	}
	for (int i = 0; i < MAX_OPEN; i++) {
		if (files[i].refs) continue;
		files[i] = (open_file){.n = n, .flags = flags & ~(O_CREAT | O_EXCL | O_TRUNC), .entry = n->child};
		int fd = new_fd(&files[i], 3);
		if (fd >= 0) n->opens++;
		return fd;
	}
	return -EMFILE;
}

static int close_fd(int fd) {
	open_file *f = of(fd);
	if (!f) return -EBADF;
	fds[fd] = NULL;
	if (--f->refs == 0) {
		node *n = f->n;
		f->n = NULL;
		n->opens--;
		drop(n);
	}
	return 0;
}

int getdtablesize(void) { return MAX_FDS; }

int __syscall_dup(int fd) {
	open_file *f = of(fd);
	return f ? new_fd(f, 0) : -EBADF;
}

int __syscall_dup3(int from, int to, int flags) {
	open_file *f = of(from);
	if (!f || to < 0 || to >= MAX_FDS) return -EBADF;
	if (from == to) return -EINVAL;
	if (fds[to]) close_fd(to);
	fds[to] = f;
	f->refs++;
	return to;
}

int __syscall_stat64(const char *path, struct stat *st) {
	node *n;
	int e = look(AT_FDCWD, path, &n);
	if (!e) fill(n, st);
	return e;
}

int __syscall_lstat64(const char *path, struct stat *st) { return __syscall_stat64(path, st); }

int __syscall_fstat64(int fd, struct stat *st) {
	open_file *f = of(fd);
	if (!f) {
		if (fd < 0 || fd > 2) return -EBADF;
		memset(st, 0, sizeof *st);
		st->st_mode = S_IFCHR | 0600;
		return 0;
	}
	fill(f->n, st);
	return 0;
}

int __syscall_newfstatat(int dirfd, const char *path, struct stat *st, int flags) {
	if ((flags & AT_EMPTY_PATH) && !*path) return __syscall_fstat64(dirfd, st);
	node *n;
	int e = look(dirfd, path, &n);
	if (!e) fill(n, st);
	return e;
}

int __syscall_faccessat(int dirfd, const char *path, int mode, int flags) {
	node *n;
	int e = look(dirfd, path, &n);
	if (e) return e;
	if ((mode & W_OK) && !n->writable) return -EROFS;
	return (mode & X_OK) && !n->dir ? -EACCES : 0;
}

int __syscall_getcwd(char *to, size_t size) {
	char path[PATH_MAX];
	size_t at = sizeof path - 1;
	path[at] = 0;
	for (const node *it = cwd; it->parent; it = it->parent) {
		if (at < (size_t)it->name_len + 1) return -ENAMETOOLONG;
		at -= it->name_len;
		memcpy(path + at, it->name, it->name_len);
		path[--at] = '/';
	}
	if (!path[at]) path[--at] = '/';
	size_t n = sizeof path - at;
	if (n > size) return -ERANGE;
	memcpy(to, path + at, n);
	return n;
}

static int change_dir(node *n) {
	if (!n->dir) return -ENOTDIR;
	node *before = cwd;
	cwd = n;
	if (before != n) drop(before);
	return 0;
}

int __syscall_chdir(const char *path) {
	node *n;
	int e = look(AT_FDCWD, path, &n);
	return e ? e : change_dir(n);
}

int __syscall_fchdir(int fd) {
	open_file *f = of(fd);
	return f ? change_dir(f->n) : -EBADF;
}

int __syscall_mkdirat(int dirfd, const char *path, mode_t mode) {
	node *n, *parent;
	const char *name;
	size_t len;
	int e = look(dirfd, path, &n);
	if (!e) return -EEXIST;
	if (e != -ENOENT) return e;
	if ((e = look_parent(dirfd, path, &parent, &name, &len))) return e;
	if (!parent->writable) return -EROFS;
	n = add(parent, name, len, true);
	if (!n) return -ENOSPC;
	n->mtime = parent->mtime = now_s();
	return 0;
}

int __syscall_unlinkat(int dirfd, const char *path, int flags) {
	node *n, *parent;
	const char *name;
	size_t len;
	int e = look_parent(dirfd, path, &parent, &name, &len);
	if (e) return e;
	if (!parent->dir) return -ENOTDIR;
	n = find(parent, name, len);
	if (!n) return -ENOENT;
	if (name[len] == '/' && !n->dir) return -ENOTDIR;
	if (flags & AT_REMOVEDIR) {
		if (!n->dir) return -ENOTDIR;
		if (n->child) return -ENOTEMPTY;
	} else if (n->dir) {
		return -EISDIR;
	}
	if (!parent->writable) return -EROFS;
	unlink_node(n);
	n->gone = true;
	parent->mtime = now_s();
	drop(n);
	return 0;
}

int __syscall_rmdir(const char *path) { return __syscall_unlinkat(AT_FDCWD, path, AT_REMOVEDIR); }

int __syscall_renameat(int fromfd, const char *from, int tofd, const char *to) {
	node *n, *old, *parent;
	const char *name, *new_name;
	size_t len, new_len;
	int e = look_parent(fromfd, from, &parent, &name, &len);
	if (e) return e;
	if (!parent->dir) return -ENOTDIR;
	n = find(parent, name, len);
	if (!n) return -ENOENT;
	if (name[len] == '/' && !n->dir) return -ENOTDIR;
	if (!parent->writable) return -EROFS;
	if ((e = look_parent(tofd, to, &parent, &new_name, &new_len))) return e;
	if (!parent->dir || (new_name[new_len] == '/' && !n->dir)) return -ENOTDIR;
	if (!parent->writable) return -EROFS;
	for (const node *it = parent; it; it = it->parent) {
		if (it == n) return -EINVAL;
	}
	old = find(parent, new_name, new_len);
	if (old == n) return 0;
	if (old) {
		if (old->dir && !n->dir) return -EISDIR;
		if (!old->dir && n->dir) return -ENOTDIR;
		if (old->child) return -ENOTEMPTY;
	}
	char *copy = malloc(new_len + 1);
	if (!copy) return -ENOSPC;
	memcpy(copy, new_name, new_len);
	copy[new_len] = 0;
	if (old) {
		unlink_node(old);
		old->gone = true;
		drop(old);
	}
	unlink_node(n);
	free(n->name);
	n->name = copy;
	n->name_len = new_len;
	n->parent->mtime = parent->mtime = now_s();
	n->parent = parent;
	link_node(n);
	return 0;
}

int __syscall_readlinkat(int dirfd, const char *path, char *to, size_t size) {
	node *n;
	int e = look(dirfd, path, &n);
	return e ? e : -EINVAL;  // there are no links
}

int __syscall_symlinkat(const char *target, int dirfd, const char *path) { return -EPERM; }
int __syscall_linkat(int fromfd, const char *from, int tofd, const char *to, int flags) { return -EPERM; }

static int truncate_node(node *n, off_t size) {
	if (size < 0 || n->dir) return -EINVAL;
	if (!n->writable) return -EROFS;
	return size > UINT32_MAX ? -EFBIG : resize(n, size);
}

int __syscall_truncate64(const char *path, off_t size) {
	node *n;
	int e = look(AT_FDCWD, path, &n);
	return e ? e : truncate_node(n, size);
}

int __syscall_ftruncate64(int fd, off_t size) {
	open_file *f = of(fd);
	if (!f) return -EBADF;
	return (f->flags & O_ACCMODE) == O_RDONLY ? -EINVAL : truncate_node(f->n, size);
}

int __syscall_fallocate(int fd, int mode, off_t offset, off_t len) {
	open_file *f = of(fd);
	if (!f) return -EBADF;
	return mode || offset + len <= f->n->size ? 0 : __syscall_ftruncate64(fd, offset + len);
}

static int touch(node *n, int64_t when) {
	if (!n->writable) return -EROFS;
	n->mtime = when;
	return 0;
}

int __syscall_utimensat(int dirfd, const char *path, const struct timespec times[2], int flags) {
	node *n;
	if (path) {
		int e = look(dirfd, path, &n);
		if (e) return e;
	} else {
		open_file *f = of(dirfd);
		if (!f) return -EBADF;
		n = f->n;
	}
	return touch(n, !times || times[1].tv_nsec == UTIME_NOW ? now_s() : times[1].tv_nsec == UTIME_OMIT ? n->mtime : times[1].tv_sec);
}

// Rights and owners mean nothing here: a file that can be written takes any, the others none.
static int change_rights(int dirfd, const char *path) {
	node *n;
	int e = look(dirfd, path, &n);
	return e ? e : n->writable ? 0 : -EROFS;
}
int __syscall_chmod(const char *path, mode_t mode) { return change_rights(AT_FDCWD, path); }
int __syscall_fchmodat2(int dirfd, const char *path, mode_t mode, int flags) { return change_rights(dirfd, path); }
int __syscall_fchownat(int dirfd, const char *path, uid_t uid, gid_t gid, int flags) { return change_rights(dirfd, path); }
int __syscall_fchmod(int fd, mode_t mode) { return !of(fd) ? -EBADF : of(fd)->n->writable ? 0 : -EROFS; }
int __syscall_fchown32(int fd, uid_t uid, gid_t gid) { return __syscall_fchmod(fd, 0); }
mode_t __syscall_umask(mode_t mask) { return 022; }

int __syscall_fdatasync(int fd) { return of(fd) ? 0 : -EBADF; }
int __syscall_fadvise64(int fd, off_t offset, off_t len, int advice) { return 0; }
int __syscall_ioctl(int fd, int request, ...) { return of(fd) || (fd >= 0 && fd < 3) ? -ENOTTY : -EBADF; }

int __syscall_fcntl64(int fd, int cmd, ...) {
	open_file *f = of(fd);
	if (!f && (fd < 0 || fd > 2)) return -EBADF;
	va_list args;
	va_start(args, cmd);
	int result = 0;
	switch (cmd) {
		case F_GETFL: result = f ? f->flags : O_RDWR; break;
		case F_SETFL:
			if (f) f->flags = (f->flags & O_ACCMODE) | (va_arg(args, int) & ~O_ACCMODE);
			break;
		case F_DUPFD:
		case F_DUPFD_CLOEXEC: result = f ? new_fd(f, va_arg(args, int)) : -EBADF; break;
		case F_GETLK: va_arg(args, struct flock *)->l_type = F_UNLCK; break;
		case F_GETFD:
		case F_SETFD:
		case F_SETLK:
		case F_SETLKW: break;  // one program, one request: a lock is always free
		default: result = -EINVAL;
	}
	va_end(args);
	return result;
}

int __syscall_getdents64(int fd, void *to, size_t size) {
	open_file *f = of(fd);
	if (!f) return -EBADF;
	if (!f->n->dir) return -ENOTDIR;
	char *at = to;
	while (size - (at - (char *)to) >= sizeof(struct dirent)) {
		const node *n;
		const char *name;
		if (f->dots < 2) {
			n = f->dots && f->n->parent ? f->n->parent : f->n;
			name = f->dots ? ".." : ".";
			f->dots++;
		} else if (f->entry) {
			n = f->entry;
			name = n->name;
			f->entry = n->next;
		} else {
			break;
		}
		struct dirent *d = (struct dirent *)at;
		d->d_ino = n->ino;
		d->d_off = ++f->at;
		d->d_reclen = sizeof *d;
		d->d_type = n->dir ? DT_DIR : DT_REG;
		strcpy(d->d_name, name);
		at += sizeof *d;
	}
	return at - (char *)to;
}

int __syscall_poll(struct pollfd *list, nfds_t n, int timeout) {
	int ready = 0;
	for (nfds_t i = 0; i < n; i++) {  // files are always ready; connections are no descriptors
		list[i].revents = list[i].fd < 0 ? 0 : of(list[i].fd) || list[i].fd < 3 ? list[i].events & (POLLIN | POLLOUT) : POLLNVAL;
		if (list[i].revents) ready++;
	}
	return ready;
}

// ---- reading and writing: the WASI names that musl of Emscripten calls ------------------------------------------------------------

static __wasi_errno_t wasi(int e) {
	switch (e) {
		case 0: return __WASI_ERRNO_SUCCESS;
		case -EBADF: return __WASI_ERRNO_BADF;
		case -EISDIR: return __WASI_ERRNO_ISDIR;
		case -EROFS: return __WASI_ERRNO_ROFS;
		case -ENOSPC: return __WASI_ERRNO_NOSPC;
		case -EFBIG: return __WASI_ERRNO_FBIG;
		case -EINVAL: return __WASI_ERRNO_INVAL;
		case -ESPIPE: return __WASI_ERRNO_SPIPE;
		default: return __WASI_ERRNO_IO;
	}
}

static int read_at(open_file *f, void *to, size_t n, int64_t at, size_t *done) {
	node *it = f->n;
	*done = 0;
	if (it->dir) return -EISDIR;
	if ((f->flags & O_ACCMODE) == O_WRONLY) return -EBADF;
	if (at >= it->size) return 0;
	if (n > it->size - at) n = it->size - at;
	int e = fetch(it);
	if (e) return e;
	if (it->pak >= 0) {
		azl_host_pak(it->pak, it->offset + (uint32_t)at, to, n);
	} else {
		memcpy(to, it->data + at, n);
	}
	*done = n;
	return 0;
}

static int write_at(open_file *f, const void *from, size_t n, int64_t at, size_t *done) {
	node *it = f->n;
	*done = 0;
	if (it->dir) return -EISDIR;
	if ((f->flags & O_ACCMODE) == O_RDONLY) return -EBADF;
	if (!it->writable) return -EROFS;
	if (at < 0 || at + (int64_t)n > INT32_MAX) return -EFBIG;
	if (!n) return 0;
	if (at + n > it->size) {
		int e = resize(it, at + n);
		if (e) return e;
	}
	memcpy(it->data + at, from, n);
	it->mtime = now_s();
	*done = n;
	return 0;
}

__wasi_errno_t __wasi_fd_pread(__wasi_fd_t fd, const __wasi_iovec_t *v, size_t count, __wasi_filesize_t offset, __wasi_size_t *total) {
	open_file *f = of(fd);
	*total = 0;
	if (!f) return fd == 0 ? 0 : __WASI_ERRNO_BADF;  // fd 0 is empty
	for (size_t i = 0; i < count; i++) {
		size_t done;
		int e = read_at(f, v[i].buf, v[i].buf_len, offset + *total, &done);
		if (e) return wasi(e);
		*total += done;
		if (done < v[i].buf_len) break;
	}
	return 0;
}

__wasi_errno_t __wasi_fd_read(__wasi_fd_t fd, const __wasi_iovec_t *v, size_t count, __wasi_size_t *total) {
	open_file *f = of(fd);
	__wasi_errno_t e = __wasi_fd_pread(fd, v, count, f ? f->at : 0, total);
	if (f && !e) f->at += *total;
	return e;
}

__wasi_errno_t __wasi_fd_pwrite(__wasi_fd_t fd, const __wasi_ciovec_t *v, size_t count, __wasi_filesize_t offset, __wasi_size_t *total) {
	open_file *f = of(fd);
	*total = 0;
	for (size_t i = 0; i < count; i++) {
		size_t done = v[i].buf_len;
		if (f) {
			int e = write_at(f, v[i].buf, v[i].buf_len, offset + *total, &done);
			if (e) return wasi(e);
		} else if (fd == 1 || fd == 2) {
			azl_host_log((const char *)v[i].buf, v[i].buf_len);
		} else {
			return __WASI_ERRNO_BADF;
		}
		*total += done;
	}
	return 0;
}

__wasi_errno_t __wasi_fd_write(__wasi_fd_t fd, const __wasi_ciovec_t *v, size_t count, __wasi_size_t *total) {
	open_file *f = of(fd);
	if (f && (f->flags & O_APPEND)) f->at = f->n->size;
	__wasi_errno_t e = __wasi_fd_pwrite(fd, v, count, f ? f->at : 0, total);
	if (f) f->at += *total;
	return e;
}

__wasi_errno_t __wasi_fd_seek(__wasi_fd_t fd, __wasi_filedelta_t delta, __wasi_whence_t whence, __wasi_filesize_t *at) {
	open_file *f = of(fd);
	if (!f) return fd < 3 ? __WASI_ERRNO_SPIPE : __WASI_ERRNO_BADF;
	int64_t from = whence == __WASI_WHENCE_SET ? 0 : whence == __WASI_WHENCE_CUR ? f->at : f->n->size;
	if (from + delta < 0) return __WASI_ERRNO_INVAL;
	if (f->n->dir) {  // rewinddir(); telldir() positions are not kept
		if (from + delta != 0) return __WASI_ERRNO_INVAL;
		f->entry = f->n->child;
		f->dots = 0;
	}
	*at = f->at = from + delta;
	return 0;
}

__wasi_errno_t __wasi_fd_close(__wasi_fd_t fd) { return fd < 3 && !of(fd) ? 0 : wasi(close_fd(fd)); }
__wasi_errno_t __wasi_fd_sync(__wasi_fd_t fd) { return of(fd) ? 0 : __WASI_ERRNO_BADF; }

__wasi_errno_t __wasi_fd_fdstat_get(__wasi_fd_t fd, __wasi_fdstat_t *st) {
	open_file *f = of(fd);
	if (!f && fd > 2) return __WASI_ERRNO_BADF;
	memset(st, 0, sizeof *st);
	st->fs_filetype = !f ? __WASI_FILETYPE_CHARACTER_DEVICE : f->n->dir ? __WASI_FILETYPE_DIRECTORY : __WASI_FILETYPE_REGULAR_FILE;
	return 0;
}

// ---- what the page calls ------------------------------------------------------------------------------------------------------

// Makes the folders of a path. NULL when a file is in the way or memory is out.
static node *folders(const char *path, size_t n) {
	node *at = &root;
	while (n) {
		if (*path == '/') {
			path++;
			n--;
			continue;
		}
		size_t len = 0;
		while (len < n && path[len] != '/') len++;
		node *next = find(at, path, len);
		if (!next) next = add(at, path, len, true);
		if (!next || !next->dir) return NULL;
		at = next;
		path += len;
		n -= len;
	}
	return at;
}

// A folder that PHP can write, with all that is made in it later.
__attribute__((export_name("azl_writable"))) int azl_writable(const char *path, size_t n) {
	node *at = folders(path, n);
	if (!at || at->child) return -1;
	at->writable = true;
	at->mtime = now_s();
	return 0;
}

__attribute__((export_name("azl_writable_limit"))) void azl_writable_limit(uint32_t bytes) { limit = bytes; }

// The list of an archive: lines "SIZE OFFSET PATH", OFFSET "-" for a file that is only named. The first line is its time.
__attribute__((export_name("azl_mount"))) int azl_mount(const char *at, size_t at_n, int pak, const char *list, size_t n) {
	node *top = folders(at, at_n), *dir = NULL;
	const char *end = list + n, *dir_name = NULL;
	size_t dir_len = 0;
	int count = 0;
	if (!top) return -1;
	int64_t mtime = 0;
	while (list < end && *list >= '0' && *list <= '9') mtime = mtime * 10 + (*list++ - '0');
	if (list >= end || *list++ != '\n') return -1;
	while (list < end) {
		uint64_t size = 0, offset = 0;
		bool named = false;
		while (list < end && *list >= '0' && *list <= '9') size = size * 10 + (*list++ - '0');
		if (list >= end || *list++ != ' ') return -1;
		if (list < end && *list == '-') {
			named = true;
			list++;
		} else {
			while (list < end && *list >= '0' && *list <= '9') offset = offset * 10 + (*list++ - '0');
		}
		if (list >= end || *list++ != ' ') return -1;
		const char *path = list, *slash = NULL;
		while (list < end && *list != '\n') {
			if (*list == '/') slash = list;
			list++;
		}
		size_t len = list - path;
		if (list < end) list++;
		if (!len || size > INT32_MAX || offset > INT32_MAX) return -1;
		size_t folder = slash ? slash - path : 0;
		if (!dir || folder != dir_len || memcmp(path, dir_name, folder) != 0) {  // sorted: mostly the folder of the line before
			dir = top;
			const char *p = path;
			size_t left = folder;
			while (left) {
				size_t part = 0;
				while (part < left && p[part] != '/') part++;
				if (part) {
					node *next = find(dir, p, part);
					if (!next) next = add(dir, p, part, true);
					if (!next || !next->dir) return -1;
					next->mtime = mtime;
					dir = next;
				}
				p += part;
				left -= part;
				if (left) {
					p++;
					left--;
				}
			}
			dir_name = path;
			dir_len = folder;
		}
		const char *name = slash ? slash + 1 : path;
		size_t name_n = path + len - name;
		if (!name_n || name_n > NAME_MAX || find(dir, name, name_n)) return -1;
		node *file = add(dir, name, name_n, false);
		if (!file) return -1;
		file->pak = named ? -2 : pak;
		file->offset = offset;
		file->size = size;
		file->mtime = mtime;
		file->writable = false;
		count++;
	}
	return count;
}

// Writes a file before the run, also into a folder that PHP cannot write.
__attribute__((export_name("azl_put"))) int azl_put(const char *path, size_t n, const char *bytes, size_t size) {
	size_t cut = n;
	while (cut && path[cut - 1] != '/') cut--;
	node *dir = folders(path, cut);
	if (!dir || cut == n) return -1;
	node *file = find(dir, path + cut, n - cut);
	if (file && file->dir) return -1;
	if (!file) file = add(dir, path + cut, n - cut, false);
	if (!file) return -1;
	file->pak = -1;
	if (resize(file, 0) || resize(file, size)) return -1;
	memcpy(file->data, bytes, size);
	return 0;
}

static void show(node *n, char *path, size_t len) {
	for (node *it = n->child; it; it = it->next) {
		if (len + it->name_len + 1 > PATH_MAX) continue;
		path[len] = '/';
		memcpy(path + len + 1, it->name, it->name_len);
		size_t end = len + 1 + it->name_len;
		if (it->dir) {
			show(it, path, end);
		} else if (it->writable && it->pak == -1) {
			azl_host_file(path, end, it->data, it->size);
		}
	}
}

void azl_fs_show(void) {
	char path[PATH_MAX];
	show(&root, path, 0);
}

int azl_fs_start(void) { return grow_slots() ? 0 : -1; }
