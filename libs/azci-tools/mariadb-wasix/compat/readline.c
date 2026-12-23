/* See readline.h. No history and no completion: a job of a CI types nothing. */
#include "curses.h"
#include "readline.h"
#include <stdlib.h>
#include <string.h>

const char *rl_library_version = "none", *rl_readline_name;
char *rl_line_buffer;
rl_compentry_func_t *rl_completion_entry_function;
rl_completion_func_t *rl_attempted_completion_function;
int history_length, history_base = 1;

char *readline(const char *prompt)
{
	char *line = NULL;
	size_t room = 0;
	ssize_t got;

	fputs(prompt, stdout);
	fflush(stdout);
	got = getline(&line, &room, stdin);
	if (got < 0) {
		free(line);
		return NULL;
	}
	if (got > 0 && line[got - 1] == '\n')
		line[got - 1] = 0;
	return line;
}

int tputs(const char *text, int lines, int (*put)(int)) { for (; *text; text++) put(*text); return 0; }
char **rl_completion_matches(const char *text, rl_compentry_func_t *entry) { return NULL; }
int rl_add_defun(const char *name, rl_command_func_t *function, int key) { return 0; }
int rl_bind_key(int key, rl_command_func_t *function) { return 0; }
int rl_insert(int count, int key) { return 0; }
int rl_on_new_line(void) { return 0; }
void rl_replace_line(const char *text, int clear_undo) {}
void rl_redisplay(void) {}
void using_history(void) {}
void stifle_history(int most) {}
int add_history(const char *line) { return 0; }
HIST_ENTRY *history_get(int at) { return NULL; }
HIST_ENTRY *remove_history(int at) { return NULL; }
int read_history(const char *file) { return 0; }
int write_history(const char *file) { return 0; }
int append_history(int count, const char *file) { return 0; }
