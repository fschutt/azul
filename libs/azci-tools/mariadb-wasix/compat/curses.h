/* The build of MariaDB asks for curses, which only an editor of lines needs: there is none here (readline.c). */
#pragma once
#ifdef __cplusplus
extern "C" {
#endif
int tputs(const char *text, int lines, int (*put)(int));
#ifdef __cplusplus
}
#endif
