/* What the client of MariaDB uses of readline, without an editor: a line is read as it is typed (readline.c). */
#pragma once
#include <stdio.h>
#define RL_VERSION_MAJOR 5
#define RL_READLINE_VERSION 0x0500
#ifdef __cplusplus
extern "C" {
#endif
typedef char *rl_compentry_func_t(const char *, int);
typedef char **rl_completion_func_t(const char *, int, int);
typedef int rl_command_func_t(int, int);
typedef void *histdata_t;
typedef struct _hist_entry { char *line; char *timestamp; histdata_t data; } HIST_ENTRY;
extern const char *rl_library_version, *rl_readline_name;
extern char *rl_line_buffer;
extern rl_compentry_func_t *rl_completion_entry_function;
extern rl_completion_func_t *rl_attempted_completion_function;
char *readline(const char *prompt);
char **rl_completion_matches(const char *text, rl_compentry_func_t *entry);
int rl_add_defun(const char *name, rl_command_func_t *function, int key);
int rl_bind_key(int key, rl_command_func_t *function);
int rl_insert(int count, int key);
int rl_on_new_line(void);
void rl_replace_line(const char *text, int clear_undo);
void rl_redisplay(void);
void using_history(void);
void stifle_history(int most);
int add_history(const char *line);
HIST_ENTRY *history_get(int at);
HIST_ENTRY *remove_history(int at);
int read_history(const char *file);
int write_history(const char *file);
int append_history(int count, const char *file);
extern int history_length, history_base;
#ifdef __cplusplus
}
#endif
